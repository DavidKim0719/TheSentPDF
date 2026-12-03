//! 글자 인식(OCR) 결과를 **보이지 않는 글자 층**으로 페이지에 넣는다.
//!
//! - 단어마다 렌더 모드 3(그리지 않음)으로 쓴다. 화면 모습은 그대로이고, 검색·선택·복사·화면 읽기가 된다.
//! - 단어 상자에 맞게 글자 크기와 가로 비율(`Tz`)을 정해, 선택 하이라이트가 그림 속 글자와 겹치게 한다.
//! - 글꼴은 시스템 글꼴 서브셋(쓴 글리프만)을 내장하고 `ToUnicode`로 글을 꺼낼 수 있게 한다.

use std::fmt::Write;

use lopdf::ObjectId;
use lopdf::content::{Content, Operation};
use serde::{Deserialize, Serialize};
use tsp_edit::FontStyle;
use tsp_edit::fonts::{self, FontBook, Run};

/// 인식한 단어 하나(PDF 공간).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrText {
    pub text: String,
    /// 기준선 시작점.
    pub origin: [f32; 2],
    /// 글 방향(단위 벡터).
    pub dir: [f32; 2],
    /// 글자 크기(pt).
    pub size: f32,
    /// 기준선을 따라 차지하는 길이(pt).
    pub width: f32,
}

fn n(v: f32) -> String {
    let s = format!("{v:.3}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.into() }
}

/// 단어들의 글자 묶음(글꼴 서브셋은 문서에 한 번 넣는다).
pub(crate) fn prepare(words: &[OcrText], book: &mut FontBook) -> Vec<Vec<Run>> {
    words
        .iter()
        .map(|w| {
            let runs = fonts::shape(&w.text, &FontStyle::default());
            book.use_runs(&runs);
            runs
        })
        .collect()
}

/// 보이지 않는 글자 층 콘텐츠와 쓴 글꼴(이름, 객체).
pub(crate) fn content(
    words: &[OcrText],
    runs: &[Vec<Run>],
    book: &FontBook,
) -> (Vec<u8>, Vec<(String, ObjectId)>) {
    let mut c = String::from("BT 3 Tr\n");
    let mut names: Vec<(String, ObjectId)> = Vec::new();
    for (w, rs) in words.iter().zip(runs) {
        let natural: f32 = rs.iter().map(|r| r.width(w.size)).sum();
        if natural <= 0.0 || w.size <= 0.0 {
            continue;
        }
        let tz = (w.width / natural * 100.0).clamp(1.0, 1000.0);
        let [dx, dy] = w.dir;
        let _ = writeln!(
            c,
            "{} Tz {} {} {} {} {} {} Tm",
            n(tz),
            n(dx),
            n(dy),
            n(-dy),
            n(dx),
            n(w.origin[0]),
            n(w.origin[1])
        );
        for r in rs {
            let Some(id) = book.font_id(r.face) else {
                continue;
            };
            let name = match names.iter().find(|(_, i)| *i == id) {
                Some((nm, _)) => nm.clone(),
                None => {
                    let nm = format!("TspOcr{}", names.len());
                    names.push((nm.clone(), id));
                    nm
                }
            };
            let tj = Content {
                operations: vec![Operation::new("TJ", vec![book.encode(r)])],
            }
            .encode()
            .unwrap_or_default();
            let _ = write!(c, "/{name} {} Tf ", n(w.size));
            c.push_str(&String::from_utf8_lossy(&tj));
            c.push('\n');
        }
    }
    c.push_str("ET\n");
    (c.into_bytes(), names)
}
