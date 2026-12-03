//! 페이지 텍스트 모델과 검색. PDFium에 의존하지 않는 순수 로직이다.
//!
//! - 좌표는 화면 기준(왼쪽 위 원점, 페이지 회전 반영)으로 0–1 비율로 정규화한다.
//!   프런트엔드는 페이지 표시 크기(px)를 곱하기만 하면 된다.
//! - `text`의 n번째 문자(char)와 `boxes[n]`이 짝을 이룬다.

use serde::{Deserialize, Serialize};

/// 정규화된 사각형(0–1, 왼쪽 위 원점).
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct Rect {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}

impl Rect {
    pub const EMPTY: Rect = Rect {
        x0: 0.0,
        y0: 0.0,
        x1: 0.0,
        y1: 0.0,
    };

    pub fn new(xa: f32, ya: f32, xb: f32, yb: f32) -> Self {
        Rect {
            x0: xa.min(xb),
            y0: ya.min(yb),
            x1: xa.max(xb),
            y1: ya.max(yb),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.x1 <= self.x0 || self.y1 <= self.y0
    }

    pub fn height(&self) -> f32 {
        self.y1 - self.y0
    }

    pub fn union(&self, o: &Rect) -> Rect {
        if self.is_empty() {
            return *o;
        }
        if o.is_empty() {
            return *self;
        }
        Rect {
            x0: self.x0.min(o.x0),
            y0: self.y0.min(o.y0),
            x1: self.x1.max(o.x1),
            y1: self.y1.max(o.y1),
        }
    }

    /// 같은 줄로 볼 만큼 세로로 겹치는가(작은 쪽 높이의 절반 이상).
    fn same_line(&self, o: &Rect) -> bool {
        let overlap = self.y1.min(o.y1) - self.y0.max(o.y0);
        overlap > 0.5 * self.height().min(o.height())
    }
}

/// 한 페이지의 텍스트와 글자별 사각형.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct PageText {
    pub text: String,
    /// `text.chars()`와 1:1. 생성된 공백·줄바꿈처럼 위치가 없는 글자는 빈 사각형이다.
    pub boxes: Vec<Rect>,
}

impl PageText {
    /// PDFium 글자(UTF-16 코드 단위 + 사각형)에서 만든다. 서로게이트 쌍은 한 글자로 합친다.
    pub fn from_utf16_units(units: impl IntoIterator<Item = (u16, Rect)>) -> Self {
        let units: Vec<(u16, Rect)> = units.into_iter().collect();
        let mut text = String::with_capacity(units.len());
        let mut boxes = Vec::with_capacity(units.len());
        let mut i = 0;
        while i < units.len() {
            let (u, r) = units[i];
            if (0xD800..0xDC00).contains(&u)
                && let Some(&(lo, r2)) = units.get(i + 1)
                && (0xDC00..0xE000).contains(&lo)
            {
                let c = char::decode_utf16([u, lo])
                    .next()
                    .and_then(Result::ok)
                    .unwrap_or('\u{FFFD}');
                text.push(c);
                boxes.push(r.union(&r2));
                i += 2;
                continue;
            }
            text.push(char::from_u32(u as u32).unwrap_or('\u{FFFD}'));
            boxes.push(r);
            i += 1;
        }
        PageText { text, boxes }
    }

    pub fn len(&self) -> usize {
        self.boxes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.boxes.is_empty()
    }

    /// 글자 범위 `[start, end)`를 복사용 문자열로. `\r\n`·`\r`은 `\n`으로 바꾼다.
    pub fn copy_text(&self, start: usize, end: usize) -> String {
        let s: String = self
            .text
            .chars()
            .skip(start)
            .take(end.saturating_sub(start))
            .collect();
        s.replace("\r\n", "\n").replace('\r', "\n")
    }

