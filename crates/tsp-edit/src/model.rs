//! 페이지 내용 편집 모델. 좌표는 모두 PDF 페이지 공간(pt, 왼쪽 아래 원점).
//!
//! 원래 페이지의 텍스트·이미지 객체는 PDFium의 맨 위 수준 객체 번호(콘텐츠 스트림 순서)로 가리킨다.
//! 처음 편집할 때 그 페이지 객체 목록을 [`BaseObjects`]로 찍어 두고, 이후에는 이 번호만 쓴다.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::matrix::Matrix;

/// 글꼴 특징(시스템 글꼴 고르기용).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FontStyle {
    /// 원래 글꼴 이름(서브셋 접두어 포함 가능). 새 텍스트면 비어 있을 수 있다.
    pub name: String,
    pub bold: bool,
    pub italic: bool,
    pub serif: bool,
    pub mono: bool,
}

/// 원래 텍스트 객체(편집 전 스냅숏).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BaseText {
    pub text: String,
    pub font: FontStyle,
    /// `Tf` 크기.
    pub font_size: f32,
    /// 텍스트 공간 → 페이지 공간(Tm × CTM). (e, f)가 기준점.
    pub matrix: Matrix,
    /// 페이지 공간 경계 [x0, y0, x1, y1].
    pub bounds: [f32; 4],
    pub color: [f32; 3],
}

impl BaseText {
    /// 화면에 보이는 글자 크기(pt).
    pub fn size_pt(&self) -> f32 {
        self.font_size * crate::matrix::scale_x(&self.matrix)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BaseImage {
    /// 단위 사각형 → 페이지 공간.
    pub matrix: Matrix,
    pub bounds: [f32; 4],
    pub pixel_width: u32,
    pub pixel_height: u32,
}

/// 처음 편집할 때의 페이지 객체 목록.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct BaseObjects {
    pub texts: Vec<BaseText>,
    pub images: Vec<BaseImage>,
}

/// 새로 넣는 텍스트. 한 줄이거나(폭 없음), 폭 안에서 줄을 나누는 문단.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewText {
    pub id: String,
    pub text: String,
    pub font: FontStyle,
    /// 화면 글자 크기(pt).
    pub size: f32,
    pub color: [f32; 3],
    /// 첫 줄 기준점과 방향: 글자 크기 1 기준 텍스트 공간 → 페이지 공간. 보통 `[1 0 0 1 x y]`.
    pub matrix: Matrix,
    /// 문단 폭(pt). 있으면 이 폭에서 줄을 나눈다.
    pub width: Option<f32>,
    /// 줄 간격(기준선 사이, pt). 없으면 글자 크기 × 1.2.
    pub line_height: Option<f32>,
}

/// 새 이미지 또는 바꾼 이미지의 데이터(PNG·JPEG 파일 바이트).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ImageData {
    #[serde(skip)]
    pub bytes: Arc<Vec<u8>>,
    pub pixel_width: u32,
    pub pixel_height: u32,
}

impl ImageData {
    /// PNG·JPEG 등 이미지 파일 바이트. 읽을 수 없는 그림이면 오류.
    pub fn from_bytes(bytes: Vec<u8>) -> Result<Self, String> {
        let reader = image::ImageReader::new(std::io::Cursor::new(&bytes))
            .with_guessed_format()
            .map_err(|e| e.to_string())?;
        let (w, h) = reader
            .into_dimensions()
            .map_err(|e| format!("이미지를 읽을 수 없음: {e}"))?;
        if w == 0 || h == 0 || u64::from(w) * u64::from(h) > 100_000_000 {
            return Err("이미지 크기가 범위를 벗어남".into());
        }
        Ok(ImageData {
            bytes: Arc::new(bytes),
            pixel_width: w,
            pixel_height: h,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewImage {
    pub id: String,
    pub data: ImageData,
    pub matrix: Matrix,
}

/// 원래 이미지에 대한 변경(제자리에서 바꾸므로 겹침 순서가 유지된다).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ImageEdit {
    Delete,
    /// 새 배치(단위 사각형 → 페이지 공간).
    Place {
        matrix: Matrix,
    },
    /// 다른 그림으로 바꾸고 배치도 정한다.
    Replace {
        data: ImageData,
        matrix: Matrix,
    },
}

/// 페이지 하나의 내용 편집.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContentEdits {
    pub base: BaseObjects,
    /// 지운 원래 텍스트 객체 번호.
    pub removed_texts: BTreeSet<u32>,
    pub images: BTreeMap<u32, ImageEdit>,
    /// 원래 내용 위에 차례로 그린다.
    pub new_texts: Vec<NewText>,
    pub new_images: Vec<NewImage>,
}

impl ContentEdits {
    pub fn new(base: BaseObjects) -> Self {
        ContentEdits {
            base,
            ..Default::default()
        }
    }

    pub fn is_empty(&self) -> bool {
        self.removed_texts.is_empty()
            && self.images.is_empty()
            && self.new_texts.is_empty()
            && self.new_images.is_empty()
    }
}
