//! 프런트엔드에서 호출하는 커맨드. 입력 검증 후 코어로 넘긴다.

use std::path::PathBuf;
use std::sync::Arc;

use tauri::{AppHandle, Emitter, State};
use tsp_core::{AppError, DocId, DocInfo, OutlineItem};
use tsp_render::Priority;
use tsp_text::{PageText, SearchOptions};

use crate::AppState;
use crate::edit::{
    ContentCommand, DecorInfo, EditState, FieldView, ImageKind, OcrPage, PageCommand, PageContent,
    RecoveryInfo, RedactMark, RedactResult, SecurityInfo,
};
use crate::search::{self, SearchRequest};
use tsp_annot::compress::{CompressLevel, CompressReport};
use tsp_annot::{Annotation, FormValue, HeaderFooter, SecurityChange, Watermark};

/// 블로킹 작업을 스레드 풀에서 돌려 IPC 스레드를 막지 않는다.
async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, AppError> + Send + 'static,
) -> Result<T, AppError> {
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| AppError::Engine(e.to_string()))?
}

#[tauri::command]
pub async fn open_document(
    state: State<'_, AppState>,
    path: String,
    password: Option<String>,
) -> Result<DocInfo, AppError> {
    let path = PathBuf::from(path);
    if !path.is_absolute() {
        return Err(AppError::Io("절대 경로가 아님".into()));
    }
    let render = state.render.clone();
    let pw = password.clone();
    let p = path.clone();
    let info = blocking(move || render.open(&p, pw.as_deref())).await?;
    state.edits.register(info.id, path, password);
    search::spawn_indexer(state.render.clone(), info.id, info.page_count);
    Ok(info)
}

#[tauri::command]
pub fn close_document(state: State<'_, AppState>, id: DocId) {
    // 닫기 전에 프런트엔드가 저장 여부를 물었으므로 백업은 더 필요 없다.
    state.edits.discard_backup(id);
    state.edits.remove(id);
    state.render.close(id);
}

/// 보이는 페이지의 텍스트와 글자 사각형(텍스트 선택용).
#[tauri::command]
pub async fn page_text(
    state: State<'_, AppState>,
    doc: DocId,
    page: u32,
) -> Result<Arc<PageText>, AppError> {
    let render = state.render.clone();
    blocking(move || render.page_text(Priority::Visible, doc, page)).await
}

#[tauri::command]
pub async fn outline(state: State<'_, AppState>, doc: DocId) -> Result<Vec<OutlineItem>, AppError> {
    let render = state.render.clone();
    blocking(move || render.outline(doc)).await
}

/// 검색을 시작하고 검색 ID를 돌려준다. 결과는 `search-hits`, 끝은 `search-done` 이벤트로 온다.
#[tauri::command]
pub fn start_search(
    app: AppHandle,
    state: State<'_, AppState>,
    doc: DocId,
    page_count: u32,
    query: String,
    options: SearchOptions,
) -> u64 {
    let search_id = state.search_gen.next();
    let render = state.render.clone();
    let gen_ = Arc::clone(&state.search_gen);
    let req = SearchRequest {
        search_id,
        doc,
        page_count,
        query,
        opts: options,
    };
    std::thread::spawn(move || {
        let t = std::time::Instant::now();
        let done = search::run(&render, &gen_, &req, |hits| {
            let _ = app.emit("search-hits", hits);
        });
        tracing::debug!(search_id, total = done.total, elapsed = ?t.elapsed(), "search done");
        let _ = app.emit("search-done", done);
    });
    search_id
}

#[tauri::command]
pub fn cancel_search(state: State<'_, AppState>) {
    state.search_gen.cancel();
}

/// 프런트엔드가 뜨기 전에 OS가 넘긴 파일 목록을 가져가고 비운다.
#[tauri::command]
pub fn take_pending_opens(state: State<'_, AppState>) -> Vec<String> {
    // 프런트엔드가 처음 부르는 커맨드: 시작 시간 측정용(scripts/measure-startup.sh).
    static FIRST: std::sync::Once = std::sync::Once::new();
    FIRST.call_once(|| tracing::info!("frontend ready"));
    std::mem::take(&mut *state.pending_opens.lock().expect("poisoned"))
}

// ───────────────────────── 주석 편집 ─────────────────────────

/// 편집 커맨드는 lopdf·PDFium 작업이 있어 스레드 풀에서 돈다.
async fn edit<T: Send + 'static>(
    state: &State<'_, AppState>,
    f: impl FnOnce(&crate::edit::Edits, &tsp_render::RenderService) -> Result<T, AppError>
    + Send
    + 'static,
) -> Result<T, AppError> {
    let edits = Arc::clone(&state.edits);
    let render = state.render.clone();
    blocking(move || f(&edits, &render)).await
}

