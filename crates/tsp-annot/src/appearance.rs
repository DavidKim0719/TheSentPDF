//! 외관 스트림(`/AP /N`) 만들기. 입력은 PDF 공간의 주석이다.
//!
//! 외관 스트림이 없으면 Preview·Acrobat·Chrome이 주석을 다르게 그리거나 아예 안 그린다.
//! 모든 주석에 직접 만든 외관을 넣어 어느 뷰어에서나 같은 모양으로 보이게 한다.
//! `/BBox`는 주석 `/Rect`와 같고 `/Matrix`는 단위 행렬이므로, 내용은 페이지 좌표로 그린다.

use std::fmt::Write;

use crate::model::{AnnotKind, Annotation, NOTE_SIZE, Point, Quad, Rect, Rgb};
use crate::textout::{self, TextBlock, TextLine};

/// 외관에 필요한 그래픽 상태(`/ExtGState /GS0`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GraphicsState {
    pub opacity: f32,
    pub multiply: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Appearance {
    pub content: String,
    pub bbox: Rect,
    pub gs: Option<GraphicsState>,
    /// `content` 뒤에 쓸 글(내장 글꼴로, [`crate::textout`]).
    pub text: Option<TextBlock>,
}

/// 숫자를 짧게(소수 셋째 자리까지, 뒤의 0 제거).
fn n(v: f32) -> String {
    let s = format!("{:.3}", v);
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.into() }
}

fn rgb(c: Rgb) -> String {
    format!("{} {} {}", n(c.r), n(c.g), n(c.b))
}

fn darker(c: Rgb) -> Rgb {
    Rgb {
        r: c.r * 0.6,
        g: c.g * 0.6,
        b: c.b * 0.6,
    }
}

fn sub(a: Point, b: Point) -> Point {
    Point::new(a.x - b.x, a.y - b.y)
}

fn add(a: Point, b: Point) -> Point {
    Point::new(a.x + b.x, a.y + b.y)
}

fn scale(a: Point, k: f32) -> Point {
    Point::new(a.x * k, a.y * k)
}

fn len(a: Point) -> f32 {
    (a.x * a.x + a.y * a.y).sqrt()
}

/// 마크업 사각형의 위쪽 방향(단위 벡터)과 높이.
fn quad_up(q: &Quad) -> (Point, f32) {
    let [tl, _, bl, _] = q.0;
    let v = sub(tl, bl);
    let h = len(v).max(0.01);
    (scale(v, 1.0 / h), h)
}

