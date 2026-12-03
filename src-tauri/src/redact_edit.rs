//! 가리기(redaction): 영역 안의 글자와 이미지 픽셀을 **실제로 지우고** 검은 상자를 덮는다.
//!
//! - 내용 편집과 같은 바탕([`ContentEdits`])에서 동작하므로 저장 전에는 실행 취소할 수 있다.
//! - 글자: 영역에 걸친 텍스트 객체를 지운다. 영역 밖에 남는 글자는 같은 자리·크기·색으로 다시 쓴다
//!   (글꼴은 비슷한 시스템 글꼴로 바뀐다). 어느 객체의 글자인지는 PDFium 글자 상자로 찾는다.
//! - 이미지: 영역을 덮는 픽셀을 검게 칠한 새 이미지로 바꾼다(다 덮이면 지운다). 스캔 문서도 가려진다.
//! - 적용한 뒤 PDFium으로 영역 안에 남은 글자를 다시 세어 알린다(Form XObject 안의 글 등).
//! - 선·도형 같은 벡터 그림은 지우지 않는다(검은 상자로 덮일 뿐).

use std::io::Cursor;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tsp_annot::{Op, Point, new_annot_id};
use tsp_core::AppError;
use tsp_edit::matrix::{self, Matrix};
use tsp_edit::rewrite;
use tsp_edit::{FontStyle, ImageData, ImageEdit, NewImage, NewText};
use tsp_render::{Priority, RenderService};

use super::content_edit::{image_matrix, matrix_bounds};
use super::{EditState, Session, to_pdf};

/// 화면 비율 경계 `[x0, y0, x1, y1]`(왼쪽 위 원점).
pub type ViewRect = [f32; 4];

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RedactResult {
    pub state: EditState,
    /// 가린 영역 안에 아직 남은 글자 수(0이어야 한다).
    pub leftover: u32,
}

fn err(msg: &str) -> AppError {
    AppError::Engine(msg.into())
}

/// 두 상자가 `tol`보다 많이 겹치는가.
fn overlaps(a: [f32; 4], b: [f32; 4], tol: f32) -> bool {
    a[0] < b[2] - tol && b[0] < a[2] - tol && a[1] < b[3] - tol && b[1] < a[3] - tol
}

fn contains(outer: [f32; 4], inner: [f32; 4]) -> bool {
    outer[0] <= inner[0] && outer[1] <= inner[1] && outer[2] >= inner[2] && outer[3] >= inner[3]
}

