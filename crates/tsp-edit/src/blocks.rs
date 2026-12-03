//! 원래 텍스트 객체를 줄과 문단으로 묶는다(편집 단위).
//!
//! PDF에는 "줄"이 없다. 생성기마다 한 줄을 객체 하나로도, 단어·글자마다 따로도 쓴다.
//! 그래서 같은 방향·같은 기준선 위에 가까이 붙어 있는 객체를 한 줄로 보고,
//! 왼쪽 끝이 같고 간격이 고른 줄들을 한 문단으로 본다.

use serde::Serialize;

use crate::matrix::{self, Matrix};
use crate::model::{BaseObjects, BaseText, FontStyle, NewText};

/// 편집할 수 있는 한 줄.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Line {
    /// 이 줄을 이루는 원래 텍스트 객체 번호(왼쪽부터).
    pub objects: Vec<u32>,
    pub text: String,
    pub font: FontStyle,
    /// 화면 글자 크기(pt).
    pub size: f32,
    pub color: [f32; 3],
    /// 글자 크기 1 기준 텍스트 공간 → 페이지 공간(첫 객체의 기준점).
    pub matrix: Matrix,
    /// 페이지 공간 경계.
    pub bounds: [f32; 4],
}

/// 문단(줄 하나일 수도 있다).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Block {
    /// `lines`에서의 번호.
    pub lines: Vec<u32>,
    /// 기준선 사이 거리(pt). 줄이 하나면 글자 크기 × 1.2.
    pub line_height: f32,
    /// 문단 폭(pt, 가장 긴 줄).
    pub width: f32,
    pub bounds: [f32; 4],
}

/// 행렬에서 글자 크기(배율)를 떼어 낸다: (크기 1 행렬, 배율).
pub fn normalize(m: &Matrix, font_size: f32) -> (Matrix, f32) {
    let s = matrix::scale_x(m);
    if s <= 1e-6 {
        return (*m, font_size);
    }
    (
        [m[0] / s, m[1] / s, m[2] / s, m[3] / s, m[4], m[5]],
        font_size * s,
    )
}

fn union(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    [
        a[0].min(b[0]),
        a[1].min(b[1]),
        a[2].max(b[2]),
        a[3].max(b[3]),
    ]
}

/// 기준점을 줄의 텍스트 공간(크기 1 행렬의 역)으로 옮긴 좌표.
fn local(inv: &Matrix, x: f32, y: f32) -> (f32, f32) {
    matrix::apply(inv, x, y)
}

/// 텍스트 객체들을 줄로 묶는다. 빈 객체(공백만 그리는 등)는 붙어 있는 줄에 들어간다.
pub fn lines(base: &BaseObjects) -> Vec<Line> {
    struct Item<'a> {
        index: u32,
        t: &'a BaseText,
        unit: Matrix,
        size: f32,
    }
    let items: Vec<Item<'_>> = base
        .texts
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let (unit, size) = normalize(&t.matrix, t.font_size);
            Item {
                index: i as u32,
                t,
                unit,
                size,
            }
        })
        .collect();

    let mut out: Vec<Line> = Vec::new();
    // 줄마다: 텍스트 공간 역행렬, 지금까지 오른쪽 끝(텍스트 공간 x)
    let mut open: Vec<(Matrix, f32)> = Vec::new();
    for it in &items {
        let Some(inv) = matrix::invert(&it.unit) else {
            continue;
        };
        let blank = it.t.text.trim().is_empty();
        // 오른쪽 끝(텍스트 공간): 경계 상자의 오른쪽 위·아래 모서리 중 큰 쪽
        let right = |inv: &Matrix| {
            let b = it.t.bounds;
            local(inv, b[2], b[1]).0.max(local(inv, b[2], b[3]).0)
        };
        // 같은 방향, 같은 기준선, 왼쪽 줄 끝에 가까이 붙은 줄을 찾는다.
        let found = out.iter().zip(&open).rposition(|(l, (linv, end))| {
            let same_dir = (0..4).all(|k| (l.matrix[k] - it.unit[k]).abs() < 1e-3);
            let (x, y) = local(linv, it.unit[4], it.unit[5]);
            let tol = l.size.max(it.size);
            same_dir
                && (l.size - it.size).abs() <= 0.3 * tol
                && y.abs() < 0.2 * tol
                && x >= *end - 0.5 * tol
                && x <= *end + 2.5 * tol
        });
        match found {
            Some(k) => {
                let (linv, end) = open[k];
                let line = &mut out[k];
                if !blank {
                    let (x, _) = local(&linv, it.unit[4], it.unit[5]);
                    // 객체 사이가 띄어져 있는데 공백이 없으면 넣는다.
                    if x - end > 0.2 * line.size && !line.text.ends_with(char::is_whitespace) {
                        line.text.push(' ');
                    }
                    if line.text.trim().is_empty() {
                        line.font = it.t.font.clone();
                        line.color = it.t.color;
                    }
                    line.text.push_str(&it.t.text);
                    line.bounds = union(line.bounds, it.t.bounds);
                    open[k].1 = right(&linv).max(end);
                } else {
                    // 빈 객체는 기준점만 차지한다.
                    let (x, _) = local(&linv, it.unit[4], it.unit[5]);
                    open[k].1 = end.max(x.min(end + line.size));
                }
                line.objects.push(it.index);
            }
            None => {
                open.push((inv, if blank { 0.0 } else { right(&inv) }));
                out.push(Line {
                    objects: vec![it.index],
                    text: it.t.text.clone(),
                    font: it.t.font.clone(),
                    size: it.size,
                    color: it.t.color,
                    matrix: it.unit,
                    bounds: it.t.bounds,
                });
            }
        }
    }
    for l in &mut out {
        let trimmed = l.text.trim_end().len();
        l.text.truncate(trimmed);
    }
    out.retain(|l| !l.text.is_empty());
    out
}

