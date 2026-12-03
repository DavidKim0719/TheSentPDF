//! 주석 모델. 좌표 공간은 정하지 않는다: PDF 사용자 공간(pt, 왼쪽 아래 원점)일 수도,
//! 화면 비율 공간(0–1, 왼쪽 위 원점)일 수도 있다. [`Annotation::map_points`]로 공간을 바꾼다.
//! 선 굵기·글자 크기는 항상 pt 단위로, 좌표 변환의 영향을 받지 않는다.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

impl Point {
    pub fn new(x: f32, y: f32) -> Self {
        Point { x, y }
    }
}

/// 축에 평행한 사각형. 항상 `x0 <= x1`, `y0 <= y1`로 정규화해 둔다.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Rect {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}

impl Rect {
    pub fn new(xa: f32, ya: f32, xb: f32, yb: f32) -> Self {
        Rect {
            x0: xa.min(xb),
            y0: ya.min(yb),
            x1: xa.max(xb),
            y1: ya.max(yb),
        }
    }

    pub fn width(&self) -> f32 {
        self.x1 - self.x0
    }

    pub fn height(&self) -> f32 {
        self.y1 - self.y0
    }

    pub fn inflate(&self, d: f32) -> Rect {
        Rect::new(self.x0 - d, self.y0 - d, self.x1 + d, self.y1 + d)
    }

    pub fn union(&self, o: &Rect) -> Rect {
        Rect::new(
            self.x0.min(o.x0),
            self.y0.min(o.y0),
            self.x1.max(o.x1),
            self.y1.max(o.y1),
        )
    }

    pub fn from_points(points: impl IntoIterator<Item = Point>) -> Option<Rect> {
        points.into_iter().fold(None, |acc, p| {
            let r = Rect::new(p.x, p.y, p.x, p.y);
            Some(acc.map_or(r, |a: Rect| a.union(&r)))
        })
    }

    fn map(&self, f: &impl Fn(Point) -> Point) -> Rect {
        let a = f(Point::new(self.x0, self.y0));
        let b = f(Point::new(self.x1, self.y1));
        Rect::new(a.x, a.y, b.x, b.y)
    }
}

/// 텍스트 마크업의 사각형 하나. 점 순서는 PDF `/QuadPoints` 관례(실무 기준)를 따른다:
/// 글자 기준 왼쪽 위, 오른쪽 위, 왼쪽 아래, 오른쪽 아래.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Quad(pub [Point; 4]);

impl Quad {
    /// PDF 공간의 사각형(왼쪽 아래 원점)에서 만든다.
    pub fn from_pdf_rect(r: &Rect) -> Quad {
        Quad([
            Point::new(r.x0, r.y1),
            Point::new(r.x1, r.y1),
            Point::new(r.x0, r.y0),
            Point::new(r.x1, r.y0),
        ])
    }

    /// 화면 공간의 사각형(왼쪽 위 원점)에서 만든다.
    pub fn from_view_rect(r: &Rect) -> Quad {
        Quad([
            Point::new(r.x0, r.y0),
            Point::new(r.x1, r.y0),
            Point::new(r.x0, r.y1),
            Point::new(r.x1, r.y1),
        ])
    }

