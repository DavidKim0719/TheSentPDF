//! 페이지 콘텐츠 스트림 읽기와 텍스트·이미지 연산자 찾기.
//!
//! PDFium은 페이지 맨 위 수준의 텍스트·이미지 객체를 콘텐츠 스트림 순서대로 하나씩 만든다
//! (텍스트는 글자를 그리는 연산자 하나당 하나, 빈 문자열은 건너뜀). 같은 규칙으로 연산자에 번호를 매기면
//! PDFium 객체 번호 ↔ 연산자 위치가 맞는다. 개수가 다르면 그 페이지는 편집하지 않는다(안전 장치).

use lopdf::content::{Content, Operation};
use lopdf::{Dictionary, Document, Object, ObjectId};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("PDF 구조: {0}")]
    Pdf(#[from] lopdf::Error),
    #[error("콘텐츠 스트림을 읽을 수 없음")]
    Unparsable,
    #[error("페이지 객체 수가 편집할 때와 다름")]
    Mismatch,
    #[error("글꼴을 넣을 수 없음")]
    Font,
    #[error("이미지를 넣을 수 없음")]
    Image,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarkKind {
    Text,
    Image,
}

/// 맨 위 수준에서 글자·이미지를 그리는 연산자의 위치.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mark {
    pub op: usize,
    pub kind: MarkKind,
}

/// 페이지의 모든 콘텐츠 스트림을 이어 붙여 연산자로 푼다.
pub fn decode_page(doc: &Document, page_id: ObjectId) -> Result<Vec<Operation>, Error> {
    let bytes = doc.get_page_content(page_id);
    // 스트림 경계에서 토큰이 붙지 않도록 get_page_content가 공백을 넣어 준다.
    Content::decode(&bytes)
        .map(|c| c.operations)
        .map_err(|_| Error::Unparsable)
}

fn non_empty_string(o: &Object) -> bool {
    matches!(o, Object::String(s, _) if !s.is_empty())
}

fn shows_text(op: &Operation) -> bool {
    match (op.operator.as_str(), op.operands.as_slice()) {
        ("Tj" | "'", [s]) => non_empty_string(s),
        ("\"", [_, _, s]) => non_empty_string(s),
        ("TJ", [Object::Array(a)]) => a.iter().any(non_empty_string),
        _ => false,
    }
}

/// 페이지 리소스(물려받은 것 포함)에서 `/XObject /name`의 하위 유형.
fn xobject_subtype(doc: &Document, page_id: ObjectId, name: &[u8]) -> Option<Vec<u8>> {
    let (direct, inherited) = doc.get_page_resources(page_id).ok()?;
    let dicts = direct.into_iter().cloned().chain(
        inherited
            .into_iter()
            .filter_map(|id| doc.get_dictionary(id).ok().cloned()),
    );
    for res in dicts {
        let Ok(xobjects) = res.get(b"XObject") else {
            continue;
        };
        let xobjects = resolve_dict(doc, xobjects)?;
        if let Ok(x) = xobjects.get(name) {
            let id = x.as_reference().ok()?;
            let stream = doc.get_object(id).ok()?.as_stream().ok()?;
            return stream
                .dict
                .get(b"Subtype")
                .ok()?
                .as_name()
                .ok()
                .map(<[u8]>::to_vec);
        }
    }
    None
}

pub(crate) fn resolve_dict<'d>(doc: &'d Document, o: &'d Object) -> Option<&'d Dictionary> {
    match o {
        Object::Dictionary(d) => Some(d),
        Object::Reference(id) => doc.get_dictionary(*id).ok(),
        _ => None,
    }
}

/// 연산자 목록에서 글자·이미지를 그리는 것들.
pub fn marks(doc: &Document, page_id: ObjectId, ops: &[Operation]) -> Vec<Mark> {
    let mut out = Vec::new();
    for (i, op) in ops.iter().enumerate() {
        let kind = if shows_text(op) {
            Some(MarkKind::Text)
        } else if op.operator == "BI" {
            Some(MarkKind::Image)
        } else if op.operator == "Do" {
            let name = op.operands.first().and_then(|o| o.as_name().ok());
            name.and_then(|n| xobject_subtype(doc, page_id, n))
                .filter(|t| t == b"Image")
                .map(|_| MarkKind::Image)
        } else {
            None
        };
        if let Some(kind) = kind {
            out.push(Mark { op: i, kind });
        }
    }
    out
}

/// 종류별 개수 (텍스트, 이미지).
pub fn counts(marks: &[Mark]) -> (usize, usize) {
    let t = marks.iter().filter(|m| m.kind == MarkKind::Text).count();
    (t, marks.len() - t)
}
