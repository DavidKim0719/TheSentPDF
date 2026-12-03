//! 외관 스트림 안의 글(자유 텍스트 주석, 양식 값)을 **내장 서브셋 글꼴**로 쓴다.
//!
//! - 글자는 시스템 글꼴에서 고른다(한글은 Apple SD Gothic Neo 등, 없는 글자는 다른 글꼴로 넘긴다).
//!   저장할 때 쓴 글리프만 서브셋으로 넣으므로 어느 뷰어에서나 같은 모양이다.
//! - 저장 전에 [`prepare`]로 쓸 글리프를 모으고, 글꼴을 넣은 뒤 [`emit`]으로 연산을 만든다.
//!   모으지 못한 글자가 있으면(있어서는 안 되지만) 비내장 한국어 CID 글꼴로 대신 쓴다.

use std::fmt::Write;

use lopdf::content::{Content, Operation};
use lopdf::{Document, ObjectId};
use tsp_edit::FontStyle;
use tsp_edit::fonts::{self, FontBook};

use crate::appearance::ucs2_hex;
use crate::model::Rgb;

/// 쓸 글 한 줄(기준선 시작점, 외관 좌표).
#[derive(Debug, Clone, PartialEq)]
pub struct TextLine {
    pub x: f32,
    pub y: f32,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TextBlock {
    pub size: f32,
    pub color: Rgb,
    pub lines: Vec<TextLine>,
}

pub fn style() -> FontStyle {
    FontStyle::default()
}

/// 글 폭(pt).
pub fn measure(text: &str, size: f32) -> f32 {
    fonts::measure(text, &style(), size)
}

/// `width` 안에서 줄 나누기(실제 글꼴 폭).
pub fn wrap(text: &str, size: f32, width: f32) -> Vec<String> {
    fonts::wrap(text, &style(), size, width.max(1.0))
}

/// 쓸 글리프를 모은다.
pub(crate) fn prepare(block: &TextBlock, book: &mut FontBook) {
    for l in &block.lines {
        book.use_runs(&fonts::shape(&l.text, &style()));
    }
}

fn n(v: f32) -> String {
    let s = format!("{v:.3}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.into() }
}

/// 글 연산(`BT … ET`)과 쓴 글꼴(이름, 객체). `fallback`은 비내장 한국어 글꼴을 (한 번) 만든다.
pub(crate) fn emit(
    block: &TextBlock,
    book: &FontBook,
    doc: &mut Document,
    fallback: &mut dyn FnMut(&mut Document) -> ObjectId,
) -> (String, Vec<(String, ObjectId)>) {
    let mut c = String::new();
    let mut names: Vec<(String, ObjectId)> = Vec::new();
    let name_of = |id: ObjectId, names: &mut Vec<(String, ObjectId)>| match names
        .iter()
        .find(|(_, i)| *i == id)
    {
        Some((nm, _)) => nm.clone(),
        None => {
            let nm = format!("TspT{}", names.len());
            names.push((nm.clone(), id));
            nm
        }
    };
    let Rgb { r, g, b } = block.color;
    let _ = writeln!(c, "BT {} {} {} rg", n(r), n(g), n(b));
    for line in &block.lines {
        if line.text.is_empty() {
            continue;
        }
        let _ = writeln!(c, "1 0 0 1 {} {} Tm", n(line.x), n(line.y));
        for run in fonts::shape(&line.text, &style()) {
            match book.font_id(run.face) {
                Some(id) => {
                    let name = name_of(id, &mut names);
                    let tj = Content {
                        operations: vec![Operation::new("TJ", vec![book.encode(&run)])],
                    }
                    .encode()
                    .unwrap_or_default();
                    let _ = write!(c, "/{name} {} Tf ", n(block.size));
                    c.push_str(&String::from_utf8_lossy(&tj));
                    c.push('\n');
                }
                None => {
                    let id = fallback(doc);
                    let name = name_of(id, &mut names);
                    let text: String = run.glyphs.iter().map(|g| g.1).collect();
                    let _ = writeln!(c, "/{name} {} Tf {} Tj", n(block.size), ucs2_hex(&text));
                }
            }
        }
    }
    c.push_str("ET\n");
    (c, names)
}
