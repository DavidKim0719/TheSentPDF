//! TheSentPDF 공통 타입: 문서 ID, 문서 정보, 프런트엔드로 직렬화되는 오류.

use serde::{Deserialize, Serialize};
use std::fmt;

/// 열린 문서 하나를 가리키는 ID. 앱 실행 동안만 유효하다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct DocId(pub u64);

impl fmt::Display for DocId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// 페이지 크기(PDF 포인트, 1pt = 1/72인치). 페이지 회전(`/Rotate`)이 반영된 화면 기준 크기다.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PageSize {
    pub width: f32,
    pub height: f32,
}

/// 문서를 열 때 한 번에 돌려주는 정보. 뷰어는 이것으로 스크롤 높이를 미리 계산한다.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocInfo {
    pub id: DocId,
    pub path: String,
    pub title: Option<String>,
    pub page_count: u32,
    pub pages: Vec<PageSize>,
}

/// 목차(Outlines) 항목. `page`가 없으면 문서 밖을 가리키거나 대상이 없는 항목이다.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OutlineItem {
    pub title: String,
    pub page: Option<u32>,
    pub children: Vec<OutlineItem>,
}

/// 프런트엔드로 그대로 넘어가는 오류. `{ kind, message }` 형태로 직렬화된다.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, Serialize, Deserialize)]
#[serde(tag = "kind", content = "message")]
pub enum AppError {
    #[error("파일을 열 수 없음: {0}")]
    Io(String),
    #[error("PDF 오류: {0}")]
    Pdf(String),
    #[error("암호가 필요함")]
    PasswordRequired,
    #[error("암호가 맞지 않음")]
    WrongPassword,
    #[error("문서를 찾을 수 없음")]
    NoSuchDocument,
    #[error("페이지 범위를 벗어남: {0}")]
    PageOutOfRange(u32),
    #[error("PDF 엔진을 사용할 수 없음: {0}")]
    Engine(String),
}

pub type Result<T, E = AppError> = std::result::Result<T, E>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_serializes_with_kind_and_message() {
        let v = serde_json::to_value(AppError::PageOutOfRange(7)).unwrap();
        assert_eq!(
            v,
            serde_json::json!({ "kind": "PageOutOfRange", "message": 7 })
        );
        let v = serde_json::to_value(AppError::PasswordRequired).unwrap();
        assert_eq!(v, serde_json::json!({ "kind": "PasswordRequired" }));
    }

    #[test]
    fn doc_info_uses_camel_case() {
        let info = DocInfo {
            id: DocId(1),
            path: "/a.pdf".into(),
            title: None,
            page_count: 1,
            pages: vec![PageSize {
                width: 595.0,
                height: 842.0,
            }],
        };
        let v = serde_json::to_value(&info).unwrap();
        assert_eq!(v["pageCount"], 1);
        assert_eq!(v["id"], 1);
    }
}
