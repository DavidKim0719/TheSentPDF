//! 글자 인식(OCR) 커맨드(편집 세션의 일부).
//!
//! - 페이지를 300dpi 안팎으로 그려 macOS Vision에 넘기고, 단어 상자를 PDF 공간의 기준선·크기·폭으로 바꾼다.
//!   그린 그림은 화면과 같은 페이지 변환을 쓰므로 회전된 페이지도 맞다.
//! - 인식(`recognize_page`)은 기록을 바꾸지 않는다. 프런트엔드가 페이지마다 인식한 뒤
//!   `apply_ocr`로 한 번에 넣어 실행 취소 한 번으로 되돌릴 수 있게 한다.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tsp_annot::{OcrText, Op, Point};
use tsp_core::AppError;
use tsp_render::{Priority, RenderService};

use super::{EditState, Session, to_pdf};

/// 페이지 하나의 인식 결과.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrPage {
    pub page: u32,
    pub words: Vec<OcrText>,
}

/// 인식할 때 그리는 해상도(dpi)와 폭 상한(px).
const DPI: f32 = 300.0;
const MAX_PX: f32 = 5000.0;
/// 이보다 글자가 적으면 글 층이 없는(스캔) 페이지로 본다.
const SCANNED_MAX_CHARS: usize = 10;

fn sub(a: Point, b: Point) -> (f32, f32) {
    (a.x - b.x, a.y - b.y)
}

fn len(v: (f32, f32)) -> f32 {
    (v.0 * v.0 + v.1 * v.1).sqrt()
}

impl Session {
    /// 글 층이 거의 없는 페이지들.
    pub(super) fn scanned_pages(&mut self, render: &RenderService) -> Result<Vec<u32>, AppError> {
        let count = self.load()?.history.pages().len() as u32;
        let mut out = Vec::new();
        for p in 0..count {
            let has_ocr = self.load()?.history.pages()[p as usize].ocr.is_some();
            let t = render.page_text(Priority::Control, self.doc, p)?;
            let chars = t.text.chars().filter(|c| !c.is_whitespace()).count();
            if chars < SCANNED_MAX_CHARS && !has_ocr {
                out.push(p);
            }
        }
        Ok(out)
    }

    /// 스캔 문서처럼 보이는가: 앞쪽 몇 쪽에 글이 거의 없고 이미지가 있다(열 때 안내용, 가볍게).
    pub(super) fn looks_scanned(&mut self, render: &RenderService) -> Result<bool, AppError> {
        let count = self.load()?.history.pages().len() as u32;
        let sample = count.min(3);
        if sample == 0 {
            return Ok(false);
        }
        for p in 0..sample {
            if self.load()?.history.pages()[p as usize].ocr.is_some() {
                return Ok(false);
            }
            let t = render.page_text(Priority::Control, self.doc, p)?;
            if t.text.chars().filter(|c| !c.is_whitespace()).count() >= SCANNED_MAX_CHARS {
                return Ok(false);
            }
            if render.page_objects(self.doc, p)?.images.is_empty() {
                return Ok(false);
            }
        }
        Ok(true)
    }