fn center(b: [f32; 4]) -> (f32, f32) {
    ((b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0)
}

fn area(b: [f32; 4]) -> f32 {
    (b[2] - b[0]).max(0.0) * (b[3] - b[1]).max(0.0)
}

/// 검은 1×1 PNG(늘려서 상자로 쓴다).
fn black_pixel() -> Result<ImageData, AppError> {
    let mut png = Vec::new();
    image::RgbaImage::from_pixel(1, 1, image::Rgba([0, 0, 0, 255]))
        .write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
        .map_err(|e| err(&e.to_string()))?;
    ImageData::from_bytes(png).map_err(AppError::Engine)
}

/// 이미지(단위 사각형 → 페이지 행렬 `m`)에서 페이지 영역들을 덮는 픽셀을 검게 칠한다.
fn blank_pixels(img: &mut image::RgbaImage, m: &Matrix, rects: &[[f32; 4]]) -> bool {
    let Some(inv) = matrix::invert(m) else {
        return false;
    };
    let (w, h) = (img.width() as f32, img.height() as f32);
    let mut any = false;
    for r in rects {
        let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for (x, y) in [(r[0], r[1]), (r[2], r[1]), (r[0], r[3]), (r[2], r[3])] {
            let (u, v) = matrix::apply(&inv, x, y);
            let (px, py) = (u * w, (1.0 - v) * h);
            x0 = x0.min(px);
            y0 = y0.min(py);
            x1 = x1.max(px);
            y1 = y1.max(py);
        }
        // 경계에 걸친 픽셀까지 칠한다.
        let xa = (x0.floor() - 1.0).clamp(0.0, w) as u32;
        let xb = (x1.ceil() + 1.0).clamp(0.0, w) as u32;
        let ya = (y0.floor() - 1.0).clamp(0.0, h) as u32;
        let yb = (y1.ceil() + 1.0).clamp(0.0, h) as u32;
        for y in ya..yb {
            for x in xa..xb {
                img.put_pixel(x, y, image::Rgba([0, 0, 0, 255]));
                any = true;
            }
        }
    }
    any
}

fn encode(img: &image::RgbaImage) -> Result<ImageData, AppError> {
    let mut png = Vec::new();
    img.write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
        .map_err(|e| err(&e.to_string()))?;
    ImageData::from_bytes(png).map_err(AppError::Engine)
}

#[derive(Clone, Copy)]
enum Src {
    Base(usize),
    New(usize),
}

/// 가리기 대상 텍스트 객체.
struct TextObj {
    src: Src,
    bounds: [f32; 4],
    origin: (f32, f32),
    /// 글 방향(단위 벡터).
    dir: (f32, f32),
    font: FontStyle,
    size: f32,
    color: [f32; 3],
    /// 한 줄이어서 기준선을 `origin`에서 쓸 수 있는지.
    single_line: bool,
}

fn unit(x: f32, y: f32) -> (f32, f32) {
    let l = (x * x + y * y).sqrt();
    if l < 1e-6 { (1.0, 0.0) } else { (x / l, y / l) }
}

fn dot(a: (f32, f32), b: (f32, f32)) -> f32 {
    a.0 * b.0 + a.1 * b.1
}

/// 남는 글자 묶음을 다시 쓸 새 텍스트.
fn rewrite_segment(o: &TextObj, chars: &[(char, [f32; 4])]) -> Option<NewText> {
    // 앞뒤 공백은 빼되 위치는 첫 글자 기준
    let first = chars.iter().position(|(c, _)| !c.is_whitespace())?;
    let last = chars.iter().rposition(|(c, _)| !c.is_whitespace())?;
    let seg = &chars[first..=last];
    let text: String = seg.iter().map(|(c, _)| *c).collect();
    let perp = (-o.dir.1, o.dir.0);
    let corners = |b: [f32; 4]| [(b[0], b[1]), (b[2], b[1]), (b[0], b[3]), (b[2], b[3])];
    let rel = |p: (f32, f32)| (p.0 - o.origin.0, p.1 - o.origin.1);
    let t = seg
        .iter()
        .flat_map(|(_, b)| corners(*b))
        .map(|p| dot(rel(p), o.dir))
        .fold(f32::MAX, f32::min);
    // 기준선: 한 줄이면 원래 것, 여러 줄이면 글자 아래쪽에서 내림만큼 올린 곳
    let s = if o.single_line {
        0.0
    } else {
        seg.iter()
            .flat_map(|(_, b)| corners(*b))
            .map(|p| dot(rel(p), perp))
            .fold(f32::MAX, f32::min)
            + o.size * 0.2
    };
    let ox = o.origin.0 + o.dir.0 * t + perp.0 * s;
    let oy = o.origin.1 + o.dir.1 * t + perp.1 * s;
    Some(NewText {
        id: format!("t-{}", new_annot_id()),
        text,
        font: o.font.clone(),
        size: o.size,
        color: o.color,
        matrix: [o.dir.0, o.dir.1, -o.dir.1, o.dir.0, ox, oy],
        width: None,
        line_height: None,
    })
}

/// 한 페이지의 가릴 영역들(화면 비율).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RedactMark {
    pub page: u32,
    pub rects: Vec<ViewRect>,
}

impl Session {
    pub(super) fn redact(
        &mut self,
        render: &RenderService,
        page: u32,
        view_rects: Vec<ViewRect>,
    ) -> Result<RedactResult, AppError> {
        self.redact_many(
            render,
            vec![RedactMark {
                page,
                rects: view_rects,
            }],
        )
    }

    /// 여러 페이지를 한 번에 가린다(실행 취소 한 번).
    pub(super) fn redact_many(
        &mut self,
        render: &RenderService,
        marks: Vec<RedactMark>,
    ) -> Result<RedactResult, AppError> {
        let mut ops = Vec::new();
        let mut checks = Vec::new();
        for m in marks {
            if let Some((op, rects)) = self.redact_page(render, m.page, m.rects)? {
                ops.push(op);
                checks.push((m.page, rects));
            }
        }
        if ops.is_empty() {
            return Err(err("가릴 영역이 없음"));
        }
        let op = if ops.len() == 1 {
            ops.pop().expect("one")
        } else {
            Op::Batch(ops)
        };
        let state = self.apply(render, op)?;
        self.redacted = true;

        // ── 확인: 영역 안에 남은 글자 ──
        let mut leftover = 0u32;
        for (page, view_rects) in checks {
            let text = render.page_text(Priority::Control, self.doc, page)?;
            let n = text
                .text
                .chars()
                .zip(text.boxes.iter())
                .filter(|(c, b)| {
                    if b.is_empty() || c.is_whitespace() {
                        return false;
                    }
                    let (cx, cy) = ((b.x0 + b.x1) / 2.0, (b.y0 + b.y1) / 2.0);
                    view_rects
                        .iter()
                        .any(|r| cx > r[0] && cx < r[2] && cy > r[1] && cy < r[3])
                })
                .count() as u32;
            if n > 0 {
                tracing::warn!(page, n, "가린 영역 안에 글자가 남음");
            }
            leftover += n;
        }
        Ok(RedactResult { state, leftover })
    }