/// 줄을 문단으로 묶는다: 같은 방향·크기·왼쪽 끝, 고른 줄 간격(크기의 1.0–2.0배).
pub fn blocks(lines: &[Line]) -> Vec<Block> {
    let mut out: Vec<Block> = Vec::new();
    // 위에서 아래로(첫 줄 기준 텍스트 공간 y 내림차순)
    let mut order: Vec<usize> = (0..lines.len()).collect();
    order.sort_by(|&a, &b| {
        lines[b].matrix[5]
            .partial_cmp(&lines[a].matrix[5])
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(
                lines[a].matrix[4]
                    .partial_cmp(&lines[b].matrix[4])
                    .unwrap_or(std::cmp::Ordering::Equal),
            )
    });
    for &i in &order {
        let l = &lines[i];
        let inv = matrix::invert(&l.matrix);
        let joined = out.iter_mut().rev().find_map(|b| {
            let last = &lines[*b.lines.last()? as usize];
            let first = &lines[b.lines[0] as usize];
            let same_dir = (0..4).all(|k| (last.matrix[k] - l.matrix[k]).abs() < 1e-3);
            if !same_dir || (last.size - l.size).abs() > 0.05 * l.size {
                return None;
            }
            let linv = matrix::invert(&last.matrix)?;
            let (dx, dy) = local(&linv, l.matrix[4], l.matrix[5]);
            let gap = -dy;
            let ok_gap = if b.lines.len() == 1 {
                gap >= 1.0 * l.size && gap <= 2.0 * l.size
            } else {
                (gap - b.line_height).abs() < 0.1 * l.size
            };
            (dx.abs() < 0.5 * l.size && ok_gap && first.font.bold == l.font.bold)
                .then_some((b, gap))
        });
        match (joined, inv) {
            (Some((b, gap)), Some(_)) => {
                b.line_height = gap;
                b.lines.push(i as u32);
                b.bounds = union(b.bounds, l.bounds);
            }
            _ => out.push(Block {
                lines: vec![i as u32],
                line_height: l.size * crate::rewrite::LINE_GAP,
                width: 0.0,
                bounds: l.bounds,
            }),
        }
    }
    for b in &mut out {
        b.width = b
            .lines
            .iter()
            .map(|&i| line_width(&lines[i as usize]))
            .fold(0.0, f32::max);
    }
    out
}

/// 줄 시작점부터 오른쪽 끝까지의 폭(pt).
pub fn line_width(l: &Line) -> f32 {
    let inv = matrix::invert(&l.matrix).unwrap_or(matrix::IDENTITY);
    let bb = l.bounds;
    local(&inv, bb[2], bb[1]).0.max(local(&inv, bb[2], bb[3]).0)
}