    pub(super) fn recognize_page(
        &mut self,
        render: &RenderService,
        page: u32,
    ) -> Result<OcrPage, AppError> {
        let t = self.transform(render, page)?;
        let o = to_pdf(&t, Point::new(0.0, 0.0));
        let width_pt = len(sub(to_pdf(&t, Point::new(1.0, 0.0)), o));
        let px = (width_pt * DPI / 72.0).clamp(600.0, MAX_PX) as u32;
        let png = render.render_png_with(Priority::Control, self.doc, page, px)?;
        let lines = tsp_ocr::recognize(&png.png, &["ko-KR", "en-US"]).map_err(AppError::Engine)?;

        let mut words = Vec::new();
        for line in &lines {
            for w in &line.words {
                let [x0, y0, x1, y1] = w.bbox;
                let bl = to_pdf(&t, Point::new(x0, y1));
                let br = to_pdf(&t, Point::new(x1, y1));
                let tl = to_pdf(&t, Point::new(x0, y0));
                let along = sub(br, bl);
                let up = sub(tl, bl);
                let (wlen, h) = (len(along), len(up));
                if wlen < 0.5 || h < 0.5 {
                    continue;
                }
                let dir = [along.0 / wlen, along.1 / wlen];
                let upn = (up.0 / h, up.1 / h);
                // Vision 상자는 대략 글자 위쪽 끝~아래쪽 끝. 기준선은 아래에서 20% 위.
                let size = h * 0.9;
                let origin = [bl.x + upn.0 * h * 0.2, bl.y + upn.1 * h * 0.2];
                words.push(OcrText {
                    text: w.text.clone(),
                    origin,
                    dir,
                    size,
                    width: wlen,
                });
            }
        }
        Ok(OcrPage { page, words })
    }

    pub(super) fn apply_ocr(
        &mut self,
        render: &RenderService,
        results: Vec<OcrPage>,
    ) -> Result<EditState, AppError> {
        let l = self.load()?;
        let count = l.history.pages().len() as u32;
        let mut before = Vec::new();
        let mut after = Vec::new();
        for r in results {
            if r.page >= count {
                return Err(AppError::PageOutOfRange(r.page));
            }
            if r.words.is_empty() {
                continue;
            }
            before.push((r.page, l.history.pages()[r.page as usize].ocr.clone()));
            after.push((r.page, Some(Arc::new(r.words))));
        }
        if after.is_empty() {
            return self.state(render, Vec::new());
        }
        self.apply(render, Op::Ocr { before, after })
    }
}

#[cfg(test)]
mod tests {
    use super::super::Edits;
    use super::super::tests_support::*;
    use tsp_render::Priority;

    #[test]
    fn scan_becomes_searchable_and_saves() {
        let r = render();
        let dir = scratch("ocr");
        let path = copy_corpus("scan-ko-en.pdf", &dir);
        let info = r.open(&path, None).unwrap();
        let edits = Edits::default();
        edits.register(info.id, path.clone(), None);

        assert_eq!(edits.scanned_pages(r, info.id).unwrap(), vec![0]);
        assert!(edits.looks_scanned(r, info.id).unwrap());
        let page = edits.recognize_page(r, info.id, 0).unwrap();
        assert!(page.words.len() > 20, "{}", page.words.len());
        let st = edits.apply_ocr(r, info.id, vec![page]).unwrap();
        assert_eq!(st.pages, vec![0]);
        assert!(edits.scanned_pages(r, info.id).unwrap().is_empty());
        assert!(
            !edits.looks_scanned(r, info.id).unwrap(),
            "인식한 뒤에는 안내하지 않음"
        );

        // PDFium이 글을 꺼낸다(검색·선택). 글자 위치는 그림 속 글자와 겹친다.
        let t = r.page_text(Priority::Control, info.id, 0).unwrap();
        assert!(t.text.contains("Third"), "{}", t.text);
        assert!(t.text.contains("한글"), "{}", t.text);
        let i = t.text.chars().position(|c| c == 'T').unwrap();
        let b = t.boxes[t.text.chars().take(i).count()];
        assert!((0.05..0.15).contains(&b.x0), "제목 T의 x: {b:?}");
        assert!((0.03..0.1).contains(&b.y0), "제목 T의 y: {b:?}");

        // 되돌리기·다시 하기
        edits.undo(r, info.id, false).unwrap();
        assert!(
            r.page_text(Priority::Control, info.id, 0)
                .unwrap()
                .text
                .trim()
                .is_empty()
        );
        edits.undo(r, info.id, true).unwrap();

        edits.save(r, info.id, None).unwrap();
        r.close(info.id);
        let again = r.open(&path, None).unwrap();
        let t = r.page_text(Priority::Control, again.id, 0).unwrap();
        assert!(t.text.contains("Third line"), "{}", t.text);
        r.close(again.id);
    }
}
