//! 문서별 주석 편집 세션: 주석 목록·실행 취소 기록·저장·자동 백업.
//!
//! - 주석은 PDF 공간(pt)으로 보관하고, 프런트엔드와는 화면 비율 공간(0–1, 왼쪽 위 원점)으로 주고받는다.
//!   변환은 PDFium 렌더와 같은 페이지 변환(`RenderService::page_transform`)으로 한다.
//! - 변경마다 증분 업데이트 바이트를 만들어 PDFium 문서를 바꿔 끼운다. 화면에 보이는 주석은
//!   PDFium이 외관 스트림으로 그린 것이므로 저장 결과와 같다.
//! - 세션은 첫 주석 커맨드에서 파일을 lopdf로 읽어 만든다(열기 속도에 영향 없음).

use std::collections::HashMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tsp_annot::pages::{delete_pages, insert_pages, move_pages, rotate_pages, subset};
use tsp_annot::{AnnotFile, Annotation, History, Op, PageSlot, PageSource, Point, SaveInfo};
use tsp_core::{AppError, DocId, DocInfo};
use tsp_render::RenderService;

#[path = "content_edit.rs"]
mod content_edit;
pub use content_edit::{ContentCommand, PageContent};
#[path = "convert_edit.rs"]
mod convert_edit;
pub use convert_edit::{ImageKind, images_to_pdf};
#[path = "compress_edit.rs"]
mod compress_edit;
use tsp_annot::compress::{CompressLevel, CompressReport};
#[path = "ocr_edit.rs"]
mod ocr_edit;
pub use ocr_edit::OcrPage;
#[path = "redact_edit.rs"]
mod redact_edit;
pub use redact_edit::{RedactMark, RedactResult};
#[path = "security_edit.rs"]
mod security_edit;
pub use security_edit::SecurityInfo;
use tsp_annot::SecurityChange;
#[path = "decor_edit.rs"]
mod decor_edit;
pub use decor_edit::DecorInfo;
use tsp_annot::{HeaderFooter, Watermark};
#[path = "form_edit.rs"]
mod form_edit;
pub use form_edit::FieldView;
use tsp_annot::FormValue;

/// 페이지 좌표 → 화면 비율 좌표 아핀 변환 `[ox, oy, a, b, c, d]`.
pub type Affine = [f32; 6];

pub fn to_view(t: &Affine, p: Point) -> Point {
    let [ox, oy, a, b, c, d] = *t;
    Point::new(ox + a * p.x + c * p.y, oy + b * p.x + d * p.y)
}

pub fn to_pdf(t: &Affine, p: Point) -> Point {
    let [ox, oy, a, b, c, d] = *t;
    let det = a * d - b * c;
    let (x, y) = (p.x - ox, p.y - oy);
    Point::new((d * x - c * y) / det, (-b * x + a * y) / det)
}

fn annot_err(e: tsp_annot::pdf::Error) -> AppError {
    match e {
        tsp_annot::pdf::Error::PageOutOfRange(p) => AppError::PageOutOfRange(p),
        e => AppError::Pdf(e.to_string()),
    }
}

fn io_err(e: std::io::Error) -> AppError {
    AppError::Io(e.to_string())
}

/// 프런트엔드에 돌려주는 편집 상태.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EditState {
    /// 화면을 다시 그려야 할 때마다 오른다(이미지 주소에 붙여 캐시를 깬다).
    pub revision: u64,
    pub dirty: bool,
    pub can_undo: bool,
    pub can_redo: bool,
    /// 이번 변경으로 다시 그려야 할 페이지.
    pub pages: Vec<u32>,
    /// 현재 주석 전체(화면 비율 공간).
    pub annotations: Vec<Annotation>,
    pub path: String,
    /// 페이지 구성이 바뀌었으면 새 문서 정보(페이지 수·크기). 모든 페이지를 다시 그려야 한다.
    pub doc: Option<DocInfo>,
}

/// 페이지 관리 작업. 페이지 번호는 0부터.
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum PageCommand {
    /// 고른 페이지를 `to` 앞으로 옮긴다(옮기기 전 번호, `to == 페이지 수`면 맨 끝).
    Move {
        pages: Vec<u32>,
        to: u32,
    },
    /// 90의 배수, 시계 방향이 양수.
    Rotate {
        pages: Vec<u32>,
        delta: i32,
    },
    Delete {
        pages: Vec<u32>,
    },
    InsertBlank {
        at: u32,
        width: f32,
        height: f32,
    },
    /// 다른 PDF의 모든 페이지를 `at`에 넣는다. 목차도 파일 이름 항목 아래에 붙인다.
    Import {
        at: u32,
        path: String,
        password: Option<String>,
    },
}

/// 자동 백업 정보.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecoveryInfo {
    pub path: String,
    /// 백업 시각(유닉스 ms).
    pub saved_at: u64,
}

struct Loaded {
    file: AnnotFile,
    history: History,
}

pub struct Session {
    doc: DocId,
    path: PathBuf,
    password: Option<String>,
    revision: u64,
    loaded: Option<Loaded>,
    transforms: HashMap<u32, Affine>,
    /// 마지막으로 백업한 리비전.
    backed_up: Option<u64>,
    /// 페이지 구성이 바뀐 뒤 아직 프런트엔드에 알리지 않은 문서 정보.
    new_info: Option<DocInfo>,
    /// 파일에 있던 (워터마크, 머리글/바닥글). 파일이 바뀌면 비운다.
    decor_cache: Option<(bool, bool)>,
    /// 마지막으로 만든 압축 결과(리비전, 단계, 바이트, 결과).
    compress_cache: Option<(u64, CompressLevel, Vec<u8>, CompressReport)>,
    /// 마지막 저장 뒤 가리기를 했는가. 그러면 저장할 때 파일 전체를 다시 쓴다
    /// (증분 저장은 가린 글이 든 옛 콘텐츠를 파일에 남긴다).
    redacted: bool,
}

