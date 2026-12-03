//! 페이지의 맨 위 수준 텍스트·이미지 객체(내용 편집용). 순서는 콘텐츠 스트림 순서다.

use pdfium_render::prelude::*;
use serde::Serialize;
use tsp_core::{AppError, Result};
use tsp_text::Rect;

use crate::text::page_affine;

/// 글꼴 특징(시스템 글꼴 고르기에 쓴다).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FontStyle {
    /// `/BaseFont`(서브셋 접두어 포함일 수 있음).
    pub name: String,
    pub family: String,
    pub bold: bool,
    pub italic: bool,
    pub serif: bool,
    pub mono: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TextObject {
    /// 맨 위 수준 텍스트 객체 중 몇 번째인지.
    pub index: u32,
    pub text: String,
    pub font: FontStyle,
    /// `Tf` 글자 크기(행렬 배율 전).
    pub font_size: f32,
    /// 텍스트 공간 → 페이지 공간(pt) 행렬 `[a b c d e f]`. (e, f)가 첫 글자의 기준점.
    pub matrix: [f32; 6],
    /// 화면 비율 공간 경계.
    pub bounds: Rect,
    /// 페이지 공간(pt) 경계 [x0, y0, x1, y1].
    pub pdf_bounds: [f32; 4],
    /// 채우기 색(0–1).
    pub color: [f32; 3],
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageObject {
    pub index: u32,
    /// 단위 사각형 → 페이지 공간 행렬.
    pub matrix: [f32; 6],
    pub bounds: Rect,
    pub pdf_bounds: [f32; 4],
    pub pixel_width: u32,
    pub pixel_height: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct PageObjects {
    pub texts: Vec<TextObject>,
    pub images: Vec<ImageObject>,
}

fn matrix_of(m: PdfMatrix) -> [f32; 6] {
    [m.a(), m.b(), m.c(), m.d(), m.e(), m.f()]
}

fn view_bounds(t: &[f32; 6], q: PdfQuadPoints) -> Rect {
    let [ox, oy, a, b, c, d] = *t;
    let pts = [
        (q.x1().value, q.y1().value),
        (q.x2().value, q.y2().value),
        (q.x3().value, q.y3().value),
        (q.x4().value, q.y4().value),
    ];
    let mut r = Rect {
        x0: f32::MAX,
        y0: f32::MAX,
        x1: f32::MIN,
        y1: f32::MIN,
    };
    for (x, y) in pts {
        let (vx, vy) = (ox + a * x + c * y, oy + b * x + d * y);
        r.x0 = r.x0.min(vx);
        r.y0 = r.y0.min(vy);
        r.x1 = r.x1.max(vx);
        r.y1 = r.y1.max(vy);
    }
    r
}

fn pdf_bounds(q: PdfQuadPoints) -> [f32; 4] {
    let xs = [q.x1().value, q.x2().value, q.x3().value, q.x4().value];
    let ys = [q.y1().value, q.y2().value, q.y3().value, q.y4().value];
    [
        xs.iter().copied().fold(f32::MAX, f32::min),
        ys.iter().copied().fold(f32::MAX, f32::min),
        xs.iter().copied().fold(f32::MIN, f32::max),
        ys.iter().copied().fold(f32::MIN, f32::max),
    ]
}

fn strip_subset(name: &str) -> &str {
    match name.split_once('+') {
        Some((tag, rest)) if tag.len() == 6 && tag.bytes().all(|b| b.is_ascii_uppercase()) => rest,
        _ => name,
    }
}

pub(crate) fn extract(page: &PdfPage<'_>) -> Result<PageObjects> {
    let t = page_affine(page)?;
    let mut out = PageObjects::default();
    for obj in page.objects().iter() {
        match obj.object_type() {
            PdfPageObjectType::Text => {
                let Some(text) = obj.as_text_object() else {
                    continue;
                };
                let font = text.font();
                let name = font.name();
                let lower = strip_subset(&name).to_ascii_lowercase();
                let bold = font.is_bold_reenforced()
                    || matches!(
                        font.weight(),
                        Ok(PdfFontWeight::Weight600
                            | PdfFontWeight::Weight700Bold
                            | PdfFontWeight::Weight800
                            | PdfFontWeight::Weight900)
                    )
                    || lower.contains("bold")
                    || lower.contains("black")
                    || lower.contains("heavy");
                let italic =
                    font.is_italic() || lower.contains("italic") || lower.contains("oblique");
                let color = obj
                    .fill_color()
                    .map(|c| [c.red(), c.green(), c.blue()].map(|v| v as f32 / 255.0))
                    .unwrap_or([0.0; 3]);
                let matrix = text
                    .matrix()
                    .map(matrix_of)
                    .map_err(|e| AppError::Pdf(format!("행렬: {e:?}")))?;
                let quad = obj.bounds().ok();
                let bounds = quad.map(|q| view_bounds(&t, q)).unwrap_or_default();
                let pdf_bounds = quad.map(pdf_bounds).unwrap_or_default();
                out.texts.push(TextObject {
                    index: out.texts.len() as u32,
                    text: text.text(),
                    font: FontStyle {
                        name: name.clone(),
                        family: font.family(),
                        bold,
                        italic,
                        serif: font.is_serif(),
                        mono: font.is_fixed_pitch(),
                    },
                    font_size: text.unscaled_font_size().value,
                    matrix,
                    bounds,
                    pdf_bounds,
                    color,
                });
            }
            PdfPageObjectType::Image => {
                let Some(img) = obj.as_image_object() else {
                    continue;
                };
                let matrix = img
                    .matrix()
                    .map(matrix_of)
                    .map_err(|e| AppError::Pdf(format!("행렬: {e:?}")))?;
                out.images.push(ImageObject {
                    index: out.images.len() as u32,
                    matrix,
                    bounds: obj.bounds().map(|q| view_bounds(&t, q)).unwrap_or_default(),
                    pdf_bounds: obj.bounds().map(pdf_bounds).unwrap_or_default(),
                    pixel_width: img.width().unwrap_or(0) as u32,
                    pixel_height: img.height().unwrap_or(0) as u32,
                });
            }
            _ => {}
        }
    }
    Ok(out)
}

/// 맨 위 수준 `index`번째 이미지 객체의 픽셀.
pub(crate) fn image_pixels(page: &PdfPage<'_>, index: u32) -> Result<image::RgbaImage> {
    let img = page
        .objects()
        .iter()
        .filter(|o| o.object_type() == PdfPageObjectType::Image)
        .nth(index as usize)
        .ok_or_else(|| AppError::Pdf(format!("이미지 {index} 없음")))?;
    let img = img
        .as_image_object()
        .ok_or_else(|| AppError::Pdf("이미지 객체가 아님".into()))?;
    let raw = img
        .get_raw_image()
        .map_err(|e| AppError::Pdf(format!("이미지 픽셀: {e:?}")))?;
    Ok(raw.to_rgba8())
}

impl PageObjects {
    /// 내용 편집의 기준 스냅숏.
    pub fn to_base(&self) -> tsp_edit::BaseObjects {
        tsp_edit::BaseObjects {
            texts: self
                .texts
                .iter()
                .map(|t| tsp_edit::BaseText {
                    text: t.text.clone(),
                    font: tsp_edit::FontStyle {
                        name: t.font.name.clone(),
                        bold: t.font.bold,
                        italic: t.font.italic,
                        serif: t.font.serif,
                        mono: t.font.mono,
                    },
                    font_size: t.font_size,
                    matrix: t.matrix,
                    bounds: t.pdf_bounds,
                    color: t.color,
                })
                .collect(),
            images: self
                .images
                .iter()
                .map(|i| tsp_edit::BaseImage {
                    matrix: i.matrix,
                    bounds: i.pdf_bounds,
                    pixel_width: i.pixel_width,
                    pixel_height: i.pixel_height,
                })
                .collect(),
        }
    }
}
