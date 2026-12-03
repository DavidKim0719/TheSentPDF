//! 문서 편집: 주석(모델·외관 스트림), 페이지 구성, PDF 읽기·증분 쓰기, 실행 취소 기록.
//! PDFium에 의존하지 않는다.

pub mod appearance;
pub mod compress;
pub mod convert;
pub mod decor;
pub mod forms;
pub mod history;
pub mod model;
pub mod ocr;
pub mod pages;
pub mod pdf;
pub mod security;
pub mod textout;

pub use compress::{CompressLevel, CompressReport};
pub use decor::{Decor, HeaderFooter, PageFilter, Watermark};
pub use forms::{ChoiceOption, Field, FieldKind, FormValue, FormValues, Widget};
pub use history::{History, Layout, Op};
pub use model::{AnnotKind, Annotation, Point, Quad, Rect, Rgb};
pub use ocr::OcrText;
pub use pages::{PageSlot, PageSource};
pub use pdf::{AnnotFile, SaveInfo, new_annot_id};
pub use security::{Security, SecurityChange};