#[tauri::command]
pub async fn annotations(state: State<'_, AppState>, doc: DocId) -> Result<EditState, AppError> {
    edit(&state, move |e, r| e.state(r, doc)).await
}

#[tauri::command]
pub async fn add_annotation(
    state: State<'_, AppState>,
    doc: DocId,
    annotation: Annotation,
) -> Result<EditState, AppError> {
    edit(&state, move |e, r| e.add(r, doc, annotation)).await
}

#[tauri::command]
pub async fn update_annotation(
    state: State<'_, AppState>,
    doc: DocId,
    annotation: Annotation,
) -> Result<EditState, AppError> {
    edit(&state, move |e, r| e.update(r, doc, annotation)).await
}

#[tauri::command]
pub async fn delete_annotation(
    state: State<'_, AppState>,
    doc: DocId,
    id: String,
) -> Result<EditState, AppError> {
    edit(&state, move |e, r| e.delete(r, doc, &id)).await
}

#[tauri::command]
pub async fn undo(
    state: State<'_, AppState>,
    doc: DocId,
    redo: bool,
) -> Result<EditState, AppError> {
    let st = edit(&state, move |e, r| e.undo(r, doc, redo)).await?;
    reindex(&state, &st);
    Ok(st)
}

/// 페이지 구성이 바뀌면 검색 색인을 다시 만든다(텍스트 캐시를 비웠으므로).
fn reindex(state: &State<'_, AppState>, st: &EditState) {
    if let Some(info) = &st.doc {
        search::spawn_indexer(state.render.clone(), info.id, info.page_count);
    }
}

/// 페이지 관리(순서·회전·삭제·빈 페이지·가져오기). 실행 취소할 수 있다.
#[tauri::command]
pub async fn page_command(
    state: State<'_, AppState>,
    doc: DocId,
    command: PageCommand,
) -> Result<EditState, AppError> {
    let st = edit(&state, move |e, r| e.pages(r, doc, command)).await?;
    reindex(&state, &st);
    Ok(st)
}

/// 페이지의 편집할 수 있는 텍스트·이미지(화면 비율 공간).
#[tauri::command]
pub async fn page_content(
    state: State<'_, AppState>,
    doc: DocId,
    page: u32,
) -> Result<PageContent, AppError> {
    edit(&state, move |e, r| e.page_content(r, doc, page)).await
}

/// 텍스트·이미지 내용 편집. 실행 취소할 수 있다.
#[tauri::command]
pub async fn content_command(
    state: State<'_, AppState>,
    doc: DocId,
    page: u32,
    command: ContentCommand,
) -> Result<EditState, AppError> {
    // 바뀐 페이지의 텍스트 캐시는 다시 불러올 때 비워진다(검색은 그 페이지를 다시 뽑는다).
    edit(&state, move |e, r| e.content(r, doc, page, command)).await
}

/// 페이지 하나를 PNG/JPEG 파일로 저장한다(화면과 같이 주석·편집 포함).
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn export_page_image(
    state: State<'_, AppState>,
    doc: DocId,
    page: u32,
    kind: ImageKind,
    dpi: u32,
    quality: u8,
    path: String,
) -> Result<(), AppError> {
    let to = absolute(path)?;
    edit(&state, move |e, r| {
        e.export_page_image(r, doc, page, kind, dpi, quality, &to)
    })
    .await
}

/// 이미지 파일들로 새 PDF를 만들어 저장한다.
#[tauri::command]
pub async fn images_to_pdf(
    paths: Vec<String>,
    layout: tsp_annot::convert::PageLayout,
    margin: f32,
    path: String,
) -> Result<(), AppError> {
    let out = absolute(path)?;
    tauri::async_runtime::spawn_blocking(move || {
        crate::edit::images_to_pdf(&paths, layout, margin, &out)
    })
    .await
    .map_err(|e| AppError::Engine(e.to_string()))?
}

/// 지금 상태를 줄였을 때의 크기(미리 계산).
#[tauri::command]
pub async fn compress_preview(
    state: State<'_, AppState>,
    doc: DocId,
    level: CompressLevel,
) -> Result<CompressReport, AppError> {
    edit(&state, move |e, _| e.compress_preview(doc, level)).await
}

/// 지금 상태를 줄여 다른 파일로 저장한다.
#[tauri::command]
pub async fn compress_save(
    state: State<'_, AppState>,
    doc: DocId,
    level: CompressLevel,
    path: String,
) -> Result<CompressReport, AppError> {
    let to = absolute(path)?;
    edit(&state, move |e, _| e.compress_save(doc, level, &to)).await
}