impl Session {
    fn load(&mut self) -> Result<&mut Loaded, AppError> {
        if self.loaded.is_none() {
            let bytes = std::fs::read(&self.path).map_err(io_err)?;
            let file = AnnotFile::load(bytes, self.password.as_deref()).map_err(annot_err)?;
            let history = History::with_pages(file.annotations().to_vec(), file.identity_pages())
                .with_form(file.form_values());
            self.loaded = Some(Loaded { file, history });
        }
        Ok(self.loaded.as_mut().expect("loaded"))
    }

    fn transform(&mut self, render: &RenderService, page: u32) -> Result<Affine, AppError> {
        if let Some(t) = self.transforms.get(&page) {
            return Ok(*t);
        }
        let t = render.page_transform(self.doc, page)?;
        self.transforms.insert(page, t);
        Ok(t)
    }

    fn view_of(&mut self, render: &RenderService, a: &Annotation) -> Result<Annotation, AppError> {
        let t = self.transform(render, a.page)?;
        Ok(a.map_points(|p| to_view(&t, p)))
    }

    fn pdf_of(&mut self, render: &RenderService, a: &Annotation) -> Result<Annotation, AppError> {
        let t = self.transform(render, a.page)?;
        Ok(a.map_points(|p| to_pdf(&t, p)))
    }

    fn state(&mut self, render: &RenderService, pages: Vec<u32>) -> Result<EditState, AppError> {
        let items = self.load()?.history.items().to_vec();
        let annotations = items
            .iter()
            .map(|a| self.view_of(render, a))
            .collect::<Result<Vec<_>, _>>()?;
        let l = self.loaded.as_ref().expect("loaded");
        Ok(EditState {
            revision: self.revision,
            dirty: l.history.is_dirty(),
            can_undo: l.history.can_undo(),
            can_redo: l.history.can_redo(),
            pages,
            annotations,
            path: self.path.display().to_string(),
            doc: self.new_info.take(),
        })
    }

    /// 현재 상태로 문서를 다시 만들어 PDFium에 바꿔 끼운다.
    /// `pages`가 None이면 페이지 구성이 바뀐 것: 모든 캐시를 비우고 새 문서 정보를 알린다.
    fn refresh(&mut self, render: &RenderService, pages: Option<&[u32]>) -> Result<(), AppError> {
        let bytes = self.current_bytes(None)?;
        let info = render.reload_from_bytes(
            self.doc,
            &self.path,
            bytes,
            self.password.as_deref(),
            pages,
        )?;
        if pages.is_none() {
            self.transforms.clear();
            self.new_info = Some(info);
        }
        self.revision += 1;
        Ok(())
    }

    fn apply(&mut self, render: &RenderService, op: Op) -> Result<EditState, AppError> {
        let structural = op.is_structural();
        let pages = op.pages();
        if !self.load()?.history.apply(op) {
            return Err(AppError::Engine("주석을 찾을 수 없음".into()));
        }
        self.refresh(render, (!structural).then_some(pages.as_slice()))?;
        self.state(render, pages)
    }

    fn current_bytes(&mut self, info: Option<&SaveInfo>) -> Result<Vec<u8>, AppError> {
        let l = self.load()?;
        l.file
            .build_full(
                l.history.pages(),
                l.history.items(),
                l.history.form(),
                l.history.decor(),
                info,
            )
            .map_err(annot_err)
    }

    /// 페이지 작업을 실행 취소할 수 있는 변경으로 적용한다.
    fn page_command(
        &mut self,
        render: &RenderService,
        cmd: PageCommand,
    ) -> Result<EditState, AppError> {
        let l = self.load()?;
        let before = l.history.layout();
        let after = match cmd {
            PageCommand::Move { pages, to } => move_pages(&before, &pages, to),
            PageCommand::Rotate { pages, delta } => {
                if delta % 90 != 0 {
                    return Err(AppError::Engine("회전은 90도 단위".into()));
                }
                rotate_pages(&before, &pages, delta)
            }
            PageCommand::Delete { pages } => delete_pages(&before, &pages)
                .ok_or_else(|| AppError::Engine("모든 페이지를 지울 수는 없음".into()))?,
            PageCommand::InsertBlank { at, width, height } => {
                if !(1.0..=14400.0).contains(&width) || !(1.0..=14400.0).contains(&height) {
                    return Err(AppError::Engine("페이지 크기가 범위를 벗어남".into()));
                }
                let slot = PageSlot::new(PageSource::Blank { width, height });
                insert_pages(&before, at, &[slot])
            }
            PageCommand::Import { at, path, password } => {
                let path = PathBuf::from(path);
                if !path.is_absolute() {
                    return Err(AppError::Io("절대 경로가 아님".into()));
                }
                let bytes = std::fs::read(&path).map_err(io_err)?;
                let title = path
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let (file, n) = l
                    .file
                    .import(&bytes, password.as_deref(), Some(title))
                    .map_err(|e| match (e.is_password(), password.is_some()) {
                        (true, true) => AppError::WrongPassword,
                        (true, false) => AppError::PasswordRequired,
                        _ => annot_err(e),
                    })?;
                let slots: Vec<PageSlot> = (0..n)
                    .map(|index| PageSlot::new(PageSource::Imported { file, index }))
                    .collect();
                insert_pages(&before, at, &slots)
            }
        };
        if after == before {
            return self.state(render, Vec::new());
        }
        self.apply(render, Op::Pages { before, after })
    }