pub fn build(a: &Annotation) -> Appearance {
    let mut c = String::new();
    let mut gs = (a.opacity < 1.0).then_some(GraphicsState {
        opacity: a.opacity,
        multiply: false,
    });
    let mut text = None;
    let mut bbox = a.pdf_rect();

    match &a.kind {
        AnnotKind::Highlight { quads } => {
            // 곱하기 혼합: 글자가 하이라이트 아래로 비친다.
            gs = Some(GraphicsState {
                opacity: a.opacity,
                multiply: true,
            });
            let _ = writeln!(c, "/GS0 gs {} rg", rgb(a.color));
            for q in quads {
                let [tl, tr, bl, br] = q.0;
                let _ = writeln!(
                    c,
                    "{} {} m {} {} l {} {} l {} {} l h f",
                    n(tl.x),
                    n(tl.y),
                    n(tr.x),
                    n(tr.y),
                    n(br.x),
                    n(br.y),
                    n(bl.x),
                    n(bl.y)
                );
            }
        }
        AnnotKind::Underline { quads } | AnnotKind::StrikeOut { quads } => {
            let strike = matches!(a.kind, AnnotKind::StrikeOut { .. });
            if gs.is_some() {
                c.push_str("/GS0 gs\n");
            }
            let _ = writeln!(c, "{} RG", rgb(a.color));
            for q in quads {
                let [_, _, bl, br] = q.0;
                let (up, h) = quad_up(q);
                let t = (h / 16.0).max(0.5);
                let off = if strike { h * 0.45 } else { t * 1.5 };
                let p0 = add(bl, scale(up, off));
                let p1 = add(br, scale(up, off));
                let _ = writeln!(
                    c,
                    "{} w {} {} m {} {} l S",
                    n(t),
                    n(p0.x),
                    n(p0.y),
                    n(p1.x),
                    n(p1.y)
                );
            }
        }
        AnnotKind::Ink { strokes, width } => {
            if gs.is_some() {
                c.push_str("/GS0 gs\n");
            }
            let _ = writeln!(c, "1 J 1 j {} w {} RG", n(*width), rgb(a.color));
            for s in strokes {
                let Some(first) = s.first() else { continue };
                let _ = write!(c, "{} {} m", n(first.x), n(first.y));
                if s.len() == 1 {
                    // 점 하나: 둥근 끝 덕분에 점으로 보인다.
                    let _ = write!(c, " {} {} l", n(first.x + 0.01), n(first.y));
                }
                for p in &s[1..] {
                    let _ = write!(c, " {} {} l", n(p.x), n(p.y));
                }
                c.push_str(" S\n");
            }
        }
        AnnotKind::Square { rect, width, fill } | AnnotKind::Circle { rect, width, fill } => {
            if gs.is_some() {
                c.push_str("/GS0 gs\n");
            }
            let r = rect.inflate(-width / 2.0);
            let _ = writeln!(c, "{} w {} RG", n(*width), rgb(a.color));
            if let Some(f) = fill {
                let _ = writeln!(c, "{} rg", rgb(*f));
            }
            if matches!(a.kind, AnnotKind::Square { .. }) {
                let _ = writeln!(
                    c,
                    "{} {} {} {} re",
                    n(r.x0),
                    n(r.y0),
                    n(r.width()),
                    n(r.height())
                );
            } else {
                ellipse(&mut c, &r);
            }
            c.push_str(if fill.is_some() { "B\n" } else { "S\n" });
        }
        AnnotKind::FreeText { rect, font_size } => {
            if gs.is_some() {
                c.push_str("/GS0 gs\n");
            }
            text = Some(free_text(&mut c, rect, *font_size, a.color, &a.contents));
        }
        AnnotKind::Note { at } => {
            bbox = Rect::new(at.x, at.y - NOTE_SIZE, at.x + NOTE_SIZE, at.y);
            note_icon(&mut c, &bbox, a.color);
        }
    }

    Appearance {
        content: c,
        bbox,
        gs,
        text,
    }
}

/// 사각형에 내접하는 타원(베지어 4개).
fn ellipse(c: &mut String, r: &Rect) {
    const K: f32 = 0.552_284_8;
    let (cx, cy) = ((r.x0 + r.x1) / 2.0, (r.y0 + r.y1) / 2.0);
    let (rx, ry) = (r.width() / 2.0, r.height() / 2.0);
    let (kx, ky) = (rx * K, ry * K);
    let _ = writeln!(c, "{} {} m", n(cx + rx), n(cy));
    let _ = writeln!(
        c,
        "{} {} {} {} {} {} c",
        n(cx + rx),
        n(cy + ky),
        n(cx + kx),
        n(cy + ry),
        n(cx),
        n(cy + ry)
    );
    let _ = writeln!(
        c,
        "{} {} {} {} {} {} c",
        n(cx - kx),
        n(cy + ry),
        n(cx - rx),
        n(cy + ky),
        n(cx - rx),
        n(cy)
    );
    let _ = writeln!(
        c,
        "{} {} {} {} {} {} c",
        n(cx - rx),
        n(cy - ky),
        n(cx - kx),
        n(cy - ry),
        n(cx),
        n(cy - ry)
    );
    let _ = writeln!(
        c,
        "{} {} {} {} {} {} c h",
        n(cx + kx),
        n(cy - ry),
        n(cx + rx),
        n(cy - ky),
        n(cx + rx),
        n(cy)
    );
}

/// 출력 가능한 ASCII(U+0020–U+007E)의 폭(1/1000 em, Helvetica와 비슷한 값).
/// 한국어 CID 글꼴의 `/W`(Adobe-Korea1 CID 1–95가 이 글자들)와 줄 나누기 추정에 같이 쓴다.
pub const LATIN_WIDTHS: [u16; 95] = [
    278, 278, 355, 556, 556, 889, 667, 191, 333, 333, 389, 584, 278, 333, 278, 278, 556, 556, 556,
    556, 556, 556, 556, 556, 556, 556, 278, 278, 584, 584, 584, 556, 1015, 667, 667, 722, 722, 667,
    611, 778, 722, 278, 500, 667, 556, 833, 722, 778, 667, 778, 722, 667, 611, 722, 667, 944, 667,
    667, 611, 278, 278, 278, 469, 556, 333, 556, 556, 500, 556, 556, 278, 556, 556, 222, 222, 500,
    222, 833, 556, 556, 556, 556, 333, 500, 278, 556, 500, 722, 500, 500, 500, 334, 260, 334, 584,
];