/// 스캔 문서처럼 보이는가(열 때 글자 인식 안내용).
#[tauri::command]
pub async fn looks_scanned(state: State<'_, AppState>, doc: DocId) -> Result<bool, AppError> {
    edit(&state, move |e, r| e.looks_scanned(r, doc)).await
}

/// 글 층이 거의 없는(스캔) 페이지들.
#[tauri::command]
pub async fn scanned_pages(state: State<'_, AppState>, doc: DocId) -> Result<Vec<u32>, AppError> {
    edit(&state, move |e, r| e.scanned_pages(r, doc)).await
}

/// 페이지 하나의 글자 인식(macOS Vision). 기록은 바꾸지 않는다.
#[tauri::command]
pub async fn recognize_page(
    state: State<'_, AppState>,
    doc: DocId,
    page: u32,
) -> Result<OcrPage, AppError> {
    edit(&state, move |e, r| e.recognize_page(r, doc, page)).await
}

/// 인식 결과를 보이지 않는 글자 층으로 넣는다. 실행 취소 한 번으로 되돌린다.
#[tauri::command]
pub async fn apply_ocr(
    state: State<'_, AppState>,
    doc: DocId,
    results: Vec<OcrPage>,
) -> Result<EditState, AppError> {
    edit(&state, move |e, r| e.apply_ocr(r, doc, results)).await
}

/// 영역 가리기. 화면 비율 사각형들. 실행 취소할 수 있다.
#[tauri::command]
pub async fn redact(
    state: State<'_, AppState>,
    doc: DocId,
    page: u32,
    rects: Vec<[f32; 4]>,
) -> Result<RedactResult, AppError> {
    edit(&state, move |e, r| e.redact(r, doc, page, rects)).await
}

/// 여러 페이지 가리기(표시한 영역을 한 번에). 실행 취소 한 번으로 되돌린다.
#[tauri::command]
pub async fn redact_many(
    state: State<'_, AppState>,
    doc: DocId,
    marks: Vec<RedactMark>,
) -> Result<RedactResult, AppError> {
    edit(&state, move |e, r| e.redact_many(r, doc, marks)).await
}

/// 가리기용으로 낱말을 모든 페이지에서 찾는다.
#[tauri::command]
pub async fn find_for_redaction(
    state: State<'_, AppState>,
    doc: DocId,
    query: String,
    options: SearchOptions,
) -> Result<Vec<RedactMark>, AppError> {
    edit(&state, move |e, r| {
        e.find_for_redaction(r, doc, &query, options)
    })
    .await
}

/// 암호 상태.
#[tauri::command]
pub async fn security_info(
    state: State<'_, AppState>,
    doc: DocId,
) -> Result<SecurityInfo, AppError> {
    edit(&state, move |e, _| e.security_info(doc)).await
}

/// 저장할 때 적용할 암호 변경. 실행 취소할 수 있다.
#[tauri::command]
pub async fn set_security(
    state: State<'_, AppState>,
    doc: DocId,
    change: SecurityChange,
) -> Result<EditState, AppError> {
    edit(&state, move |e, r| e.set_security(r, doc, change)).await
}

/// 워터마크·머리글/바닥글 상태.
#[tauri::command]
pub async fn decor_info(state: State<'_, AppState>, doc: DocId) -> Result<DecorInfo, AppError> {
    edit(&state, move |e, _| e.decor_info(doc)).await
}

/// 워터마크 넣기·바꾸기·빼기(`null`). 실행 취소할 수 있다.
#[tauri::command]
pub async fn set_watermark(
    state: State<'_, AppState>,
    doc: DocId,
    watermark: Option<Watermark>,
) -> Result<EditState, AppError> {
    let st = edit(&state, move |e, r| e.set_watermark(r, doc, watermark)).await?;
    reindex(&state, &st);
    Ok(st)
}

/// 머리글/바닥글 넣기·바꾸기·빼기(`null`). 실행 취소할 수 있다.
#[tauri::command]
pub async fn set_header_footer(
    state: State<'_, AppState>,
    doc: DocId,
    header_footer: Option<HeaderFooter>,
) -> Result<EditState, AppError> {
    let st = edit(&state, move |e, r| {
        e.set_header_footer(r, doc, header_footer)
    })
    .await?;
    reindex(&state, &st);
    Ok(st)
}

/// 양식 필드(현재 값, 화면 비율 공간). 양식이 없으면 빈 목록.
#[tauri::command]
pub async fn form_fields(
    state: State<'_, AppState>,
    doc: DocId,
) -> Result<Vec<FieldView>, AppError> {
    edit(&state, move |e, r| e.form_fields(r, doc)).await
}

