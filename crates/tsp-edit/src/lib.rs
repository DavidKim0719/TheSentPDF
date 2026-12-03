//! 페이지 내용 편집: 콘텐츠 스트림의 텍스트·이미지 연산자 찾기, 시스템 글꼴 고르기·서브셋 임베드,
//! 새 텍스트·이미지 그리기. PDFium에 의존하지 않는다(PDFium은 화면 쪽 객체 정보를 준다).

pub mod blocks;
pub mod content;
pub mod fonts;
pub mod matrix;
pub mod model;
pub mod rewrite;

pub use model::{
    BaseImage, BaseObjects, BaseText, ContentEdits, FontStyle, ImageData, ImageEdit, NewImage,
    NewText,
};