    /// 한 페이지를 가린 편집(기록에는 아직 넣지 않는다)과 정리한 영역.
    fn redact_page(
        &mut self,
        render: &RenderService,
        page: u32,
        view_rects: Vec<ViewRect>,
    ) -> Result<Option<(Op, Vec<ViewRect>)>, AppError> {
        if page as usize >= self.load()?.history.pages().len() {
            return Err(AppError::PageOutOfRange(page));
        }
        let view_rects: Vec<ViewRect> = view_rects
            .into_iter()
            .map(|r| {
                [
                    r[0].min(r[2]),
                    r[1].min(r[3]),
                    r[0].max(r[2]),
                    r[1].max(r[3]),
                ]
            })
            .filter(|r| r[2] - r[0] > 1e-4 && r[3] - r[1] > 1e-4)
            .collect();
        if view_rects.is_empty() {
            return Ok(None);
        }
        let (mut e, editable) = self.content_of(render, page)?;
        if !editable {
            return Err(err("이 페이지는 내용 구조 때문에 가릴 수 없음"));
        }
        let t = self.transform(render, page)?;
        let pdf_box = |v: [f32; 4]| {
            let mut r = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
            for (x, y) in [(v[0], v[1]), (v[2], v[1]), (v[0], v[3]), (v[2], v[3])] {
                let p = to_pdf(&t, Point::new(x, y));
                r = [r[0].min(p.x), r[1].min(p.y), r[2].max(p.x), r[3].max(p.y)];
            }
            r
        };
        let rects: Vec<[f32; 4]> = view_rects.iter().map(|r| pdf_box(*r)).collect();
        let hit = |b: [f32; 4]| rects.iter().any(|r| overlaps(*r, b, 0.0));

        // ── 글자 ──
        let text = render.page_text(Priority::Control, self.doc, page)?;
        let chars: Vec<(char, [f32; 4])> = text
            .text
            .chars()
            .zip(text.boxes.iter())
            .filter(|(_, b)| !b.is_empty())
            .map(|(c, b)| (c, pdf_box([b.x0, b.y0, b.x1, b.y1])))
            .collect();

        let mut objs: Vec<TextObj> = Vec::new();
        for (i, b) in e.base.texts.iter().enumerate() {
            if e.removed_texts.contains(&(i as u32)) {
                continue;
            }
            let m = b.matrix;
            objs.push(TextObj {
                src: Src::Base(i),
                bounds: b.bounds,
                origin: (m[4], m[5]),
                dir: unit(m[0], m[1]),
                font: b.font.clone(),
                size: b.size_pt(),
                color: b.color,
                single_line: true,
            });
        }
        for (j, n) in e.new_texts.iter().enumerate() {
            let m = n.matrix;
            objs.push(TextObj {
                src: Src::New(j),
                bounds: rewrite::text_bounds(n),
                origin: (m[4], m[5]),
                dir: unit(m[0], m[1]),
                font: n.font.clone(),
                size: n.size,
                color: n.color,
                single_line: n.width.is_none() && !n.text.contains('\n'),
            });
        }
        // 글자 → 객체(가운데가 들어가는 가장 작은 객체)
        let mut owned: Vec<Vec<(char, [f32; 4])>> = vec![Vec::new(); objs.len()];
        for &(c, b) in &chars {
            let (cx, cy) = center(b);
            let best = objs
                .iter()
                .enumerate()
                .filter(|(_, o)| {
                    let ob = o.bounds;
                    cx >= ob[0] - 0.5 && cx <= ob[2] + 0.5 && cy >= ob[1] - 0.5 && cy <= ob[3] + 0.5
                })
                .min_by(|a, b| area(a.1.bounds).total_cmp(&area(b.1.bounds)));
            if let Some((k, _)) = best {
                owned[k].push((c, b));
            }
        }
        let mut remove_new = Vec::new();
        let mut add_texts = Vec::new();
        for (k, o) in objs.iter().enumerate() {
            if !hit(o.bounds) {
                continue;
            }
            let cs = &owned[k];
            let red: Vec<bool> = cs.iter().map(|(_, b)| hit(*b)).collect();
            if !cs.is_empty() && !red.iter().any(|&r| r) {
                continue; // 경계만 걸치고 글자는 영역 밖
            }
            match o.src {
                Src::Base(i) => {
                    e.removed_texts.insert(i as u32);
                }
                Src::New(j) => remove_new.push(j),
            }
            // 남는 글자를 묶음으로(가린 글자나 줄 바뀜에서 끊는다)
            let perp = (-o.dir.1, o.dir.0);
            let mut seg: Vec<(char, [f32; 4])> = Vec::new();
            let mut last_line: Option<f32> = None;
            for (idx, &(c, b)) in cs.iter().enumerate() {
                let line = dot(center(b), perp);
                let new_line = last_line.is_some_and(|l| (line - l).abs() > o.size * 0.5);
                if red[idx] || new_line {
                    if let Some(n) = rewrite_segment(o, &seg) {
                        add_texts.push(n);
                    }
                    seg.clear();
                }
                last_line = Some(line);
                if !red[idx] {
                    seg.push((c, b));
                }
            }
            if let Some(n) = rewrite_segment(o, &seg) {
                add_texts.push(n);
            }
        }
        remove_new.sort_unstable();
        for j in remove_new.into_iter().rev() {
            e.new_texts.remove(j);
        }
        e.new_texts.extend(add_texts);

        // ── 이미지 ──
        let mut deleted_before = 0u32;
        for i in 0..e.base.images.len() {
            let Some(m) = image_matrix(&e, i) else {
                deleted_before += 1;
                continue;
            };
            let b = matrix_bounds(&m);
            if !hit(b) {
                continue;
            }
            if rects.iter().any(|r| contains(*r, b)) {
                e.images.insert(i as u32, ImageEdit::Delete);
                continue;
            }
            let mut img = match e.images.get(&(i as u32)) {
                Some(ImageEdit::Replace { data, .. }) => image::load_from_memory(&data.bytes)
                    .map_err(|e| err(&e.to_string()))?
                    .to_rgba8(),
                // 지금 PDFium 문서에서는 앞서 지운 이미지만큼 번호가 당겨져 있다.
                _ => render.image_pixels(self.doc, page, i as u32 - deleted_before)?,
            };
            if blank_pixels(&mut img, &m, &rects) {
                e.images.insert(
                    i as u32,
                    ImageEdit::Replace {
                        data: encode(&img)?,
                        matrix: m,
                    },
                );
            }
        }
        for n in e.new_images.iter_mut() {
            let b = matrix_bounds(&n.matrix);
            if !hit(b) {
                continue;
            }
            let mut img = image::load_from_memory(&n.data.bytes)
                .map_err(|e| err(&e.to_string()))?
                .to_rgba8();
            if blank_pixels(&mut img, &n.matrix, &rects) {
                n.data = encode(&img)?;
            }
        }

        // ── 검은 상자 ──
        let black = black_pixel()?;
        for r in &rects {
            e.new_images.push(NewImage {
                id: format!("redact-{}", new_annot_id()),
                data: black.clone(),
                matrix: [r[2] - r[0], 0.0, 0.0, r[3] - r[1], r[0], r[1]],
            });
        }

        let l = self.load()?;
        let before = l.history.pages()[page as usize].content.clone();
        let after = Some(Arc::new(e));
        Ok(Some((
            Op::Content {
                page,
                before,
                after,
            },
            view_rects,
        )))
    }

