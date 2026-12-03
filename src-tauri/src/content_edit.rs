//! 텍스트·이미지 내용 편집 커맨드(편집 세션의 일부).
//!
//! - 페이지를 처음 편집할 때 PDFium의 텍스트·이미지 객체를 기준 스냅숏으로 찍어 둔다.
//!   이후 편집은 이 스냅숏의 번호로만 원래 객체를 가리키므로, 화면 쪽 번호가 바뀌어도 어긋나지 않는다.
//! - 프런트엔드에는 줄(`b{n}`)·문단(`p{n}`)·원래 이미지(`i{n}`)와 새로 넣은 텍스트·이미지(고유 ID)를
//!   화면 비율 공간 경계로 보낸다.
//! - 변경은 [`Op::Content`]로 기록되어 실행 취소된다.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tsp_annot::{Op, Point, new_annot_id};
use tsp_core::AppError;
use tsp_edit::blocks::{self, Line};
use tsp_edit::matrix::{self, Matrix};
use tsp_edit::rewrite;
use tsp_edit::{ContentEdits, FontStyle, ImageData, ImageEdit, NewImage, NewText};
use tsp_render::RenderService;

use super::{EditState, Session, io_err, to_pdf, to_view};

/// 화면 비율 공간 사각형 `[x0, y0, x1, y1]`(왼쪽 위 원점).
pub type ViewRect = [f32; 4];

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TextItem {
    pub id: String,
    pub text: String,
    pub bounds: ViewRect,
    /// 글자 크기(pt).
    pub size: f32,
    pub color: [f32; 3],
    pub font: FontStyle,
    /// 이 줄이 속한 여러 줄 문단(`p{n}`).
    pub block: Option<String>,
    /// 새로 넣거나 고친 텍스트인지.
    pub added: bool,
    /// 문단 폭이 있는 새 텍스트(여러 줄).
    pub multiline: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BlockItem {
    pub id: String,
    pub items: Vec<String>,
    pub text: String,
    pub bounds: ViewRect,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageItem {
    pub id: String,
    pub bounds: ViewRect,
    pub added: bool,
}

/// 한 페이지의 편집할 수 있는 내용.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PageContent {
    pub page: u32,
    /// 콘텐츠 연산자를 객체와 맞출 수 없으면 false(편집 불가).
    pub editable: bool,
    pub texts: Vec<TextItem>,
    pub blocks: Vec<BlockItem>,
    pub images: Vec<ImageItem>,
}

/// 내용 편집 커맨드. 좌표는 화면 비율 공간.
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum ContentCommand {
    /// 줄 또는 새 텍스트의 글을 바꾼다. 빈 글이면 지운다.
    SetText {
        id: String,
        text: String,
    },
    /// 문단 전체를 바꾼다(문단 폭에서 다시 줄을 나눈다).
    SetBlockText {
        id: String,
        text: String,
    },
    /// (x, y)는 글 상자 왼쪽 위. `width`가 있으면 그 폭에서 줄을 나눈다.
    AddText {
        x: f32,
        y: f32,
        text: String,
        size: f32,
        color: [f32; 3],
        width: Option<f32>,
        font: Option<FontStyle>,
    },
    MoveText {
        id: String,
        dx: f32,
        dy: f32,
    },
    DeleteText {
        id: String,
    },
    PlaceImage {
        id: String,
        bounds: ViewRect,
    },
    DeleteImage {
        id: String,
    },
    ReplaceImage {
        id: String,
        path: String,
    },
    /// (x, y)를 가운데로 원래 크기(최대 페이지 절반)로 넣는다.
    InsertImage {
        path: String,
        x: f32,
        y: f32,
    },
}

fn err(msg: &str) -> AppError {
    AppError::Engine(msg.into())
}

/// 페이지 공간 경계 → 화면 비율 경계.
fn view_rect(t: &super::Affine, b: [f32; 4]) -> ViewRect {
    let pts = [(b[0], b[1]), (b[2], b[1]), (b[0], b[3]), (b[2], b[3])];
    let mut r = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
    for (x, y) in pts {
        let p = to_view(t, Point::new(x, y));
        r = [r[0].min(p.x), r[1].min(p.y), r[2].max(p.x), r[3].max(p.y)];
    }
    r
}

/// 화면 비율 경계 → 페이지 공간 경계.
fn pdf_rect(t: &super::Affine, b: ViewRect) -> [f32; 4] {
    let pts = [(b[0], b[1]), (b[2], b[1]), (b[0], b[3]), (b[2], b[3])];
    let mut r = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
    for (x, y) in pts {
        let p = to_pdf(t, Point::new(x, y));
        r = [r[0].min(p.x), r[1].min(p.y), r[2].max(p.x), r[3].max(p.y)];
    }
    r
}

/// 단위 사각형 행렬의 페이지 공간 경계.
pub(super) fn matrix_bounds(m: &Matrix) -> [f32; 4] {
    let mut r = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
    for (x, y) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
        let (px, py) = matrix::apply(m, x, y);
        r = [r[0].min(px), r[1].min(py), r[2].max(px), r[3].max(py)];
    }
    r
}