    /// 고른 페이지만 새 파일로 쓴 바이트.
    fn export(&mut self, pages: &[u32]) -> Result<Vec<u8>, AppError> {
        let l = self.load()?;
        let s = subset(&l.history.layout(), pages);
        if s.pages.is_empty() {
            return Err(AppError::Engine("고른 페이지가 없음".into()));
        }
        l.file
            .export(
                &s.pages,
                &s.annotations,
                l.history.form(),
                l.history.decor(),
            )
            .map_err(annot_err)
    }
}

/// 열린 문서들의 편집 세션.
#[derive(Default)]
pub struct Edits {
    sessions: Mutex<HashMap<DocId, Arc<Mutex<Session>>>>,
    recovery_dir: Mutex<Option<PathBuf>>,
}

impl Edits {
    pub fn set_recovery_dir(&self, dir: PathBuf) {
        *self.recovery_dir.lock().expect("poisoned") = Some(dir);
    }

    fn recovery_dir(&self) -> Option<PathBuf> {
        self.recovery_dir.lock().expect("poisoned").clone()
    }

    pub fn register(&self, doc: DocId, path: PathBuf, password: Option<String>) {
        let s = Session {
            doc,
            path,
            password,
            revision: 0,
            loaded: None,
            transforms: HashMap::new(),
            backed_up: None,
            new_info: None,
            decor_cache: None,
            redacted: false,
            compress_cache: None,
        };
        self.sessions
            .lock()
            .expect("poisoned")
            .insert(doc, Arc::new(Mutex::new(s)));
    }

    pub fn remove(&self, doc: DocId) {
        self.sessions.lock().expect("poisoned").remove(&doc);
    }

    fn get(&self, doc: DocId) -> Result<Arc<Mutex<Session>>, AppError> {
        self.sessions
            .lock()
            .expect("poisoned")
            .get(&doc)
            .cloned()
            .ok_or(AppError::NoSuchDocument)
    }

    fn with<T>(
        &self,
        doc: DocId,
        f: impl FnOnce(&mut Session) -> Result<T, AppError>,
    ) -> Result<T, AppError> {
        let s = self.get(doc)?;
        let mut s = s.lock().expect("poisoned");
        f(&mut s)
    }

    pub fn state(&self, render: &RenderService, doc: DocId) -> Result<EditState, AppError> {
        self.with(doc, |s| s.state(render, Vec::new()))
    }

    /// 새 주석. `id`가 비어 있으면 새로 만든다.
    pub fn add(
        &self,
        render: &RenderService,
        doc: DocId,
        mut a: Annotation,
    ) -> Result<EditState, AppError> {
        if a.id.is_empty() {
            a.id = tsp_annot::new_annot_id();
        }
        self.with(doc, |s| {
            let a = s.pdf_of(render, &a)?;
            s.apply(render, Op::Add(a))
        })
    }

    /// 주석 바꾸기(같은 ID). `a`는 화면 비율 공간.
    pub fn update(
        &self,
        render: &RenderService,
        doc: DocId,
        a: Annotation,
    ) -> Result<EditState, AppError> {
        self.with(doc, |s| {
            let before = s
                .load()?
                .history
                .get(&a.id)
                .cloned()
                .ok_or_else(|| AppError::Engine("주석을 찾을 수 없음".into()))?;
            let mut after = s.pdf_of(render, &a)?;
            // 좌표가 그대로면 원래 값을 써서 변환 오차가 쌓이지 않게 한다.
            if s.view_of(render, &before)?.kind == a.kind {
                after.kind = before.kind.clone();
            }
            if after == before {
                return s.state(render, Vec::new());
            }
            s.apply(render, Op::Update { before, after })
        })
    }

    pub fn delete(
        &self,
        render: &RenderService,
        doc: DocId,
        id: &str,
    ) -> Result<EditState, AppError> {
        self.with(doc, |s| {
            let a = s
                .load()?
                .history
                .get(id)
                .cloned()
                .ok_or_else(|| AppError::Engine("주석을 찾을 수 없음".into()))?;
            s.apply(render, Op::Remove(a))
        })
    }

    pub fn undo(
        &self,
        render: &RenderService,
        doc: DocId,
        redo: bool,
    ) -> Result<EditState, AppError> {
        self.with(doc, |s| {
            let h = &mut s.load()?.history;
            let op = if redo { h.redo() } else { h.undo() };
            let Some(op) = op else {
                return s.state(render, Vec::new());
            };
            let pages = match &op {
                Op::Form { id, .. } => s.form_pages(id)?,
                _ => op.pages(),
            };
            s.refresh(render, (!op.is_structural()).then_some(pages.as_slice()))?;
            s.state(render, pages)
        })
    }

    pub fn pages(
        &self,
        render: &RenderService,
        doc: DocId,
        cmd: PageCommand,
    ) -> Result<EditState, AppError> {
        self.with(doc, |s| s.page_command(render, cmd))
    }

    /// 페이지의 편집할 수 있는 텍스트·이미지.
    pub fn page_content(
        &self,
        render: &RenderService,
        doc: DocId,
        page: u32,
    ) -> Result<PageContent, AppError> {
        self.with(doc, |s| s.page_content(render, page))
    }

    /// 페이지를 이미지 파일로 저장한다.
    #[allow(clippy::too_many_arguments)]
    pub fn export_page_image(
        &self,
        render: &RenderService,
        doc: DocId,
        page: u32,
        kind: ImageKind,
        dpi: u32,
        quality: u8,
        to: &Path,
    ) -> Result<(), AppError> {
        self.with(doc, |s| {
            s.export_page_image(render, page, kind, dpi, quality, to)
        })
    }