/// 글자 폭 추정(em). 비내장 한국어 글꼴이므로 정확한 폭은 뷰어마다 조금 다르다.
pub fn char_width_em(ch: char) -> f32 {
    match ch as u32 {
        c @ 0x20..=0x7E => LATIN_WIDTHS[(c - 0x20) as usize] as f32 / 1000.0,
        c if c < 0x80 => 0.5,
        _ => 1.0,
    }
}

/// 상자 폭에 맞춰 줄을 나눈다. 단어 단위로 끊되, 한 단어가 너무 길면 글자 단위로 끊는다.
pub fn wrap_lines(text: &str, max_width: f32, font_size: f32) -> Vec<String> {
    let mut out = Vec::new();
    for para in text.split('\n') {
        let mut line = String::new();
        let mut w = 0.0;
        for ch in para.chars() {
            let cw = char_width_em(ch) * font_size;
            if w + cw > max_width && !line.is_empty() {
                // 영문 단어 중간이면 마지막 공백에서 끊는다.
                if ch != ' '
                    && let Some(sp) = line.rfind(' ')
                    && sp > 0
                {
                    let rest = line[sp + 1..].to_owned();
                    line.truncate(sp);
                    out.push(std::mem::take(&mut line));
                    w = rest.chars().map(|c| char_width_em(c) * font_size).sum();
                    line = rest;
                } else {
                    out.push(std::mem::take(&mut line));
                    w = 0.0;
                }
                if ch == ' ' {
                    continue;
                }
            }
            line.push(ch);
            w += cw;
        }
        out.push(line);
    }
    out
}

/// UCS-2 빅엔디언 16진 문자열(`UniKS-UCS2-H` 인코딩용). BMP 밖 글자는 `?`로.
pub fn ucs2_hex(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 4 + 2);
    out.push('<');
    for ch in s.chars() {
        let code = if (ch as u32) <= 0xFFFF {
            ch as u32
        } else {
            '?' as u32
        };
        let _ = write!(out, "{code:04X}");
    }
    out.push('>');
    out
}

/// 자유 텍스트: 상자로 자르고, 실제 글꼴 폭으로 줄을 나눈 글 상자를 돌려준다.
fn free_text(c: &mut String, rect: &Rect, font_size: f32, color: Rgb, text: &str) -> TextBlock {
    const PAD: f32 = 2.0;
    let leading = font_size * 1.2;
    // 상자 밖으로 글이 나가지 않게 자른다.
    let _ = writeln!(
        c,
        "{} {} {} {} re W n",
        n(rect.x0),
        n(rect.y0),
        n(rect.width()),
        n(rect.height())
    );
    let top = rect.y1 - PAD - font_size * 0.88;
    TextBlock {
        size: font_size,
        color,
        lines: textout::wrap(text, font_size, rect.width() - PAD * 2.0)
            .into_iter()
            .enumerate()
            .map(|(i, line)| TextLine {
                x: rect.x0 + PAD,
                y: top - leading * i as f32,
                text: line,
            })
            .collect(),
    }
}

