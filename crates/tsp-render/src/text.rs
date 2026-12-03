//! PDFium에서 페이지 텍스트·목차를 뽑아 tsp-text/tsp-core 모델로 바꾼다.

use pdfium_render::prelude::*;
use tsp_core::{AppError, OutlineItem, Result};
use tsp_text::{PageText, Rect};

/// 좌표 변환용 가상 비트맵 폭. 렌더와 같은 변환(`FPDF_PageToDevice`)을 써서
/// 페이지 회전·자르기 상자가 렌더 결과와 똑같이 반영된다.
const SCALE: f32 = 10_000.0;

/// 페이지 좌표(pt, 왼쪽 아래 원점) → 화면 비율 좌표(0–1, 왼쪽 위 원점, 회전 반영) 아핀 변환
/// `[ox, oy, a, b, c, d]`: `x' = ox + a·x + c·y`, `y' = oy + b·x + d·y`.
///
/// 렌더와 같은 `FPDF_PageToDevice`로 세 점을 재서 구하므로 회전·자르기 상자가 렌더 결과와 맞는다.
/// (1000pt 간격으로 재서 정수 픽셀 반올림 오차를 줄인다.)
pub(crate) fn page_affine(page: &PdfPage<'_>) -> Result<[f32; 6]> {
    let config = PdfRenderConfig::new().set_target_width(SCALE as Pixels);
    let height_px = (SCALE * page.height().value / page.width().value).round();
    let probe = |x: f32, y: f32| -> Result<(f32, f32)> {
        let (px, py) = page
            .points_to_pixels(PdfPoints::new(x), PdfPoints::new(y), &config)
            .map_err(|e| AppError::Pdf(format!("좌표 변환: {e:?}")))?;
        Ok((px as f32 / SCALE, py as f32 / height_px))
    };
    const D: f32 = 1000.0;
    let (ox, oy) = probe(0.0, 0.0)?;
    let (xx, xy) = probe(D, 0.0)?;
    let (yx, yy) = probe(0.0, D)?;
    Ok([
        ox,
        oy,
        (xx - ox) / D,
        (xy - oy) / D,
        (yx - ox) / D,
        (yy - oy) / D,
    ])
}

pub(crate) fn extract(page: &PdfPage<'_>) -> Result<PageText> {
    let text = page
        .text()
        .map_err(|e| AppError::Pdf(format!("텍스트: {e:?}")))?;
    let [ox, oy, a, b, c, d] = page_affine(page)?;
    let to_norm = |x: PdfPoints, y: PdfPoints| -> Option<(f32, f32)> {
        let (x, y) = (x.value, y.value);
        Some((ox + a * x + c * y, oy + b * x + d * y))
    };

    let chars = text.chars();
    let mut units = Vec::with_capacity(chars.len());
    for ch in chars.iter() {
        let unit = ch.unicode_value() as u16;
        let rect = if ch.is_generated().unwrap_or(false) {
            Rect::EMPTY
        } else {
            ch.loose_bounds()
                .ok()
                .and_then(|b| {
                    let (xa, ya) = to_norm(b.left(), b.top())?;
                    let (xb, yb) = to_norm(b.right(), b.bottom())?;
                    Some(Rect::new(xa, ya, xb, yb))
                })
                .unwrap_or(Rect::EMPTY)
        };
        units.push((unit, rect));
    }
    Ok(PageText::from_utf16_units(units))
}

/// 목차 트리. 순환 참조나 지나치게 큰 트리에 대비해 깊이·개수를 제한한다.
pub(crate) fn outline(doc: &PdfDocument<'_>) -> Vec<OutlineItem> {
    const MAX_DEPTH: usize = 32;
    const MAX_ITEMS: usize = 20_000;

    fn walk(first: Option<PdfBookmark<'_>>, depth: usize, budget: &mut usize) -> Vec<OutlineItem> {
        let mut out = Vec::new();
        let mut cur = first;
        while let Some(b) = cur {
            if *budget == 0 {
                break;
            }
            *budget -= 1;
            let page = match b.destination() {
                Some(d) => d.page_index().ok(),
                None => b.action().and_then(|a| {
                    a.as_local_destination_action()
                        .and_then(|l| l.destination().ok())
                        .and_then(|d| d.page_index().ok())
                }),
            }
            .map(|i| i as u32);
            let children = if depth < MAX_DEPTH {
                walk(b.first_child(), depth + 1, budget)
            } else {
                Vec::new()
            };
            out.push(OutlineItem {
                title: b.title().unwrap_or_default().trim().to_owned(),
                page,
                children,
            });
            cur = b.next_sibling();
        }
        out
    }

    let mut budget = MAX_ITEMS;
    walk(doc.bookmarks().root(), 0, &mut budget)
}