/// 이미지 배치를 새 경계로 늘리고 옮긴다(뒤집힘·회전 같은 방향은 유지).
fn fit(m: &Matrix, to: [f32; 4]) -> Matrix {
    let from = matrix_bounds(m);
    let sx = (to[2] - to[0]) / (from[2] - from[0]).max(1e-6);
    let sy = (to[3] - to[1]) / (from[3] - from[1]).max(1e-6);
    let s: Matrix = [sx, 0.0, 0.0, sy, to[0] - from[0] * sx, to[1] - from[1] * sy];
    matrix::mul(m, &s)
}

fn index_of(id: &str, prefix: char) -> Option<usize> {
    id.strip_prefix(prefix)?.parse().ok()
}

/// 지금 이미지 배치(편집 반영).
pub(super) fn image_matrix(e: &ContentEdits, i: usize) -> Option<Matrix> {
    match e.images.get(&(i as u32)) {
        Some(ImageEdit::Delete) => None,
        Some(ImageEdit::Place { matrix } | ImageEdit::Replace { matrix, .. }) => Some(*matrix),
        None => Some(e.base.images.get(i)?.matrix),
    }
}

fn read_image(path: &str) -> Result<ImageData, AppError> {
    let path = std::path::Path::new(path);
    if !path.is_absolute() {
        return Err(AppError::Io("절대 경로가 아님".into()));
    }
    let bytes = std::fs::read(path).map_err(io_err)?;
    ImageData::from_bytes(bytes).map_err(AppError::Engine)
}

impl Session {
    /// 페이지의 지금 편집 상태. 편집한 적이 없으면 PDFium에서 기준 스냅숏을 찍는다.
    pub(super) fn content_of(
        &mut self,
        render: &RenderService,
        page: u32,
    ) -> Result<(ContentEdits, bool), AppError> {
        let doc = self.doc;
        let l = self.load()?;
        let slot = l
            .history
            .pages()
            .get(page as usize)
            .cloned()
            .ok_or(AppError::PageOutOfRange(page))?;
        let edits = match &slot.content {
            Some(c) => (**c).clone(),
            None => ContentEdits::new(render.page_objects(doc, page)?.to_base()),
        };
        let ok = l
            .file
            .content_matches(&slot, edits.base.texts.len(), edits.base.images.len());
        Ok((edits, ok))
    }

    pub(super) fn page_content(
        &mut self,
        render: &RenderService,
        page: u32,
    ) -> Result<PageContent, AppError> {
        let (e, editable) = self.content_of(render, page)?;
        let t = self.transform(render, page)?;
        let lines = blocks::lines(&e.base);
        let visible = |l: &Line| l.objects.iter().all(|o| !e.removed_texts.contains(o));
        let block_list = blocks::blocks(&lines);

        let mut block_of = vec![None; lines.len()];
        let mut out_blocks = Vec::new();
        for (bi, b) in block_list.iter().enumerate() {
            if b.lines.len() < 2 || !b.lines.iter().all(|&i| visible(&lines[i as usize])) {
                continue;
            }
            let id = format!("p{bi}");
            for &i in &b.lines {
                block_of[i as usize] = Some(id.clone());
            }
            out_blocks.push(BlockItem {
                id,
                items: b.lines.iter().map(|i| format!("b{i}")).collect(),
                text: blocks::block_string(&lines, b),
                bounds: view_rect(&t, b.bounds),
            });
        }

        let mut texts: Vec<TextItem> = lines
            .iter()
            .enumerate()
            .filter(|(_, l)| visible(l))
            .map(|(i, l)| TextItem {
                id: format!("b{i}"),
                text: l.text.clone(),
                bounds: view_rect(&t, l.bounds),
                size: l.size,
                color: l.color,
                font: l.font.clone(),
                block: block_of[i].clone(),
                added: false,
                multiline: false,
            })
            .collect();
        texts.extend(e.new_texts.iter().map(|n| TextItem {
            id: n.id.clone(),
            text: n.text.clone(),
            bounds: view_rect(&t, rewrite::text_bounds(n)),
            size: n.size,
            color: n.color,
            font: n.font.clone(),
            block: None,
            added: true,
            multiline: n.width.is_some(),
        }));

        let mut images: Vec<ImageItem> = (0..e.base.images.len())
            .filter_map(|i| {
                Some(ImageItem {
                    id: format!("i{i}"),
                    bounds: view_rect(&t, matrix_bounds(&image_matrix(&e, i)?)),
                    added: false,
                })
            })
            .collect();
        images.extend(e.new_images.iter().map(|n| ImageItem {
            id: n.id.clone(),
            bounds: view_rect(&t, matrix_bounds(&n.matrix)),
            added: true,
        }));

        Ok(PageContent {
            page,
            editable,
            texts,
            blocks: out_blocks,
            images,
        })
    }