/// 양식 필드 값 바꾸기. 실행 취소할 수 있다.
#[tauri::command]
pub async fn set_field(
    state: State<'_, AppState>,
    doc: DocId,
    id: String,
    value: FormValue,
) -> Result<EditState, AppError> {
    edit(&state, move |e, r| e.set_field(r, doc, &id, value)).await
}

fn absolute(p: String) -> Result<PathBuf, AppError> {
    let p = PathBuf::from(p);
    if p.is_absolute() {
        Ok(p)
    } else {
        Err(AppError::Io("절대 경로가 아님".into()))
    }
}

/// 고른 페이지를 새 PDF로 저장한다.
#[tauri::command]
pub async fn extract_pages(
    state: State<'_, AppState>,
    doc: DocId,
    pages: Vec<u32>,
    path: String,
) -> Result<(), AppError> {
    let to = absolute(path)?;
    edit(&state, move |e, _| e.extract(doc, &pages, &to)).await
}

/// 페이지 묶음마다 새 PDF로 저장한다. 만든 파일 경로 목록.
#[tauri::command]
pub async fn split_document(
    state: State<'_, AppState>,
    doc: DocId,
    groups: Vec<Vec<u32>>,
    dir: String,
) -> Result<Vec<String>, AppError> {
    let dir = absolute(dir)?;
    if !dir.is_dir() {
        return Err(AppError::Io("폴더가 아님".into()));
    }
    edit(&state, move |e, _| e.split(doc, &groups, &dir)).await
}

/// 저장. `path`를 주면 다른 이름으로 저장.
#[tauri::command]
pub async fn save_document(
    state: State<'_, AppState>,
    doc: DocId,
    path: Option<String>,
) -> Result<EditState, AppError> {
    let to = match path {
        Some(p) => {
            let p = PathBuf::from(p);
            if !p.is_absolute() {
                return Err(AppError::Io("절대 경로가 아님".into()));
            }
            Some(p)
        }
        None => None,
    };
    edit(&state, move |e, r| e.save(r, doc, to)).await
}

#[tauri::command]
pub fn recovery_info(
    state: State<'_, AppState>,
    doc: DocId,
) -> Result<Option<RecoveryInfo>, AppError> {
    state.edits.recovery_info(doc)
}

#[tauri::command]
pub async fn restore_recovery(
    state: State<'_, AppState>,
    doc: DocId,
) -> Result<EditState, AppError> {
    let st = edit(&state, move |e, r| e.restore(r, doc)).await?;
    reindex(&state, &st);
    Ok(st)
}

#[tauri::command]
pub fn discard_recovery(state: State<'_, AppState>, doc: DocId) {
    state.edits.discard_backup(doc);
}

/// 저장 여부를 물은 뒤 앱을 끝낸다.
#[tauri::command]
pub fn quit_app(app: AppHandle, state: State<'_, AppState>) {
    state
        .quitting
        .store(true, std::sync::atomic::Ordering::SeqCst);
    app.exit(0);
}

// ───────────────────────── 설정 ─────────────────────────

#[tauri::command]
pub fn get_settings(state: State<'_, AppState>) -> crate::settings::Settings {
    state.settings.get()
}

/// 고친 값(범위를 벗어난 값은 기본값으로)을 돌려준다.
#[tauri::command]
pub fn set_settings(
    app: AppHandle,
    state: State<'_, AppState>,
    settings: crate::settings::Settings,
) -> Result<crate::settings::Settings, AppError> {
    let before = state.settings.get().language;
    let saved = state.settings.set(settings)?;
    if saved.language != before {
        crate::menu::rebuild(&app, saved.language);
    }
    Ok(saved)
}

/// 인쇄: 지금 편집 상태를 macOS 인쇄 창으로. 인쇄했으면 true, 취소했으면 false.
#[tauri::command]
pub async fn print_document(
    app: AppHandle,
    state: State<'_, AppState>,
    doc: DocId,
) -> Result<bool, AppError> {
    let (bytes, password, title) = edit(&state, move |e, _| e.print_source(doc)).await?;
    let (tx, rx) = std::sync::mpsc::channel();
    app.run_on_main_thread(move || {
        let _ = tx.send(crate::print::print_pdf(&bytes, password.as_deref(), &title));
    })
    .map_err(|e| AppError::Engine(e.to_string()))?;
    blocking(move || {
        rx.recv()
            .map_err(|_| AppError::Engine("인쇄 창이 닫히지 않음".into()))?
            .map_err(AppError::Engine)
    })
    .await
}