/// 한 줄을 고친 새 텍스트(원래 위치·글꼴·크기·색 그대로).
pub fn line_text(line: &Line, id: &str, text: &str) -> NewText {
    NewText {
        id: id.to_owned(),
        text: text.to_owned(),
        font: line.font.clone(),
        size: line.size,
        color: line.color,
        matrix: line.matrix,
        width: None,
        line_height: None,
    }
}

/// 다시 나눌 때 쓰는 폭: 글꼴이 바뀌어 조금 넓어져도 원래 줄 나눔이 유지되도록 약간 여유를 둔다.
pub fn wrap_width(lines: &[Line], block: &Block) -> f32 {
    let size = lines[block.lines[0] as usize].size;
    block.width * 1.02 + size * 0.25
}

/// 문단을 고친 새 텍스트: 첫 줄 위치에서 [`wrap_width`]로 다시 나눈다.
pub fn block_text(lines: &[Line], block: &Block, id: &str, text: &str) -> NewText {
    let first = &lines[block.lines[0] as usize];
    NewText {
        id: id.to_owned(),
        text: text.to_owned(),
        font: first.font.clone(),
        size: first.size,
        color: first.color,
        matrix: first.matrix,
        width: Some(wrap_width(lines, block)),
        line_height: Some(block.line_height),
    }
}

/// 문단의 원래 글. 폭이 차서 넘어간 줄은 공백으로 잇고,
/// 다음 줄 첫 낱말이 들어갈 자리가 남았는데 넘어간 줄은 일부러 바꾼 것으로 보고 줄바꿈을 남긴다.
/// 판단 기준 폭은 다시 나눌 때와 같은 [`wrap_width`]라서, 고치지 않으면 줄 나눔이 그대로다.
pub fn block_string(lines: &[Line], block: &Block) -> String {
    let width = wrap_width(lines, block);
    let mut out = String::new();
    for (k, &i) in block.lines.iter().enumerate() {
        let l = &lines[i as usize];
        if k > 0 {
            let prev = &lines[block.lines[k - 1] as usize];
            let word = l.text.split_whitespace().next().unwrap_or("");
            let need = crate::fonts::measure(&format!(" {word}"), &prev.font, prev.size);
            let hard = line_width(prev) + need <= width;
            out.push(if hard { '\n' } else { ' ' });
        }
        out.push_str(l.text.trim());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::BaseText;

    fn text(s: &str, x: f32, y: f32, size: f32, w: f32) -> BaseText {
        BaseText {
            text: s.into(),
            font: FontStyle::default(),
            font_size: 1.0,
            matrix: [size, 0.0, 0.0, size, x, y],
            bounds: [x, y - 2.0, x + w, y + size * 0.8],
            color: [0.0; 3],
        }
    }

    #[test]
    fn groups_words_into_lines_and_lines_into_blocks() {
        let base = BaseObjects {
            texts: vec![
                text("Title", 60.0, 770.0, 21.6, 80.0),
                text("Hello ", 60.0, 700.0, 12.0, 30.0),
                text("", 92.0, 700.0, 12.0, 0.0),
                text("world", 96.0, 700.0, 12.0, 28.0),
                text("second line", 60.0, 682.0, 12.0, 60.0),
                text("third line", 60.0, 664.0, 12.0, 55.0),
                text("far away", 400.0, 500.0, 12.0, 40.0),
            ],
            images: vec![],
        };
        let ls = lines(&base);
        let texts: Vec<&str> = ls.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(
            texts,
            [
                "Title",
                "Hello world",
                "second line",
                "third line",
                "far away"
            ]
        );
        assert_eq!(ls[1].objects, [1, 2, 3]);
        assert!((ls[0].size - 21.6).abs() < 1e-4);
        assert_eq!(ls[0].matrix[0], 1.0);
        let bs = blocks(&ls);
        let groups: Vec<Vec<u32>> = bs.iter().map(|b| b.lines.clone()).collect();
        assert_eq!(groups, vec![vec![0], vec![1, 2, 3], vec![4]]);
        assert!((bs[1].line_height - 18.0).abs() < 1e-3);
        // 줄 폭이 비슷하다 = 폭이 차서 넘어간 줄.
        assert_eq!(
            block_string(&ls, &bs[1]),
            "Hello world second line third line"
        );
    }
}