    /// 글자 범위를 줄 단위 사각형으로 합친다(선택·검색 하이라이트용).
    pub fn range_rects(&self, start: usize, end: usize) -> Vec<Rect> {
        let mut out: Vec<Rect> = Vec::new();
        for r in self.boxes[start.min(self.len())..end.min(self.len())]
            .iter()
            .filter(|r| !r.is_empty())
        {
            match out.last_mut() {
                Some(last) if last.same_line(r) => *last = last.union(r),
                _ => out.push(*r),
            }
        }
        out
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchOptions {
    pub case_sensitive: bool,
    pub whole_word: bool,
}

/// 검색 결과: 글자 범위 `[start, end)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Match {
    pub start: usize,
    pub end: usize,
}

/// 비교용으로 정규화한 문자열과, 각 문자의 원래 위치.
/// 공백류(줄바꿈 포함)는 공백 하나로 접고, 대소문자 무시면 소문자로 바꾼다. 소프트 하이픈은 버린다.
fn normalize(chars: impl Iterator<Item = char>, case_sensitive: bool) -> (Vec<char>, Vec<usize>) {
    let mut out = Vec::new();
    let mut map = Vec::new();
    for (i, c) in chars.enumerate() {
        if c == '\u{00AD}' {
            continue;
        }
        if c.is_whitespace() {
            if out.last() != Some(&' ') {
                out.push(' ');
                map.push(i);
            }
            continue;
        }
        let c = if case_sensitive {
            c
        } else {
            c.to_lowercase().next().unwrap_or(c)
        };
        out.push(c);
        map.push(i);
    }
    (out, map)
}

fn is_word_char(c: Option<char>) -> bool {
    c.is_some_and(|c| c.is_alphanumeric() || c == '_')
}

/// 페이지에서 `query`를 모두 찾는다(겹치지 않게, 앞에서부터).
pub fn find_all(page: &PageText, query: &str, opts: SearchOptions) -> Vec<Match> {
    let (q, _) = normalize(query.trim().chars(), opts.case_sensitive);
    if q.is_empty() {
        return Vec::new();
    }
    let (hay, map) = normalize(page.text.chars(), opts.case_sensitive);
    let mut out = Vec::new();
    let mut i = 0;
    while i + q.len() <= hay.len() {
        if hay[i..i + q.len()] == q[..]
            && (!opts.whole_word
                || (!is_word_char(i.checked_sub(1).map(|j| hay[j]))
                    && !is_word_char(hay.get(i + q.len()).copied())))
        {
            out.push(Match {
                start: map[i],
                end: map[i + q.len() - 1] + 1,
            });
            i += q.len();
        } else {
            i += 1;
        }
    }
    out
}

/// 결과 목록에 보일 앞뒤 문맥. 공백은 하나로 접는다.
pub fn context(page: &PageText, m: Match, radius: usize) -> (String, String, String) {
    let chars: Vec<char> = page.text.chars().collect();
    let collapse = |s: &[char]| {
        let mut out = String::new();
        for &c in s {
            if c.is_whitespace() {
                if !out.ends_with(' ') {
                    out.push(' ');
                }
            } else {
                out.push(c);
            }
        }
        out
    };
    let before = collapse(&chars[m.start.saturating_sub(radius)..m.start]);
    let hit = collapse(&chars[m.start..m.end]);
    let after = collapse(&chars[m.end..(m.end + radius).min(chars.len())]);
    (
        before.trim_start().to_owned(),
        hit,
        after.trim_end().to_owned(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 한 줄에 글자를 0.01 폭으로 늘어놓은 페이지. `\n`은 위치 없는 글자.
    fn page(lines: &[&str]) -> PageText {
        let mut units = Vec::new();
        for (row, line) in lines.iter().enumerate() {
            if row > 0 {
                units.push(('\r' as u16, Rect::EMPTY));
                units.push(('\n' as u16, Rect::EMPTY));
            }
            let y = row as f32 * 0.05;
            for (col, u) in line.encode_utf16().enumerate() {
                let x = col as f32 * 0.01;
                units.push((u, Rect::new(x, y, x + 0.01, y + 0.02)));
            }
        }
        PageText::from_utf16_units(units)
    }

    fn opts(case_sensitive: bool, whole_word: bool) -> SearchOptions {
        SearchOptions {
            case_sensitive,
            whole_word,
        }
    }

    #[test]
    fn text_and_boxes_stay_aligned() {
        let p = page(&["가나 ab", "😀x"]);
        assert_eq!(p.text.chars().count(), p.boxes.len());
        assert!(p.text.contains('😀'));
    }

    #[test]
    fn finds_korean_and_english_ignoring_case() {
        let p = page(&["사과 Apple 바나나", "apple pie"]);
        let hits = find_all(&p, "apple", opts(false, false));
        assert_eq!(hits.len(), 2);
        assert_eq!(p.copy_text(hits[0].start, hits[0].end), "Apple");
        assert_eq!(find_all(&p, "apple", opts(true, false)).len(), 1);
        assert_eq!(find_all(&p, "바나나", opts(false, false)).len(), 1);
    }

    #[test]
    fn matches_across_line_breaks() {
        let p = page(&["the quick", "brown fox"]);
        let hits = find_all(&p, "quick  brown", opts(false, false));
        assert_eq!(hits.len(), 1);
        assert_eq!(p.copy_text(hits[0].start, hits[0].end), "quick\nbrown");
        assert_eq!(p.range_rects(hits[0].start, hits[0].end).len(), 2);
    }

    #[test]
    fn whole_word_option() {
        let p = page(&["cat catalog cat."]);
        assert_eq!(find_all(&p, "cat", opts(false, false)).len(), 3);
        assert_eq!(find_all(&p, "cat", opts(false, true)).len(), 2);
    }

    #[test]
    fn empty_query_finds_nothing() {
        let p = page(&["abc"]);
        assert!(find_all(&p, "  ", SearchOptions::default()).is_empty());
    }

    #[test]
    fn range_rects_merge_per_line() {
        let p = page(&["abcd", "efgh"]);
        let rects = p.range_rects(1, p.len());
        assert_eq!(rects.len(), 2);
        assert!((rects[0].x0 - 0.01).abs() < 1e-6 && (rects[0].x1 - 0.04).abs() < 1e-6);
    }

    #[test]
    fn context_trims_and_collapses() {
        let p = page(&["one two", "three four"]);
        let m = find_all(&p, "three", SearchOptions::default())[0];
        let (b, h, a) = context(&p, m, 6);
        assert_eq!(
            (b.as_str(), h.as_str(), a.as_str()),
            ("two ", "three", " four")
        );
    }
}