    pub fn bounds(&self) -> Rect {
        Rect::from_points(self.0).expect("4 points")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Rgb {
    pub r: f32,
    pub g: f32,
    pub b: f32,
}

impl Rgb {
    pub const YELLOW: Rgb = Rgb {
        r: 1.0,
        g: 0.85,
        b: 0.0,
    };
    pub const RED: Rgb = Rgb {
        r: 0.9,
        g: 0.1,
        b: 0.1,
    };
    pub const BLACK: Rgb = Rgb {
        r: 0.0,
        g: 0.0,
        b: 0.0,
    };
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum AnnotKind {
    Highlight {
        quads: Vec<Quad>,
    },
    Underline {
        quads: Vec<Quad>,
    },
    StrikeOut {
        quads: Vec<Quad>,
    },
    /// 펜. 획마다 점 목록.
    #[serde(rename_all = "camelCase")]
    Ink {
        strokes: Vec<Vec<Point>>,
        width: f32,
    },
    #[serde(rename_all = "camelCase")]
    Square {
        rect: Rect,
        width: f32,
        fill: Option<Rgb>,
    },
    #[serde(rename_all = "camelCase")]
    Circle {
        rect: Rect,
        width: f32,
        fill: Option<Rgb>,
    },
    /// 텍스트 상자. 글은 `Annotation::contents`.
    #[serde(rename_all = "camelCase")]
    FreeText {
        rect: Rect,
        font_size: f32,
    },
    /// 메모(스티키 노트). 아이콘의 왼쪽 위 기준점. 글은 `Annotation::contents`.
    Note {
        at: Point,
    },
}

impl AnnotKind {
    pub fn subtype(&self) -> &'static str {
        match self {
            AnnotKind::Highlight { .. } => "Highlight",
            AnnotKind::Underline { .. } => "Underline",
            AnnotKind::StrikeOut { .. } => "StrikeOut",
            AnnotKind::Ink { .. } => "Ink",
            AnnotKind::Square { .. } => "Square",
            AnnotKind::Circle { .. } => "Circle",
            AnnotKind::FreeText { .. } => "FreeText",
            AnnotKind::Note { .. } => "Text",
        }
    }
}

/// 주석 하나.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Annotation {
    /// 문서 안에서 고유한 ID. 새 주석은 `/NM`에 기록한다.
    pub id: String,
    pub page: u32,
    #[serde(flatten)]
    pub kind: AnnotKind,
    pub color: Rgb,
    /// 0–1. 하이라이트는 보통 1(곱하기 혼합으로 글자가 비친다).
    pub opacity: f32,
    pub contents: String,
    pub author: Option<String>,
}

/// 메모 아이콘 크기(pt).
pub const NOTE_SIZE: f32 = 20.0;

impl Annotation {
    /// 모든 좌표에 `f`를 적용한다(공간 변환). 굵기·글자 크기는 그대로 둔다.
    pub fn map_points(&self, f: impl Fn(Point) -> Point) -> Annotation {
        let quads = |qs: &[Quad]| -> Vec<Quad> { qs.iter().map(|q| Quad(q.0.map(&f))).collect() };
        let kind = match &self.kind {
            AnnotKind::Highlight { quads: q } => AnnotKind::Highlight { quads: quads(q) },
            AnnotKind::Underline { quads: q } => AnnotKind::Underline { quads: quads(q) },
            AnnotKind::StrikeOut { quads: q } => AnnotKind::StrikeOut { quads: quads(q) },
            AnnotKind::Ink { strokes, width } => AnnotKind::Ink {
                strokes: strokes
                    .iter()
                    .map(|s| s.iter().map(|p| f(*p)).collect())
                    .collect(),
                width: *width,
            },
            AnnotKind::Square { rect, width, fill } => AnnotKind::Square {
                rect: rect.map(&f),
                width: *width,
                fill: *fill,
            },
            AnnotKind::Circle { rect, width, fill } => AnnotKind::Circle {
                rect: rect.map(&f),
                width: *width,
                fill: *fill,
            },
            AnnotKind::FreeText { rect, font_size } => AnnotKind::FreeText {
                rect: rect.map(&f),
                font_size: *font_size,
            },
            AnnotKind::Note { at } => AnnotKind::Note { at: f(*at) },
        };
        Annotation {
            kind,
            ..self.clone()
        }
    }

    /// PDF 공간에서의 `/Rect`. 선 굵기만큼 여유를 둔다.
    pub fn pdf_rect(&self) -> Rect {
        match &self.kind {
            AnnotKind::Highlight { quads }
            | AnnotKind::Underline { quads }
            | AnnotKind::StrikeOut { quads } => quads
                .iter()
                .map(Quad::bounds)
                .reduce(|a, b| a.union(&b))
                .unwrap_or(Rect::new(0.0, 0.0, 0.0, 0.0)),
            AnnotKind::Ink { strokes, width } => {
                Rect::from_points(strokes.iter().flatten().copied())
                    .unwrap_or(Rect::new(0.0, 0.0, 0.0, 0.0))
                    .inflate(width / 2.0 + 1.0)
            }
            AnnotKind::Square { rect, .. } | AnnotKind::Circle { rect, .. } => *rect,
            AnnotKind::FreeText { rect, .. } => *rect,
            // PDF 공간: 기준점은 왼쪽 위이므로 아래로 NOTE_SIZE.
            AnnotKind::Note { at } => Rect::new(at.x, at.y - NOTE_SIZE, at.x + NOTE_SIZE, at.y),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serializes_flat_with_type_tag() {
        let a = Annotation {
            id: "a1".into(),
            page: 0,
            kind: AnnotKind::Square {
                rect: Rect::new(0.0, 0.0, 1.0, 1.0),
                width: 2.0,
                fill: None,
            },
            color: Rgb::RED,
            opacity: 1.0,
            contents: String::new(),
            author: None,
        };
        let v = serde_json::to_value(&a).unwrap();
        assert_eq!(v["type"], "square");
        assert_eq!(v["width"], 2.0);
        let back: Annotation = serde_json::from_value(v).unwrap();
        assert_eq!(back, a);
    }

    #[test]
    fn map_points_keeps_rects_normalized() {
        let a = Annotation {
            id: "a".into(),
            page: 0,
            kind: AnnotKind::FreeText {
                rect: Rect::new(10.0, 20.0, 30.0, 40.0),
                font_size: 12.0,
            },
            color: Rgb::BLACK,
            opacity: 1.0,
            contents: "x".into(),
            author: None,
        };
        // y 뒤집기(화면 ↔ PDF)
        let m = a.map_points(|p| Point::new(p.x, 100.0 - p.y));
        match m.kind {
            AnnotKind::FreeText { rect, font_size } => {
                assert_eq!(rect, Rect::new(10.0, 60.0, 30.0, 80.0));
                assert_eq!(font_size, 12.0);
            }
            _ => unreachable!(),
        }
    }
}