    /// 인쇄할 바이트(지금 편집 상태), 암호, 문서 이름.
    pub fn print_source(&self, doc: DocId) -> Result<(Vec<u8>, Option<String>, String), AppError> {
        self.with(doc, |s| {
            let bytes = s.current_bytes(None)?;
            let title = s
                .path
                .file_stem()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "TheSentPDF".into());
            Ok((bytes, s.password.clone(), title))
        })
    }

    /// 지금 상태를 줄였을 때의 크기.
    pub fn compress_preview(
        &self,
        doc: DocId,
        level: CompressLevel,
    ) -> Result<CompressReport, AppError> {
        self.with(doc, |s| s.compress_preview(level))
    }

    /// 지금 상태를 줄여 다른 파일로 저장한다(열린 문서는 그대로).
    pub fn compress_save(
        &self,
        doc: DocId,
        level: CompressLevel,
        to: &Path,
    ) -> Result<CompressReport, AppError> {
        self.with(doc, |s| s.compress_save(level, to))
    }

    /// 스캔 문서처럼 보이는가(열 때 안내용).
    pub fn looks_scanned(&self, render: &RenderService, doc: DocId) -> Result<bool, AppError> {
        self.with(doc, |s| s.looks_scanned(render))
    }

    /// 글 층이 거의 없는(스캔) 페이지들.
    pub fn scanned_pages(&self, render: &RenderService, doc: DocId) -> Result<Vec<u32>, AppError> {
        self.with(doc, |s| s.scanned_pages(render))
    }

    /// 페이지 하나의 글자 인식(기록은 바꾸지 않는다).
    pub fn recognize_page(
        &self,
        render: &RenderService,
        doc: DocId,
        page: u32,
    ) -> Result<OcrPage, AppError> {
        self.with(doc, |s| s.recognize_page(render, page))
    }

    /// 인식 결과를 보이지 않는 글자 층으로 넣는다(실행 취소 한 번).
    pub fn apply_ocr(
        &self,
        render: &RenderService,
        doc: DocId,
        results: Vec<OcrPage>,
    ) -> Result<EditState, AppError> {
        self.with(doc, |s| s.apply_ocr(render, results))
    }

    /// 영역 가리기(글자·이미지 픽셀을 지우고 검은 상자). 실행 취소할 수 있다.
    pub fn redact(
        &self,
        render: &RenderService,
        doc: DocId,
        page: u32,
        rects: Vec<[f32; 4]>,
    ) -> Result<RedactResult, AppError> {
        self.with(doc, |s| s.redact(render, page, rects))
    }

    /// 여러 페이지 가리기(실행 취소 한 번).
    pub fn redact_many(
        &self,
        render: &RenderService,
        doc: DocId,
        marks: Vec<RedactMark>,
    ) -> Result<RedactResult, AppError> {
        self.with(doc, |s| s.redact_many(render, marks))
    }

    /// 가리기용 낱말 찾기(모든 페이지).
    pub fn find_for_redaction(
        &self,
        render: &RenderService,
        doc: DocId,
        query: &str,
        options: tsp_text::SearchOptions,
    ) -> Result<Vec<RedactMark>, AppError> {
        self.with(doc, |s| s.find_for_redaction(render, query, options))
    }

    /// 암호 상태.
    pub fn security_info(&self, doc: DocId) -> Result<SecurityInfo, AppError> {
        self.with(doc, |s| s.security_info())
    }

    /// 저장할 때 적용할 암호 변경. 실행 취소할 수 있다.
    pub fn set_security(
        &self,
        render: &RenderService,
        doc: DocId,
        change: SecurityChange,
    ) -> Result<EditState, AppError> {
        self.with(doc, |s| s.set_security(render, change))
    }

    /// 워터마크·머리글/바닥글 상태.
    pub fn decor_info(&self, doc: DocId) -> Result<DecorInfo, AppError> {
        self.with(doc, |s| s.decor_info())
    }

    pub fn set_watermark(
        &self,
        render: &RenderService,
        doc: DocId,
        w: Option<Watermark>,
    ) -> Result<EditState, AppError> {
        self.with(doc, |s| s.set_watermark(render, w))
    }

    pub fn set_header_footer(
        &self,
        render: &RenderService,
        doc: DocId,
        h: Option<HeaderFooter>,
    ) -> Result<EditState, AppError> {
        self.with(doc, |s| s.set_header_footer(render, h))
    }

    /// 양식 필드(현재 값, 화면 비율 공간).
    pub fn form_fields(
        &self,
        render: &RenderService,
        doc: DocId,
    ) -> Result<Vec<FieldView>, AppError> {
        self.with(doc, |s| s.form_fields(render))
    }

    /// 양식 필드 값 바꾸기. 실행 취소할 수 있다.
    pub fn set_field(
        &self,
        render: &RenderService,
        doc: DocId,
        id: &str,
        value: FormValue,
    ) -> Result<EditState, AppError> {
        self.with(doc, |s| s.set_field(render, id, value))
    }

    /// 텍스트·이미지 내용 편집. 실행 취소할 수 있다.
    pub fn content(
        &self,
        render: &RenderService,
        doc: DocId,
        page: u32,
        cmd: ContentCommand,
    ) -> Result<EditState, AppError> {
        self.with(doc, |s| s.content_command(render, page, cmd))
    }

    /// 고른 페이지를 새 파일로 저장한다(추출). 편집 중인 문서는 그대로다.
    pub fn extract(&self, doc: DocId, pages: &[u32], to: &Path) -> Result<(), AppError> {
        self.with(doc, |s| {
            let bytes = s.export(pages)?;
            write_atomic(to, &bytes).map_err(io_err)
        })
    }

    /// 페이지 묶음마다 `dir`에 `{이름}-{n}.pdf`로 저장한다(분할). 만든 파일 경로를 돌려준다.
    pub fn split(
        &self,
        doc: DocId,
        groups: &[Vec<u32>],
        dir: &Path,
    ) -> Result<Vec<String>, AppError> {
        self.with(doc, |s| {
            let stem = s
                .path
                .file_stem()
                .map(|x| x.to_string_lossy().into_owned())
                .unwrap_or_else(|| "문서".into());
            let mut out = Vec::new();
            for (i, g) in groups.iter().enumerate() {
                let bytes = s.export(g)?;
                let path = unique_path(dir, &format!("{stem}-{}", i + 1));
                write_atomic(&path, &bytes).map_err(io_err)?;
                out.push(path.display().to_string());
            }
            Ok(out)
        })
    }

    /// 저장. `to`가 있으면 다른 이름으로 저장하고 이후 그 파일을 편집한다.
    pub fn save(
        &self,
        render: &RenderService,
        doc: DocId,
        to: Option<PathBuf>,
    ) -> Result<EditState, AppError> {
        let recovery = self.recovery_dir();
        self.with(doc, |s| {
            let target = to.unwrap_or_else(|| s.path.clone());
            let mut bytes = s.current_bytes(Some(&SaveInfo::default()))?;
            // 암호 변경은 파일 전체를 다시 쓴다(저장할 때만).
            let change = s.load()?.history.security().clone();
            let password = match &change {
                SecurityChange::Keep => s.password.clone(),
                SecurityChange::Remove => None,
                SecurityChange::Set(sec) => {
                    (!sec.user_password.is_empty()).then(|| sec.user_password.clone())
                }
            };
            if change != SecurityChange::Keep || s.redacted {
                bytes = tsp_annot::security::apply(&bytes, s.password.as_deref(), &change)
                    .map_err(annot_err)?;
            }
            write_atomic(&target, &bytes).map_err(io_err)?;
            if let Some(dir) = &recovery {
                remove_backup(dir, &s.path);
            }
            // 저장한 파일을 새 기준으로 삼는다. 실행 취소 기록은 유지한다(ID가 같으므로 비교가 이어진다).
            let file = AnnotFile::load(bytes, password.as_deref()).map_err(annot_err)?;
            s.password = password;
            let l = s.loaded.as_mut().expect("loaded");
            if l.history.has_structural() {
                // 페이지 작업은 옛 파일의 페이지 번호를 기준으로 하므로 저장 뒤에는 이어 갈 수 없다.
                l.history = History::with_pages(file.annotations().to_vec(), file.identity_pages())
                    .with_form(file.form_values());
            } else {
                l.history.mark_saved();
            }
            l.file = file;
            s.path = target;
            s.backed_up = None;
            s.decor_cache = None;
            s.redacted = false;
            s.state(render, Vec::new())
        })
    }

    /// 바뀐 문서를 복구 폴더에 백업한다. 저장된 상태면 백업을 지운다.
    pub fn backup_all(&self) {
        let Some(dir) = self.recovery_dir() else {
            return;
        };
        let sessions: Vec<_> = self
            .sessions
            .lock()
            .expect("poisoned")
            .values()
            .cloned()
            .collect();
        for s in sessions {
            let mut s = s.lock().expect("poisoned");
            let Some(l) = &s.loaded else { continue };
            if !l.history.is_dirty() {
                if s.backed_up.take().is_some() {
                    remove_backup(&dir, &s.path);
                }
                continue;
            }
            if s.backed_up == Some(s.revision) {
                continue;
            }
            match s
                .current_bytes(None)
                .and_then(|b| write_backup(&dir, &s.path, &b).map_err(io_err))
            {
                Ok(()) => {
                    s.backed_up = Some(s.revision);
                    tracing::debug!(path = %s.path.display(), "backed up");
                }
                Err(e) => tracing::warn!(error = %e, "backup failed"),
            }
        }
    }

    /// 버리고 닫을 때: 백업을 지운다.
    pub fn discard_backup(&self, doc: DocId) {
        if let (Some(dir), Ok(s)) = (self.recovery_dir(), self.get(doc)) {
            remove_backup(&dir, &s.lock().expect("poisoned").path);
        }
    }

    pub fn recovery_info(&self, doc: DocId) -> Result<Option<RecoveryInfo>, AppError> {
        let Some(dir) = self.recovery_dir() else {
            return Ok(None);
        };
        let path = self.get(doc)?.lock().expect("poisoned").path.clone();
        Ok(read_backup_info(&dir, &path))
    }

    /// 백업을 되살린다. 백업 파일(원본 + 증분 업데이트)을 새 기준으로 삼고 저장하지 않은 상태로 둔다.
    /// 저장하면 그 내용이 원래 경로에 쓰인다. 복구 이전으로는 실행 취소할 수 없다.
    pub fn restore(&self, render: &RenderService, doc: DocId) -> Result<EditState, AppError> {
        let dir = self
            .recovery_dir()
            .ok_or_else(|| AppError::Io("복구 폴더 없음".into()))?;
        self.with(doc, |s| {
            let bytes = std::fs::read(backup_paths(&dir, &s.path).0).map_err(io_err)?;
            let file = AnnotFile::load(bytes, s.password.as_deref()).map_err(annot_err)?;
            let mut history =
                History::with_pages(file.annotations().to_vec(), file.identity_pages())
                    .with_form(file.form_values());
            history.mark_unsaved();
            s.loaded = Some(Loaded { file, history });
            s.decor_cache = None;
            s.refresh(render, None)?;
            s.state(render, Vec::new())
        })
    }

    pub fn any_dirty(&self) -> bool {
        let sessions: Vec<_> = self
            .sessions
            .lock()
            .expect("poisoned")
            .values()
            .cloned()
            .collect();
        sessions.iter().any(|s| {
            s.lock()
                .expect("poisoned")
                .loaded
                .as_ref()
                .is_some_and(|l| l.history.is_dirty())
        })
    }
}