/// 메모 아이콘: 둥근 사각형 말풍선과 글줄 세 개.
fn note_icon(c: &mut String, r: &Rect, color: Rgb) {
    let (x, y, w, h) = (r.x0 + 1.0, r.y0 + 3.0, r.width() - 2.0, r.height() - 4.0);
    let _ = writeln!(c, "{} rg {} RG 1 w", rgb(color), rgb(darker(color)));
    let _ = writeln!(c, "{} {} {} {} re B", n(x), n(y), n(w), n(h));
    // 말풍선 꼬리
    let _ = writeln!(
        c,
        "{} {} m {} {} l {} {} l h B",
        n(x + 4.0),
        n(y),
        n(x + 4.0),
        n(r.y0),
        n(x + 8.0),
        n(y)
    );
    let _ = writeln!(c, "{} RG 1 w", rgb(darker(color)));
    for i in 0..3 {
        let ly = y + h - 4.0 - i as f32 * 4.0;
        let _ = writeln!(
            c,
            "{} {} m {} {} l S",
            n(x + 3.0),
            n(ly),
            n(x + w - 3.0),
            n(ly)
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn annot(kind: AnnotKind) -> Annotation {
        Annotation {
            id: "t".into(),
            page: 0,
            kind,
            color: Rgb::YELLOW,
            opacity: 1.0,
            contents: String::new(),
            author: None,
        }
    }

    #[test]
    fn highlight_fills_each_quad_with_multiply() {
        let q = Quad::from_pdf_rect(&Rect::new(10.0, 100.0, 60.0, 112.0));
        let ap = build(&annot(AnnotKind::Highlight { quads: vec![q, q] }));
        assert_eq!(ap.content.matches(" f\n").count(), 2);
        assert!(
            ap.content
                .contains("10 112 m 60 112 l 60 100 l 10 100 l h f")
        );
        assert!(ap.gs.unwrap().multiply);
        assert_eq!(ap.bbox, Rect::new(10.0, 100.0, 60.0, 112.0));
    }

    #[test]
    fn underline_sits_near_bottom_and_strike_in_middle() {
        let q = Quad::from_pdf_rect(&Rect::new(0.0, 100.0, 50.0, 116.0));
        let u = build(&annot(AnnotKind::Underline { quads: vec![q] }));
        let s = build(&annot(AnnotKind::StrikeOut { quads: vec![q] }));
        // 굵기 1, 바닥에서 1.5 위 / 높이의 45% 위
        assert!(
            u.content.contains("1 w 0 101.5 m 50 101.5 l S"),
            "{}",
            u.content
        );
        assert!(
            s.content.contains("0 107.2 m 50 107.2 l S"),
            "{}",
            s.content
        );
    }

    #[test]
    fn opacity_adds_graphics_state() {
        let mut a = annot(AnnotKind::Square {
            rect: Rect::new(0.0, 0.0, 10.0, 10.0),
            width: 2.0,
            fill: Some(Rgb::RED),
        });
        a.opacity = 0.5;
        let ap = build(&a);
        assert_eq!(
            ap.gs,
            Some(GraphicsState {
                opacity: 0.5,
                multiply: false
            })
        );
        assert!(ap.content.starts_with("/GS0 gs\n"));
        assert!(ap.content.contains("1 1 8 8 re\nB"));
    }

    #[test]
    fn wraps_korean_and_english() {
        // 12pt, 폭 60pt: 한글 5자 또는 영문 약 9자
        let lines = wrap_lines("가나다라마바사 hello world", 60.0, 12.0);
        assert_eq!(lines[0], "가나다라마");
        assert!(lines.iter().any(|l| l == "world"), "{lines:?}");
        assert_eq!(wrap_lines("a\nb", 100.0, 12.0), vec!["a", "b"]);
    }

    #[test]
    fn ucs2_encodes_hangul() {
        assert_eq!(ucs2_hex("가A"), "<AC000041>");
        assert_eq!(ucs2_hex("😀"), "<003F>");
    }

    #[test]
    fn free_text_uses_font_and_clips() {
        let mut a = annot(AnnotKind::FreeText {
            rect: Rect::new(0.0, 0.0, 100.0, 40.0),
            font_size: 10.0,
        });
        a.contents = "안녕".into();
        let ap = build(&a);
        assert!(ap.content.contains("re W n"));
        let t = ap.text.unwrap();
        assert_eq!(t.lines.len(), 1);
        assert_eq!(t.lines[0].text, "안녕");
        assert!((t.lines[0].x - 2.0).abs() < 1e-3);

        // 폭을 넘으면 실제 글꼴 폭으로 줄을 나눈다
        a.contents = "가나다라마바사아자차카타파하 가나다라마바사아자차카타파하".into();
        let t = build(&a).text.unwrap();
        assert!(t.lines.len() >= 2);
        assert!(t.lines[1].y < t.lines[0].y);
        for l in &t.lines {
            assert!(textout::measure(&l.text, 10.0) <= 96.5, "{:?}", l.text);
        }
    }
}