    /// 가리기용으로 낱말을 모든 페이지에서 찾는다(일치마다 사각형들).
    pub(super) fn find_for_redaction(
        &mut self,
        render: &RenderService,
        query: &str,
        options: tsp_text::SearchOptions,
    ) -> Result<Vec<RedactMark>, AppError> {
        if query.trim().is_empty() {
            return Ok(Vec::new());
        }
        let count = self.load()?.history.pages().len() as u32;
        let mut out = Vec::new();
        let mut total = 0usize;
        for p in 0..count {
            let text = render.page_text(Priority::Control, self.doc, p)?;
            let mut rects = Vec::new();
            for m in tsp_text::find_all(&text, query, options) {
                for r in text.range_rects(m.start, m.end) {
                    // 글자 상자 위아래로 조금 넉넉하게
                    let pad = (r.y1 - r.y0) * 0.08;
                    rects.push([r.x0 - pad * 0.3, r.y0 - pad, r.x1 + pad * 0.3, r.y1 + pad]);
                }
                total += 1;
            }
            if !rects.is_empty() {
                out.push(RedactMark { page: p, rects });
            }
            if total > 5000 {
                break;
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::super::Edits;
    use super::super::tests_support::*;
    use tsp_annot::{Security, SecurityChange};
    use tsp_render::Priority;

    /// 페이지 글에서 `word`를 덮는 화면 비율 사각형.
    fn word_rect(text: &tsp_text::PageText, word: &str) -> [f32; 4] {
        let chars: Vec<char> = text.text.chars().collect();
        let w: Vec<char> = word.chars().collect();
        let start = (0..chars.len())
            .find(|&i| chars[i..].starts_with(&w))
            .unwrap_or_else(|| panic!("{word} 없음"));
        let mut r = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
        for b in &text.boxes[start..start + w.len()] {
            r = [
                r[0].min(b.x0),
                r[1].min(b.y0),
                r[2].max(b.x1),
                r[3].max(b.y1),
            ];
        }
        r
    }

    fn compact(s: &str) -> String {
        s.chars().filter(|c| !c.is_whitespace()).collect()
    }

    #[test]
    fn redacts_word_keeps_rest_and_rewrites_file() {
        let r = render();
        let dir = scratch("redact");
        let path = copy_corpus("basic-ko-en.pdf", &dir);
        let info = r.open(&path, None).unwrap();
        let edits = Edits::default();
        edits.register(info.id, path.clone(), None);

        let before = r.page_text(Priority::Control, info.id, 0).unwrap();
        assert!(before.text.contains("수정한"));
        let rect = word_rect(&before, "수정한");
        let res = edits.redact(r, info.id, 0, vec![rect]).unwrap();
        assert_eq!(res.leftover, 0, "가린 영역에 글자가 남으면 안 됨");
        assert!(res.state.dirty && res.state.can_undo);

        let after = r.page_text(Priority::Control, info.id, 0).unwrap();
        let c = compact(&after.text);
        assert!(!c.contains("수정"), "{}", after.text);
        assert!(
            c.contains("두번째줄") && c.contains("저장결과"),
            "남는 글은 다시 씀: {}",
            after.text
        );
        assert!(c.contains("Thirdline"), "다른 줄은 그대로");

        // 되돌리면 원래대로
        edits.undo(r, info.id, false).unwrap();
        assert!(
            r.page_text(Priority::Control, info.id, 0)
                .unwrap()
                .text
                .contains("수정한")
        );
        edits.undo(r, info.id, true).unwrap();

        edits.save(r, info.id, None).unwrap();
        r.close(info.id);
        let saved = std::fs::read(&path).unwrap();
        assert_eq!(
            String::from_utf8_lossy(&saved).matches("startxref").count(),
            1,
            "증분이 아니라 전체를 다시 써야 옛 콘텐츠가 남지 않는다"
        );
        let again = r.open(&path, None).unwrap();
        let t = r.page_text(Priority::Control, again.id, 0).unwrap();
        assert!(!compact(&t.text).contains("수정"));
        r.close(again.id);
    }

    #[test]
    fn finds_word_on_all_pages_and_redacts_in_one_step() {
        let r = render();
        let dir = scratch("redact-many");
        let path = copy_corpus("basic-ko-en.pdf", &dir);
        let info = r.open(&path, None).unwrap();
        let edits = Edits::default();
        edits.register(info.id, path.clone(), None);

        let opts = tsp_text::SearchOptions {
            case_sensitive: false,
            whole_word: false,
        };
        // "페이지"는 2쪽에 있고, "English"는 1쪽에 두 번 있다
        let marks = edits
            .find_for_redaction(r, info.id, "english", opts)
            .unwrap();
        assert_eq!(marks.len(), 1);
        assert_eq!(marks[0].page, 0);
        assert!(marks[0].rects.len() >= 2);
        let mut all = marks;
        all.extend(
            edits
                .find_for_redaction(r, info.id, "페이지", opts)
                .unwrap(),
        );
        assert!(all.iter().any(|m| m.page == 1));

        let res = edits.redact_many(r, info.id, all).unwrap();
        assert_eq!(res.leftover, 0);
        assert!(res.state.pages.contains(&0) && res.state.pages.contains(&1));
        let p0 = r.page_text(Priority::Control, info.id, 0).unwrap();
        assert!(!p0.text.to_lowercase().contains("english"), "{}", p0.text);
        let p1 = r.page_text(Priority::Control, info.id, 1).unwrap();
        assert!(!p1.text.contains("페이지"), "{}", p1.text);

        // 실행 취소 한 번으로 두 쪽 모두 되돌린다
        edits.undo(r, info.id, false).unwrap();
        assert!(
            r.page_text(Priority::Control, info.id, 0)
                .unwrap()
                .text
                .contains("English")
        );
        assert!(
            r.page_text(Priority::Control, info.id, 1)
                .unwrap()
                .text
                .contains("페이지")
        );
        assert!(!edits.state(r, info.id).unwrap().can_undo);
        r.close(info.id);
    }

    #[test]
    fn redacts_part_of_image_pixels() {
        let r = render();
        let dir = scratch("redact-img");
        std::fs::create_dir_all(dir.join("edit")).unwrap();
        let path = copy_corpus("edit/ko-myungjo-image.pdf", &dir);
        let info = r.open(&path, None).unwrap();
        let edits = Edits::default();
        edits.register(info.id, path.clone(), None);
        let objs = r.page_objects(info.id, 0).unwrap();
        let b = objs.images[0].bounds;
        // 이미지 왼쪽 절반
        let rect = [b.x0, b.y0, (b.x0 + b.x1) / 2.0, b.y1];
        let res = edits.redact(r, info.id, 0, vec![rect]).unwrap();
        assert_eq!(res.leftover, 0);
        let c = edits.page_content(r, info.id, 0).unwrap();
        assert_eq!(c.images.len(), 2, "원래 이미지(픽셀만 바뀜) + 검은 상자");

        // 바뀐 이미지의 왼쪽 위 픽셀은 검다
        let objs = r.page_objects(info.id, 0).unwrap();
        let px = r.image_pixels(info.id, 0, 0).unwrap();
        assert_eq!(objs.images[0].pixel_width, px.width());
        let p = px.get_pixel(1, 1).0;
        assert!(p[0] < 10 && p[1] < 10 && p[2] < 10, "{p:?}");
        let q = px.get_pixel(px.width() - 2, px.height() / 2).0;
        assert!(
            q[0] as u32 + q[1] as u32 + q[2] as u32 > 30,
            "오른쪽 절반은 그대로: {q:?}"
        );
        r.close(info.id);
    }

    #[test]
    fn password_applies_on_save_and_later_saves_keep_it() {
        let r = render();
        let dir = scratch("secure");
        let path = copy_corpus("basic-ko-en.pdf", &dir);
        let info = r.open(&path, None).unwrap();
        let edits = Edits::default();
        edits.register(info.id, path.clone(), None);
        assert!(!edits.security_info(info.id).unwrap().encrypted);

        let change = SecurityChange::Set(Security {
            user_password: "열어줘".into(),
            owner_password: "owner!".into(),
            allow_print: true,
            allow_copy: false,
            allow_edit: false,
            allow_annotate: true,
        });
        let st = edits.set_security(r, info.id, change.clone()).unwrap();
        assert!(st.dirty && st.can_undo);
        assert_eq!(edits.security_info(info.id).unwrap().pending, change);
        edits.save(r, info.id, None).unwrap();
        let info2 = edits.security_info(info.id).unwrap();
        assert!(info2.encrypted && info2.pending == SecurityChange::Keep);

        // 저장한 뒤 주석을 더하고 다시 저장(증분)해도 같은 암호로 열린다
        edits.add(r, info.id, square(0)).unwrap();
        edits.save(r, info.id, None).unwrap();
        r.close(info.id);
        let bytes = std::fs::read(&path).unwrap();
        assert!(tsp_annot::AnnotFile::load(bytes.clone(), None).is_err());
        let f = tsp_annot::AnnotFile::load(bytes, Some("열어줘")).unwrap();
        assert_eq!(f.annotations().len(), 1);
        let again = r.open(&path, Some("열어줘")).unwrap();
        assert_eq!(again.page_count, 2, "PDFium도 새 암호로 연다");
        r.close(again.id);
    }
}