/// 같은 폴더의 임시 파일에 쓰고 fsync 후 이름을 바꾼다. 중간에 실패해도 원본이 남는다.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let dir = path.parent().unwrap_or(Path::new("."));
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy())
        .unwrap_or_default();
    let tmp = dir.join(format!(".{name}.tsp-{}.tmp", std::process::id()));
    let result = (|| {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        if let Ok(meta) = std::fs::metadata(path) {
            std::fs::set_permissions(&tmp, meta.permissions())?;
        }
        std::fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// 경로 → 안정된 해시(FNV-1a). 실행마다 같아야 다음 실행에서 백업을 찾는다.
fn path_key(path: &Path) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in path.as_os_str().as_encoded_bytes() {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{h:016x}")
}

fn backup_paths(dir: &Path, path: &Path) -> (PathBuf, PathBuf) {
    let k = path_key(path);
    (dir.join(format!("{k}.pdf")), dir.join(format!("{k}.json")))
}

/// `dir/name.pdf`, 있으면 `name (2).pdf`…
fn unique_path(dir: &Path, name: &str) -> PathBuf {
    let first = dir.join(format!("{name}.pdf"));
    if !first.exists() {
        return first;
    }
    (2..)
        .map(|n| dir.join(format!("{name} ({n}).pdf")))
        .find(|p| !p.exists())
        .expect("unbounded")
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn write_backup(dir: &Path, path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let (pdf, json) = backup_paths(dir, path);
    write_atomic(&pdf, bytes)?;
    let info = RecoveryInfo {
        path: path.display().to_string(),
        saved_at: now_ms(),
    };
    write_atomic(
        &json,
        &serde_json::to_vec(&info).map_err(std::io::Error::other)?,
    )
}

fn read_backup_info(dir: &Path, path: &Path) -> Option<RecoveryInfo> {
    let (pdf, json) = backup_paths(dir, path);
    if !pdf.is_file() {
        return None;
    }
    let info: RecoveryInfo = serde_json::from_slice(&std::fs::read(json).ok()?).ok()?;
    // 해시 충돌 방지: 경로가 같아야 한다.
    (info.path == path.display().to_string()).then_some(info)
}

fn remove_backup(dir: &Path, path: &Path) {
    let (pdf, json) = backup_paths(dir, path);
    let _ = std::fs::remove_file(pdf);
    let _ = std::fs::remove_file(json);
}

#[cfg(test)]
pub(crate) mod tests_support {
    use super::*;
    use std::sync::OnceLock;
    use tsp_annot::{AnnotKind, Rect, Rgb};

    pub fn render() -> &'static RenderService {
        static R: OnceLock<RenderService> = OnceLock::new();
        R.get_or_init(|| {
            let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../vendor/pdfium");
            RenderService::start(&dir, 64 << 20).unwrap()
        })
    }

    pub fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("tsp-edit-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    pub fn copy_corpus(name: &str, dir: &Path) -> PathBuf {
        let src = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../tests/corpus")
            .join(name);
        let dst = dir.join(name);
        std::fs::copy(src, &dst).unwrap();
        dst
    }

    pub fn square(page: u32) -> Annotation {
        Annotation {
            id: String::new(),
            page,
            kind: AnnotKind::Square {
                rect: Rect::new(0.1, 0.1, 0.5, 0.3),
                width: 2.0,
                fill: None,
            },
            color: Rgb::RED,
            opacity: 1.0,
            contents: String::new(),
            author: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::tests_support::*;
    use super::*;
    use tsp_annot::{AnnotKind, Rgb};

    #[test]
    fn affine_inverse_roundtrips() {
        // 90° 회전 페이지 비슷한 변환
        let t: Affine = [0.0, 1.0, 0.0, -1.0 / 842.0, 1.0 / 595.0, 0.0];
        let p = Point::new(100.0, 200.0);
        let q = to_pdf(&t, to_view(&t, p));
        assert!(
            (q.x - p.x).abs() < 1e-3 && (q.y - p.y).abs() < 1e-3,
            "{q:?}"
        );
    }

    #[test]
    fn add_undo_save_and_reopen() {
        let dir = scratch("save");
        let path = copy_corpus("basic-ko-en.pdf", &dir);
        let r = render();
        let info = r.open(&path, None).unwrap();
        let edits = Edits::default();
        edits.set_recovery_dir(dir.join("recovery"));
        edits.register(info.id, path.clone(), None);

        let st = edits.state(r, info.id).unwrap();
        assert!(!st.dirty && st.annotations.is_empty());

        let st = edits.add(r, info.id, square(0)).unwrap();
        assert!(st.dirty && st.can_undo);
        assert_eq!(st.pages, vec![0]);
        let a = &st.annotations[0];
        assert!(!a.id.is_empty());
        // 화면 공간으로 돌아온 좌표가 보낸 값과 같다.
        let AnnotKind::Square { rect, .. } = a.kind else {
            panic!()
        };
        assert!(
            (rect.x0 - 0.1).abs() < 1e-3 && (rect.y1 - 0.3).abs() < 1e-3,
            "{rect:?}"
        );

        // 색만 바꾸기
        let mut b = a.clone();
        b.color = Rgb::BLACK;
        let st = edits.update(r, info.id, b).unwrap();
        assert_eq!(st.annotations[0].color, Rgb::BLACK);

        // 실행 취소 → 다시 실행
        let st = edits.undo(r, info.id, false).unwrap();
        assert_eq!(st.annotations[0].color, Rgb::RED);
        let st = edits.undo(r, info.id, true).unwrap();
        assert_eq!(st.annotations[0].color, Rgb::BLACK);

        // 백업 → 복구 정보
        edits.backup_all();
        assert!(edits.recovery_info(info.id).unwrap().is_some());

        // 저장하면 깨끗해지고 백업이 지워진다.
        let st = edits.save(r, info.id, None).unwrap();
        assert!(!st.dirty && st.can_undo);
        assert!(edits.recovery_info(info.id).unwrap().is_none());

        let again = AnnotFile::load(std::fs::read(&path).unwrap(), None).unwrap();
        assert_eq!(again.annotations().len(), 1);
        assert_eq!(again.annotations()[0].color, Rgb::BLACK);

        // 저장 뒤 실행 취소하면 다시 바뀐 상태
        let st = edits.undo(r, info.id, false).unwrap();
        assert!(st.dirty);
        r.close(info.id);
    }

    #[test]
    fn restore_from_backup() {
        let dir = scratch("restore");
        let path = copy_corpus("basic-ko-en.pdf", &dir);
        let r = render();
        let recovery = dir.join("recovery");

        // 첫 실행: 주석 두 개를 넣고 백업만 남긴 채 "비정상 종료"
        let info = r.open(&path, None).unwrap();
        let edits = Edits::default();
        edits.set_recovery_dir(recovery.clone());
        edits.register(info.id, path.clone(), None);
        edits.add(r, info.id, square(0)).unwrap();
        edits.add(r, info.id, square(0)).unwrap();
        edits.backup_all();
        r.close(info.id);

        // 다음 실행
        let info = r.open(&path, None).unwrap();
        let edits = Edits::default();
        edits.set_recovery_dir(recovery);
        edits.register(info.id, path.clone(), None);
        assert!(edits.recovery_info(info.id).unwrap().is_some());
        let st = edits.restore(r, info.id).unwrap();
        assert_eq!(st.annotations.len(), 2);
        assert!(st.dirty);
        // 원본 파일은 아직 그대로
        let orig = AnnotFile::load(std::fs::read(&path).unwrap(), None).unwrap();
        assert!(orig.annotations().is_empty());
        r.close(info.id);
    }

    #[test]
    fn save_as_switches_path_and_keeps_original() {
        let dir = scratch("saveas");
        let path = copy_corpus("pages-10.pdf", &dir);
        let r = render();
        let info = r.open(&path, None).unwrap();
        let edits = Edits::default();
        edits.register(info.id, path.clone(), None);
        edits.add(r, info.id, square(3)).unwrap();
        let other = dir.join("copy.pdf");
        let st = edits.save(r, info.id, Some(other.clone())).unwrap();
        assert_eq!(st.path, other.display().to_string());
        assert!(!st.dirty);
        let orig = AnnotFile::load(std::fs::read(&path).unwrap(), None).unwrap();
        assert!(orig.annotations().is_empty());
        let copy = AnnotFile::load(std::fs::read(&other).unwrap(), None).unwrap();
        assert_eq!(copy.annotations()[0].page, 3);
        r.close(info.id);
    }
}

#[cfg(test)]
mod page_tests {
    use super::tests_support::*;
    use super::*;

    fn setup(name: &str, corpus: &str) -> (PathBuf, DocId, Edits) {
        let dir = scratch(name);
        let path = copy_corpus(corpus, &dir);
        let info = render().open(&path, None).unwrap();
        let edits = Edits::default();
        edits.set_recovery_dir(dir.join("recovery"));
        edits.register(info.id, path.clone(), None);
        (path, info.id, edits)
    }

    #[test]
    fn page_ops_undo_and_save() {
        let r = render();
        let (path, doc, edits) = setup("pageops", "pages-10.pdf");
        edits.add(r, doc, square(9)).unwrap();

        let st = edits
            .pages(
                r,
                doc,
                PageCommand::Move {
                    pages: vec![9],
                    to: 0,
                },
            )
            .unwrap();
        let info = st.doc.expect("구성 변경은 새 문서 정보를 알린다");
        assert_eq!(info.page_count, 10);
        assert_eq!(st.annotations[0].page, 0, "주석이 페이지를 따라간다");

        let st = edits
            .pages(r, doc, PageCommand::Delete { pages: vec![1, 2] })
            .unwrap();
        assert_eq!(st.doc.unwrap().page_count, 8);
        let st = edits
            .pages(
                r,
                doc,
                PageCommand::InsertBlank {
                    at: 8,
                    width: 200.0,
                    height: 300.0,
                },
            )
            .unwrap();
        let info = st.doc.unwrap();
        assert_eq!(info.page_count, 9);
        assert_eq!((info.pages[8].width, info.pages[8].height), (200.0, 300.0));
        let st = edits
            .pages(
                r,
                doc,
                PageCommand::Rotate {
                    pages: vec![0],
                    delta: 90,
                },
            )
            .unwrap();
        assert!(st.doc.is_some());

        // 실행 취소 두 번: 회전·빈 페이지가 사라진다
        edits.undo(r, doc, false).unwrap();
        let st = edits.undo(r, doc, false).unwrap();
        assert_eq!(st.doc.unwrap().page_count, 8);

        // 저장하면 구성 기록은 지워지고 파일에 반영된다
        let st = edits.save(r, doc, None).unwrap();
        assert!(!st.dirty && !st.can_undo);
        let saved = AnnotFile::load(std::fs::read(&path).unwrap(), None).unwrap();
        assert_eq!(saved.page_count(), 8);
        assert_eq!(saved.annotations()[0].page, 0);

        // 저장 뒤 다시 페이지 작업
        let st = edits
            .pages(r, doc, PageCommand::Delete { pages: vec![0] })
            .unwrap();
        assert_eq!(st.doc.unwrap().page_count, 7);
        assert!(st.annotations.is_empty());
        r.close(doc);
    }

    #[test]
    fn import_extract_and_split() {
        let r = render();
        let (path, doc, edits) = setup("import", "basic-ko-en.pdf");
        let dir = path.parent().unwrap().to_path_buf();
        let other = copy_corpus("outline-10.pdf", &dir);
        let st = edits
            .pages(
                r,
                doc,
                PageCommand::Import {
                    at: 2,
                    path: other.display().to_string(),
                    password: None,
                },
            )
            .unwrap();
        assert_eq!(st.doc.unwrap().page_count, 12);
        // 목차가 붙었다(PDFium이 읽는 목차)
        let outline = r.outline(doc).unwrap();
        assert_eq!(outline.last().unwrap().title, "outline-10");
        assert_eq!(outline.last().unwrap().page, Some(2));

        let out = dir.join("pick.pdf");
        edits.extract(doc, &[0, 5], &out).unwrap();
        assert_eq!(
            AnnotFile::load(std::fs::read(&out).unwrap(), None)
                .unwrap()
                .page_count(),
            2
        );

        let files = edits
            .split(doc, &[(0..6).collect(), (6..12).collect()], &dir)
            .unwrap();
        assert_eq!(files.len(), 2);
        assert!(files[0].ends_with("basic-ko-en-1.pdf"));
        // 같은 이름이 있으면 덮어쓰지 않는다
        let again = edits.split(doc, &[vec![0]], &dir).unwrap();
        assert!(again[0].ends_with("basic-ko-en-1 (2).pdf"), "{again:?}");

        // 암호 문서 가져오기
        let enc = copy_corpus("encrypted-aes256.pdf", &dir);
        let cmd = |pw: Option<&str>| PageCommand::Import {
            at: 0,
            path: enc.display().to_string(),
            password: pw.map(str::to_owned),
        };
        let res = edits.pages(r, doc, cmd(None));
        assert!(
            matches!(res, Err(AppError::PasswordRequired)),
            "{:?}",
            res.map(|s| s.doc.map(|d| d.page_count))
        );
        assert!(matches!(
            edits.pages(r, doc, cmd(Some("x"))),
            Err(AppError::WrongPassword)
        ));
        assert!(edits.pages(r, doc, cmd(Some("test1234"))).is_ok());
        r.close(doc);
    }

    #[test]
    fn restore_backup_with_page_changes() {
        let r = render();
        let (path, doc, edits) = setup("restorepages", "pages-10.pdf");
        edits
            .pages(
                r,
                doc,
                PageCommand::Delete {
                    pages: vec![0, 1, 2],
                },
            )
            .unwrap();
        edits.backup_all();
        r.close(doc);

        let info = r.open(&path, None).unwrap();
        let edits2 = Edits::default();
        edits2.set_recovery_dir(path.parent().unwrap().join("recovery"));
        edits2.register(info.id, path.clone(), None);
        let st = edits2.restore(r, info.id).unwrap();
        assert!(st.dirty);
        assert_eq!(st.doc.unwrap().page_count, 7);
        edits2.save(r, info.id, None).unwrap();
        assert_eq!(
            AnnotFile::load(std::fs::read(&path).unwrap(), None)
                .unwrap()
                .page_count(),
            7
        );
        r.close(info.id);
    }
}

#[cfg(test)]
mod timing {
    use super::tests_support::*;
    use super::*;

    /// 큰 문서에서 주석 하나를 넣는 데 걸리는 시간(빌드 + PDFium 다시 열기).
    #[test]
    fn edit_latency_on_long_document() {
        let dir = scratch("timing");
        let path = copy_corpus("long-1000.pdf", &dir);
        let r = render();
        let info = r.open(&path, None).unwrap();
        let edits = Edits::default();
        edits.register(info.id, path.clone(), None);
        let t = std::time::Instant::now();
        edits.state(r, info.id).unwrap();
        let load = t.elapsed();
        let mut worst = std::time::Duration::ZERO;
        for i in 0..5 {
            let t = std::time::Instant::now();
            edits.add(r, info.id, square(i * 100)).unwrap();
            worst = worst.max(t.elapsed());
        }
        eprintln!("1000쪽: 세션 열기 {load:?}, 주석 추가 최대 {worst:?}");
        r.close(info.id);
    }

    /// 완료 기준: 3개 파일(1,510쪽) 병합 + 저장 < 5초. PDFium 다시 열기와 목차 확인 포함.
    #[test]
    fn merge_three_files_end_to_end() {
        let dir = scratch("merge");
        let path = copy_corpus("long-1000.pdf", &dir);
        let others = [
            copy_corpus("long-500.pdf", &dir),
            copy_corpus("outline-10.pdf", &dir),
        ];
        let r = render();
        let t = std::time::Instant::now();
        let info = r.open(&path, None).unwrap();
        let edits = Edits::default();
        edits.register(info.id, path.clone(), None);
        let mut count = info.page_count;
        for o in &others {
            let st = edits
                .pages(
                    r,
                    info.id,
                    PageCommand::Import {
                        at: count,
                        path: o.display().to_string(),
                        password: None,
                    },
                )
                .unwrap();
            count = st.doc.unwrap().page_count;
        }
        edits.save(r, info.id, None).unwrap();
        let elapsed = t.elapsed();
        eprintln!("병합 1,510쪽(열기·가져오기 2회·저장): {elapsed:?}");
        assert_eq!(count, 1510);
        let outline = r.outline(info.id).unwrap();
        let last = outline.last().unwrap();
        assert_eq!(last.title, "outline-10");
        assert_eq!(last.page, Some(1500));
        assert!(!last.children.is_empty(), "가져온 목차 항목");
        assert!(
            last.children
                .iter()
                .all(|c| c.page.is_some_and(|p| p >= 1500))
        );
        assert!(elapsed.as_secs_f32() < 5.0);
        r.close(info.id);
    }
}