    pub(super) fn content_command(
        &mut self,
        render: &RenderService,
        page: u32,
        cmd: ContentCommand,
    ) -> Result<EditState, AppError> {
        let (mut e, editable) = self.content_of(render, page)?;
        if !editable {
            return Err(err("이 페이지는 내용을 편집할 수 없음"));
        }
        let t = self.transform(render, page)?;
        let lines = blocks::lines(&e.base);
        let line = |id: &str| index_of(id, 'b').and_then(|i| lines.get(i));
        let remove_line =
            |e: &mut ContentEdits, l: &Line| e.removed_texts.extend(l.objects.iter().copied());
        let new_pos = |e: &ContentEdits, id: &str| e.new_texts.iter().position(|n| n.id == id);
        let new_id = || format!("t-{}", new_annot_id());

        match cmd {
            ContentCommand::SetText { id, text } => {
                if let Some(l) = line(&id) {
                    remove_line(&mut e, l);
                    if !text.trim().is_empty() {
                        e.new_texts.push(blocks::line_text(l, &new_id(), &text));
                    }
                } else {
                    let i = new_pos(&e, &id).ok_or_else(|| err("텍스트를 찾을 수 없음"))?;
                    if text.trim().is_empty() {
                        e.new_texts.remove(i);
                    } else {
                        e.new_texts[i].text = text;
                    }
                }
            }
            ContentCommand::SetBlockText { id, text } => {
                let bs = blocks::blocks(&lines);
                let b = index_of(&id, 'p')
                    .and_then(|i| bs.get(i))
                    .ok_or_else(|| err("문단을 찾을 수 없음"))?;
                for &i in &b.lines {
                    remove_line(&mut e, &lines[i as usize]);
                }
                if !text.trim().is_empty() {
                    e.new_texts
                        .push(blocks::block_text(&lines, b, &new_id(), &text));
                }
            }
            ContentCommand::AddText {
                x,
                y,
                text,
                size,
                color,
                width,
                font,
            } => {
                if text.trim().is_empty() {
                    return self.state(render, Vec::new());
                }
                if !(1.0..=500.0).contains(&size) {
                    return Err(err("글자 크기가 범위를 벗어남"));
                }
                let top = to_pdf(&t, Point::new(x, y));
                let width = width.map(|w| {
                    let r = to_pdf(&t, Point::new(x + w, y));
                    ((r.x - top.x).powi(2) + (r.y - top.y).powi(2)).sqrt()
                });
                e.new_texts.push(NewText {
                    id: new_id(),
                    text,
                    font: font.unwrap_or_default(),
                    size,
                    color,
                    // 상자 위쪽에서 글자 높이만큼 내려간 곳이 첫 기준선
                    matrix: [1.0, 0.0, 0.0, 1.0, top.x, top.y - size * 0.9],
                    width,
                    line_height: None,
                });
            }
            ContentCommand::MoveText { id, dx, dy } => {
                let a = to_pdf(&t, Point::new(0.0, 0.0));
                let b = to_pdf(&t, Point::new(dx, dy));
                let (mx, my) = (b.x - a.x, b.y - a.y);
                if let Some(l) = line(&id) {
                    remove_line(&mut e, l);
                    let mut n = blocks::line_text(l, &new_id(), &l.text);
                    n.matrix[4] += mx;
                    n.matrix[5] += my;
                    e.new_texts.push(n);
                } else {
                    let i = new_pos(&e, &id).ok_or_else(|| err("텍스트를 찾을 수 없음"))?;
                    e.new_texts[i].matrix[4] += mx;
                    e.new_texts[i].matrix[5] += my;
                }
            }
            ContentCommand::DeleteText { id } => {
                if let Some(l) = line(&id) {
                    remove_line(&mut e, l);
                } else if let Some(i) = new_pos(&e, &id) {
                    e.new_texts.remove(i);
                } else if let Some(b) =
                    index_of(&id, 'p').and_then(|i| blocks::blocks(&lines).get(i).cloned())
                {
                    for &i in &b.lines {
                        remove_line(&mut e, &lines[i as usize]);
                    }
                } else {
                    return Err(err("텍스트를 찾을 수 없음"));
                }
            }
            ContentCommand::PlaceImage { id, bounds } => {
                let to = pdf_rect(&t, bounds);
                if to[2] - to[0] < 1.0 || to[3] - to[1] < 1.0 {
                    return Err(err("이미지가 너무 작음"));
                }
                if let Some(i) = index_of(&id, 'i').filter(|&i| i < e.base.images.len()) {
                    let m = image_matrix(&e, i).ok_or_else(|| err("지운 이미지"))?;
                    let m = fit(&m, to);
                    let edit = match e.images.remove(&(i as u32)) {
                        Some(ImageEdit::Replace { data, .. }) => {
                            ImageEdit::Replace { data, matrix: m }
                        }
                        _ => ImageEdit::Place { matrix: m },
                    };
                    e.images.insert(i as u32, edit);
                } else {
                    let n = e
                        .new_images
                        .iter_mut()
                        .find(|n| n.id == id)
                        .ok_or_else(|| err("이미지를 찾을 수 없음"))?;
                    n.matrix = fit(&n.matrix, to);
                }
            }
            ContentCommand::DeleteImage { id } => {
                if let Some(i) = index_of(&id, 'i').filter(|&i| i < e.base.images.len()) {
                    e.images.insert(i as u32, ImageEdit::Delete);
                } else {
                    let before = e.new_images.len();
                    e.new_images.retain(|n| n.id != id);
                    if e.new_images.len() == before {
                        return Err(err("이미지를 찾을 수 없음"));
                    }
                }
            }
            ContentCommand::ReplaceImage { id, path } => {
                let data = read_image(&path)?;
                if let Some(i) = index_of(&id, 'i').filter(|&i| i < e.base.images.len()) {
                    let m = image_matrix(&e, i).ok_or_else(|| err("지운 이미지"))?;
                    e.images
                        .insert(i as u32, ImageEdit::Replace { data, matrix: m });
                } else {
                    let n = e
                        .new_images
                        .iter_mut()
                        .find(|n| n.id == id)
                        .ok_or_else(|| err("이미지를 찾을 수 없음"))?;
                    n.data = data;
                }
            }
            ContentCommand::InsertImage { path, x, y } => {
                let data = read_image(&path)?;
                let c = to_pdf(&t, Point::new(x, y));
                // 페이지 크기(pt): 화면 비율 공간 단위 사각형의 대각선
                let page = pdf_rect(&t, [0.0, 0.0, 1.0, 1.0]);
                let (pw, ph) = (page[2] - page[0], page[3] - page[1]);
                // 96 dpi로 보고, 페이지 절반을 넘지 않게
                let (mut w, mut h) = (
                    data.pixel_width as f32 * 0.75,
                    data.pixel_height as f32 * 0.75,
                );
                let k = (pw * 0.5 / w).min(ph * 0.5 / h).min(1.0);
                w *= k;
                h *= k;
                e.new_images.push(NewImage {
                    id: format!("n-{}", new_annot_id()),
                    data,
                    matrix: [w, 0.0, 0.0, h, c.x - w / 2.0, c.y - h / 2.0],
                });
            }
        }

        let l = self.load()?;
        let before = l.history.pages()[page as usize].content.clone();
        let after = (!e.is_empty()).then(|| Arc::new(e));
        if before.as_deref() == after.as_deref() {
            return self.state(render, Vec::new());
        }
        self.apply(
            render,
            Op::Content {
                page,
                before,
                after,
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::super::Edits;
    use super::super::tests_support::*;
    use super::*;
    use tsp_core::DocId;

    fn setup(name: &str, corpus: &str) -> (std::path::PathBuf, DocId, Edits) {
        let dir = scratch(name);
        std::fs::create_dir_all(dir.join("edit")).unwrap();
        let path = copy_corpus(corpus, &dir);
        let info = render().open(&path, None).unwrap();
        let edits = Edits::default();
        edits.register(info.id, path.clone(), None);
        (path, info.id, edits)
    }

    /// 진단: `TSP_PROBE=<pdf>`의 복사본을 열어 쪽마다 편집 가능 여부·줄·이미지 수를 찍는다.
    #[test]
    #[ignore]
    fn probe_file() {
        let Some(src) = std::env::var_os("TSP_PROBE") else {
            return;
        };
        let dir = scratch("probe");
        let path = dir.join("probe.pdf");
        std::fs::copy(&src, &path).unwrap();
        let r = render();
        let info = r.open(&path, None).unwrap();
        let edits = Edits::default();
        edits.register(info.id, path.clone(), None);
        for p in 0..info.page_count {
            match edits.page_content(r, info.id, p) {
                Ok(c) => eprintln!(
                    "page {p}: editable={} texts={} blocks={} images={}",
                    c.editable,
                    c.texts.len(),
                    c.blocks.len(),
                    c.images.len()
                ),
                Err(e) => eprintln!("page {p}: error {e:?}"),
            }
        }
    }

    fn text_of(c: &PageContent) -> Vec<String> {
        c.texts.iter().map(|t| t.text.clone()).collect()
    }

    #[test]
    fn edit_line_move_image_undo_save_reopen() {
        let r = render();
        let (path, doc, edits) = setup("content", "edit/en-times.pdf");
        let c = edits.page_content(r, doc, 0).unwrap();
        assert!(c.editable);
        assert_eq!(c.texts.len(), 6);
        assert_eq!(c.blocks.len(), 1, "본문 다섯 줄이 한 문단");
        assert_eq!(c.images.len(), 1);
        let line = c
            .texts
            .iter()
            .find(|t| t.text.starts_with("Editing"))
            .unwrap()
            .clone();

        // 줄 고치기
        let st = edits
            .content(
                r,
                doc,
                0,
                ContentCommand::SetText {
                    id: line.id.clone(),
                    text: "Edited line".into(),
                },
            )
            .unwrap();
        assert!(st.dirty && st.can_undo);
        assert_eq!(st.pages, vec![0]);
        let c = edits.page_content(r, doc, 0).unwrap();
        let edited = c
            .texts
            .iter()
            .find(|t| t.text == "Edited line")
            .expect("고친 줄");
        assert!(edited.added);
        assert!(
            (edited.bounds[0] - line.bounds[0]).abs() < 0.003,
            "같은 자리"
        );
        assert!(
            (edited.bounds[3] - line.bounds[3]).abs() < 0.01,
            "같은 기준선"
        );
        assert!(
            c.blocks.is_empty(),
            "고친 줄이 있는 문단은 문단으로 묶지 않는다"
        );
        assert!(
            r.page_text(tsp_render::Priority::Control, doc, 0)
                .unwrap()
                .text
                .contains("Edited line")
        );

        // 고친 줄을 다시 고치기(새 텍스트 ID)
        edits
            .content(
                r,
                doc,
                0,
                ContentCommand::SetText {
                    id: edited.id.clone(),
                    text: "Edited twice".into(),
                },
            )
            .unwrap();
        // 이미지 옮기기
        let img = c.images[0].clone();
        let to = [
            img.bounds[0] + 0.1,
            img.bounds[1] + 0.1,
            img.bounds[2] + 0.1,
            img.bounds[3] + 0.1,
        ];
        edits
            .content(
                r,
                doc,
                0,
                ContentCommand::PlaceImage {
                    id: img.id.clone(),
                    bounds: to,
                },
            )
            .unwrap();
        let c = edits.page_content(r, doc, 0).unwrap();
        let moved = &c.images[0];
        for k in 0..4 {
            assert!(
                (moved.bounds[k] - to[k]).abs() < 1e-3,
                "{:?} vs {to:?}",
                moved.bounds
            );
        }
        assert!(text_of(&c).contains(&"Edited twice".to_string()));

        // 실행 취소 두 번: 이미지 제자리, 글은 "Edited line"
        edits.undo(r, doc, false).unwrap();
        edits.undo(r, doc, false).unwrap();
        let c = edits.page_content(r, doc, 0).unwrap();
        assert!((c.images[0].bounds[0] - img.bounds[0]).abs() < 1e-3);
        assert!(text_of(&c).contains(&"Edited line".to_string()));
        edits.undo(r, doc, true).unwrap(); // 다시 실행: "Edited twice"

        // 저장 → 다시 열기
        let st = edits.save(r, doc, None).unwrap();
        assert!(
            !st.dirty && !st.can_undo,
            "내용 편집 뒤 저장하면 기록을 새로 시작"
        );
        r.close(doc);
        let info = r.open(&path, None).unwrap();
        let edits2 = Edits::default();
        edits2.register(info.id, path.clone(), None);
        let c = edits2.page_content(r, info.id, 0).unwrap();
        assert!(c.editable, "저장한 파일도 다시 편집할 수 있어야 함");
        let texts = text_of(&c);
        assert!(texts.contains(&"Edited twice".to_string()), "{texts:?}");
        assert!(!texts.iter().any(|t| t.starts_with("Editing one")));
        // 저장한 파일에서 다시 한 줄 고치기
        let t = c.texts.iter().find(|t| t.text == "Edited twice").unwrap();
        edits2
            .content(
                r,
                info.id,
                0,
                ContentCommand::SetText {
                    id: t.id.clone(),
                    text: "Third".into(),
                },
            )
            .unwrap();
        assert!(
            r.page_text(tsp_render::Priority::Control, info.id, 0)
                .unwrap()
                .text
                .contains("Third")
        );
        r.close(info.id);
    }

    #[test]
    fn add_text_and_image_then_delete() {
        let r = render();
        let (_path, doc, edits) = setup("content-add", "edit/ko-gothic.pdf");
        let png = scratch("content-png").join("dot.png");
        image::RgbaImage::from_pixel(40, 20, image::Rgba([0, 128, 0, 255]))
            .save(&png)
            .unwrap();

        edits
            .content(
                r,
                doc,
                0,
                ContentCommand::AddText {
                    x: 0.1,
                    y: 0.6,
                    text: "새 글 New text".into(),
                    size: 16.0,
                    color: [0.0, 0.0, 1.0],
                    width: None,
                    font: None,
                },
            )
            .unwrap();
        edits
            .content(
                r,
                doc,
                0,
                ContentCommand::InsertImage {
                    path: png.display().to_string(),
                    x: 0.5,
                    y: 0.8,
                },
            )
            .unwrap();
        let c = edits.page_content(r, doc, 0).unwrap();
        let t = c
            .texts
            .iter()
            .find(|t| t.text == "새 글 New text")
            .expect("새 글");
        assert!(
            (t.bounds[0] - 0.1).abs() < 0.01 && (t.bounds[1] - 0.6).abs() < 0.02,
            "{:?}",
            t.bounds
        );
        let img = c.images.iter().find(|i| i.added).expect("새 이미지");
        let cx = (img.bounds[0] + img.bounds[2]) / 2.0;
        assert!((cx - 0.5).abs() < 1e-3);
        assert!(
            r.page_text(tsp_render::Priority::Control, doc, 0)
                .unwrap()
                .text
                .contains("새 글 New text")
        );

        // 원래 문단 고치기
        let b = c.blocks[0].clone();
        edits
            .content(
                r,
                doc,
                0,
                ContentCommand::SetBlockText {
                    id: b.id.clone(),
                    text: format!("{} 덧붙임", b.text),
                },
            )
            .unwrap();
        let text = r
            .page_text(tsp_render::Priority::Control, doc, 0)
            .unwrap()
            .text
            .clone();
        assert!(text.contains("덧붙임"), "{text}");

        edits
            .content(
                r,
                doc,
                0,
                ContentCommand::DeleteImage { id: img.id.clone() },
            )
            .unwrap();
        edits
            .content(r, doc, 0, ContentCommand::DeleteText { id: t.id.clone() })
            .unwrap();
        let c = edits.page_content(r, doc, 0).unwrap();
        assert!(c.images.is_empty());
        assert!(!text_of(&c).contains(&"새 글 New text".to_string()));
        r.close(doc);
    }
}
