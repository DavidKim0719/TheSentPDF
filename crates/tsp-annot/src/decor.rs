//! 워터마크·머리글/바닥글: 여러 페이지에 한꺼번에 덧그리고, 지울 수 있게 표시해 둔다.
//!
//! - 페이지마다 그림을 담은 Form XObject를 만들고, 페이지 콘텐츠 앞(뒤에 깔기) 또는 뒤(위에 얹기)에
//!   `/Artifact <</Type /Pagination /Subtype /Watermark|/Header|/Footer>> BDC … EMC`로 감싼
//!   작은 스트림을 붙인다. 원래 콘텐츠는 `q … Q`로 감싸 그래픽 상태가 새지 않게 한다.
//! - 같은 표시(다른 프로그램이 넣은 것 포함)를 찾아 지울 수 있다(`strip_*`). 새로 넣으면 같은 종류의
//!   기존 것은 지우고 바꾼다.
//! - 그림은 **보이는 방향**(페이지 `/Rotate` 반영) 기준으로 그린다. 글자는 시스템 글꼴 서브셋을 내장한다.

use std::collections::HashMap;
use std::fmt::Write;

use lopdf::content::{Content, Operation};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream};
use serde::{Deserialize, Serialize};
use tsp_edit::fonts::{self, FontBook, Run};
use tsp_edit::rewrite;
use tsp_edit::{FontStyle, ImageData};

use crate::model::Rgb;

/// 그림을 담은 Form XObject에 남기는 설정(JSON). 다시 열 때 대화상자에 채운다.
const WATERMARK_KEY: &[u8] = b"TSPWatermark";
const HEADER_FOOTER_KEY: &[u8] = b"TSPHeaderFooter";

fn tag(dst: &mut Document, id: ObjectId, key: &[u8], json: Option<String>) {
    if let (Some(json), Ok(Object::Stream(s))) = (json, dst.get_object_mut(id)) {
        s.dict.set(
            key,
            Object::String(json.into_bytes(), lopdf::StringFormat::Literal),
        );
    }
}

/// 페이지에 남은 설정(이 앱으로 넣은 것).
pub fn settings(doc: &Document, page_id: ObjectId) -> (Option<Watermark>, Option<HeaderFooter>) {
    let (mut w, mut h) = (None, None);
    let Ok(flat) = crate::pages::flattened_page(doc, page_id) else {
        return (w, h);
    };
    let res = match flat.get(b"Resources") {
        Ok(Object::Reference(r)) => doc.get_dictionary(*r).ok().cloned(),
        Ok(Object::Dictionary(d)) => Some(d.clone()),
        _ => None,
    };
    let xobjects = match res.as_ref().and_then(|r| r.get(b"XObject").ok()) {
        Some(Object::Reference(r)) => doc.get_dictionary(*r).ok().cloned(),
        Some(Object::Dictionary(d)) => Some(d.clone()),
        _ => None,
    };
    for (name, obj) in xobjects.iter().flat_map(|d| d.iter()) {
        let Ok(id) = obj.as_reference() else { continue };
        let Ok(Object::Stream(s)) = doc.get_object(id) else {
            continue;
        };
        let read = |key: &[u8]| {
            s.dict
                .get(key)
                .ok()
                .and_then(|o| o.as_str().ok())
                .and_then(|b| std::str::from_utf8(b).ok())
                .map(str::to_owned)
        };
        if name.starts_with(b"TspWm") && w.is_none() {
            w = read(WATERMARK_KEY).and_then(|j| serde_json::from_str(&j).ok());
        } else if (name.starts_with(b"TspHeader") || name.starts_with(b"TspFooter")) && h.is_none()
        {
            h = read(HEADER_FOOTER_KEY).and_then(|j| serde_json::from_str(&j).ok());
        }
    }
    (w, h)
}

/// 적용할 페이지(지금 배치 기준, 1부터).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum PageFilter {
    #[default]
    All,
    Odd,
    Even,
    Range {
        from: u32,
        to: u32,
    },
}

impl PageFilter {
    /// `index`는 0부터.
    pub fn includes(&self, index: u32) -> bool {
        let n = index + 1;
        match self {
            PageFilter::All => true,
            PageFilter::Odd => !n.is_multiple_of(2),
            PageFilter::Even => n.is_multiple_of(2),
            PageFilter::Range { from, to } => (*from..=*to).contains(&n),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Watermark {
    /// 글자 워터마크. 이미지면 비어 있다.
    pub text: String,
    /// 이미지 워터마크 파일 경로(화면에 돌려주기용). 데이터는 `image`.
    pub image_path: Option<String>,
    #[serde(skip)]
    pub image: Option<ImageData>,
    /// 글자 크기(pt).
    pub size: f32,
    pub color: Rgb,
    pub bold: bool,
    /// 0–1.
    pub opacity: f32,
    /// 시계 반대 방향(도).
    pub rotation: f32,
    /// 이미지 폭(페이지 폭 비율).
    pub scale: f32,
    /// 페이지 전체에 바둑판처럼 반복.
    pub tiled: bool,
    /// 내용 뒤에 깔기(아니면 위에 얹기).
    pub behind: bool,
    pub pages: PageFilter,
}

/// 머리글/바닥글. 칸 순서: 위 왼쪽·가운데·오른쪽, 아래 왼쪽·가운데·오른쪽.
/// 글에 `{page}`(쪽 번호), `{total}`(전체 쪽 수), `{date}`를 쓸 수 있다.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HeaderFooter {
    pub slots: [String; 6],
    pub size: f32,
    pub color: Rgb,
    /// 페이지 가장자리에서 떨어진 거리(pt).
    pub margin: f32,
    /// 첫 쪽 번호.
    pub start: u32,
    /// `{date}`에 넣을 글(적용할 때 정해 둔다).
    pub date: String,
    pub pages: PageFilter,
}

/// 문서 전체에 덧그리는 것.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Decor {
    pub watermark: Option<Watermark>,
    pub header_footer: Option<HeaderFooter>,
    /// 파일에 있던 워터마크를 지운다.
    pub strip_watermark: bool,
    /// 파일에 있던 머리글/바닥글을 지운다.
    pub strip_header_footer: bool,
}

impl Decor {
    pub fn is_empty(&self) -> bool {
        self.watermark.is_none()
            && self.header_footer.is_none()
            && !self.strip_watermark
            && !self.strip_header_footer
    }

    /// 이 페이지(0부터)에 무엇을 해야 하는지.
    pub fn touches(&self, index: u32) -> bool {
        self.strip_watermark
            || self.strip_header_footer
            || self
                .watermark
                .as_ref()
                .is_some_and(|w| w.pages.includes(index))
            || self
                .header_footer
                .as_ref()
                .is_some_and(|h| h.pages.includes(index))
    }
}

/// 바둑판 워터마크 한 페이지의 최대 칸 수.
const MAX_TILES: usize = 2000;
/// 페이지 한 변의 최대 길이(pt, ISO 32000 부록 C의 구현 한도).
const MAX_PAGE: f32 = 14_400.0;

/// 머리글/바닥글 칸의 글에 쪽 번호 등을 넣는다.
pub fn expand(template: &str, page: u32, total: u32, date: &str) -> String {
    template
        .replace("{page}", &page.to_string())
        .replace("{total}", &total.to_string())
        .replace("{date}", date)
}

// ───────────────────────── 기존 표시 찾기·지우기 ─────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Watermark,
    HeaderFooter,
}

fn artifact_kind(op: &Operation, props: Option<&Dictionary>, doc: &Document) -> Option<Kind> {
    if op.operator != "BDC" || op.operands.len() < 2 {
        return None;
    }
    if op.operands[0].as_name().ok()? != b"Artifact" {
        return None;
    }
    let d = match &op.operands[1] {
        Object::Dictionary(d) => d,
        Object::Name(n) => {
            let o = props?.get(n).ok()?;
            match o {
                Object::Reference(r) => doc.get_dictionary(*r).ok()?,
                Object::Dictionary(d) => d,
                _ => return None,
            }
        }
        _ => return None,
    };
    match d.get(b"Subtype").and_then(Object::as_name).ok()? {
        b"Watermark" => Some(Kind::Watermark),
        b"Header" | b"Footer" => Some(Kind::HeaderFooter),
        _ => None,
    }
}

/// 표시된 블록(`BDC`…짝 `EMC`)을 뺀다. 뺀 것이 있으면 true.
fn strip_ops(
    ops: &mut Vec<Operation>,
    watermark: bool,
    header_footer: bool,
    props: Option<&Dictionary>,
    doc: &Document,
) -> bool {
    let mut out = Vec::with_capacity(ops.len());
    let mut skip_depth: Option<usize> = None;
    let mut depth = 0usize;
    let mut changed = false;
    for op in ops.drain(..) {
        match op.operator.as_str() {
            "BDC" | "BMC" => {
                depth += 1;
                if skip_depth.is_none() {
                    let kind = artifact_kind(&op, props, doc);
                    let hit = matches!(kind, Some(Kind::Watermark) if watermark)
                        || matches!(kind, Some(Kind::HeaderFooter) if header_footer);
                    if hit {
                        skip_depth = Some(depth);
                        changed = true;
                        continue;
                    }
                }
            }
            "EMC" => {
                let closing = depth;
                depth = depth.saturating_sub(1);
                if skip_depth == Some(closing) {
                    skip_depth = None;
                    continue;
                }
            }
            _ => {}
        }
        if skip_depth.is_none() {
            out.push(op);
        }
    }
    *ops = out;
    changed
}

/// 페이지에 이미 있는 워터마크·머리글/바닥글(Artifact 표시).
pub fn existing(doc: &Document, page_id: ObjectId) -> (bool, bool) {
    let Ok(ops) = tsp_edit::content::decode_page(doc, page_id) else {
        return (false, false);
    };
    let props = page_properties(doc, page_id);
    let (mut w, mut h) = (false, false);
    for op in &ops {
        match artifact_kind(op, props.as_ref(), doc) {
            Some(Kind::Watermark) => w = true,
            Some(Kind::HeaderFooter) => h = true,
            None => {}
        }
    }
    (w, h)
}

fn page_properties(doc: &Document, page_id: ObjectId) -> Option<Dictionary> {
    let flat = crate::pages::flattened_page(doc, page_id).ok()?;
    let res = match flat.get(b"Resources").ok()? {
        Object::Reference(r) => doc.get_dictionary(*r).ok()?.clone(),
        Object::Dictionary(d) => d.clone(),
        _ => return None,
    };
    match res.get(b"Properties").ok()? {
        Object::Reference(r) => doc.get_dictionary(*r).ok().cloned(),
        Object::Dictionary(d) => Some(d.clone()),
        _ => None,
    }
}

// ───────────────────────── 그리기 ─────────────────────────

fn n(v: f32) -> String {
    let s = format!("{v:.3}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.into() }
}

fn style(bold: bool) -> FontStyle {
    FontStyle {
        bold,
        ..Default::default()
    }
}

/// 글자를 쓸 묶음을 모아 둔다(글꼴 서브셋은 문서 하나에 한 번 넣는다).
pub(crate) struct Prepared {
    watermark: Option<Vec<Run>>,
    /// 페이지(0부터) → (칸, 묶음)
    header_footer: HashMap<u32, Vec<(usize, Vec<Run>)>>,
}

pub(crate) fn prepare(decor: &Decor, total: u32, book: &mut FontBook) -> Prepared {
    let watermark = decor
        .watermark
        .as_ref()
        .filter(|w| w.image.is_none() && !w.text.trim().is_empty())
        .map(|w| {
            let runs = fonts::shape(&w.text, &style(w.bold));
            book.use_runs(&runs);
            runs
        });
    let mut header_footer = HashMap::new();
    if let Some(h) = &decor.header_footer {
        for i in (0..total).filter(|&i| h.pages.includes(i)) {
            let mut slots = Vec::new();
            for (k, t) in h.slots.iter().enumerate() {
                let s = expand(t, h.start + i, total + h.start - 1, &h.date);
                if s.trim().is_empty() {
                    continue;
                }
                let runs = fonts::shape(&s, &style(false));
                book.use_runs(&runs);
                slots.push((k, runs));
            }
            header_footer.insert(i, slots);
        }
    }
    Prepared {
        watermark,
        header_footer,
    }
}

/// 보이는 방향 좌표(왼쪽 아래 원점, 폭 W·높이 H) → PDF 사용자 공간 변환과 보이는 크기.
fn display_frame(box_: [f32; 4], rotate: i32) -> ([f32; 6], f32, f32) {
    let [x0, y0, x1, y1] = box_;
    // 손상 파일의 터무니없는 크기는 PDF 한도(14,400 단위) 안으로 자른다.
    let (w, h) = (
        (x1 - x0).clamp(1.0, MAX_PAGE),
        (y1 - y0).clamp(1.0, MAX_PAGE),
    );
    match rotate.rem_euclid(360) {
        90 => ([0.0, 1.0, -1.0, 0.0, x0 + w, y0], h, w),
        180 => ([-1.0, 0.0, 0.0, -1.0, x0 + w, y0 + h], w, h),
        270 => ([0.0, -1.0, 1.0, 0.0, x0, y0 + h], h, w),
        _ => ([1.0, 0.0, 0.0, 1.0, x0, y0], w, h),
    }
}

/// 글자 묶음들을 `(x, y)`에서 쓰는 연산(BT…ET). 글꼴 이름은 `names`에 모은다.
fn text_ops(
    c: &mut String,
    runs: &[Run],
    size: f32,
    x: f32,
    y: f32,
    book: &FontBook,
    names: &mut Vec<(String, ObjectId)>,
) {
    let _ = writeln!(c, "BT {} {} Td", n(x), n(y));
    for r in runs {
        let Some(id) = book.font_id(r.face) else {
            continue;
        };
        let name = match names.iter().find(|(_, i)| *i == id) {
            Some((nm, _)) => nm.clone(),
            None => {
                let nm = format!("TspF{}", names.len());
                names.push((nm.clone(), id));
                nm
            }
        };
        let tj = book.encode(r);
        let mut buf = Vec::new();
        let _ = Content {
            operations: vec![Operation::new("TJ", vec![tj])],
        }
        .encode()
        .map(|b| buf = b);
        let _ = write!(c, "/{name} {} Tf ", n(size));
        c.push_str(&String::from_utf8_lossy(&buf));
        c.push('\n');
    }
    c.push_str("ET\n");
}

fn width(runs: &[Run], size: f32) -> f32 {
    runs.iter().map(|r| r.width(size)).sum()
}

/// 한 페이지에 붙일 것: (뒤에 깔 스트림, 위에 얹을 스트림).
#[allow(clippy::too_many_arguments)]
pub(crate) fn page_streams(
    dst: &mut Document,
    decor: &Decor,
    prepared: &Prepared,
    book: &FontBook,
    index: u32,
    media_box: [f32; 4],
    rotate: i32,
    image_cache: &mut Option<ObjectId>,
) -> (Option<String>, Option<String>, Vec<(String, ObjectId)>) {
    let (m, w, h) = display_frame(media_box, rotate);
    let cm = format!(
        "{} {} {} {} {} {} cm\n",
        n(m[0]),
        n(m[1]),
        n(m[2]),
        n(m[3]),
        n(m[4]),
        n(m[5])
    );
    let mut xobjects: Vec<(String, ObjectId)> = Vec::new();
    let (mut under, mut over) = (String::new(), String::new());

    if let Some(wm) = decor.watermark.as_ref().filter(|w| w.pages.includes(index)) {
        let mut c = String::new();
        let mut fonts_used = Vec::new();
        let mut xo_res: Vec<(String, ObjectId)> = Vec::new();
        c.push_str(&cm);
        let _ = writeln!(
            c,
            "/TspGS gs {} {} {} rg",
            n(wm.color.r),
            n(wm.color.g),
            n(wm.color.b)
        );
        let (rad_c, rad_s) = (
            wm.rotation.to_radians().cos(),
            wm.rotation.to_radians().sin(),
        );
        // 놓을 중심점들
        let (item_w, item_h) = match (&wm.image, &prepared.watermark) {
            (Some(img), _) => {
                let iw = w * wm.scale.clamp(0.02, 2.0);
                (
                    iw,
                    iw * img.pixel_height as f32 / img.pixel_width.max(1) as f32,
                )
            }
            (None, Some(runs)) => (width(runs, wm.size), wm.size),
            _ => (0.0, 0.0),
        };
        let mut centers = Vec::new();
        if wm.tiled && item_w > 0.0 {
            // 칸 수로 반복 횟수를 정한다(부동소수 누적 없이). 너무 많으면 간격을 넓힌다.
            let (w64, h64, iw) = (w as f64, h as f64, item_w as f64);
            let (mut sx, mut sy) = (iw * 1.6 + 40.0, (item_h as f64 * 4.0).max(iw * 0.6) + 40.0);
            let diag = (w64 * w64 + h64 * h64).sqrt();
            let cells = |sx: f64, sy: f64| ((w64 + diag) / sx + 2.0) * ((h64 + diag) / sy + 2.0);
            if cells(sx, sy) > MAX_TILES as f64 {
                let k = (cells(sx, sy) / MAX_TILES as f64).sqrt();
                sx *= k;
                sy *= k;
            }
            let rows = ((h64 + diag) / sy).ceil() as i64 + 1;
            let cols = ((w64 + diag) / sx).ceil() as i64 + 1;
            for row in 0..rows {
                let y = -diag / 2.0 + row as f64 * sy;
                let off = if row % 2 == 1 { sx / 2.0 } else { 0.0 };
                for col in 0..cols {
                    let x = -diag / 2.0 + off + col as f64 * sx;
                    // 페이지 밖은 빼서 스트림을 작게
                    if x > -iw && x < w64 + iw && y > -iw && y < h64 + iw {
                        centers.push((x as f32, y as f32));
                    }
                }
            }
        } else {
            centers.push((w / 2.0, h / 2.0));
        }
        for (cx, cy) in centers {
            let _ = writeln!(
                c,
                "q {} {} {} {} {} {} cm",
                n(rad_c),
                n(rad_s),
                n(-rad_s),
                n(rad_c),
                n(cx),
                n(cy)
            );
            match (&wm.image, &prepared.watermark) {
                (Some(img), _) => {
                    let id = match image_cache {
                        Some(id) => *id,
                        None => match rewrite::add_image(dst, img) {
                            Ok(id) => *image_cache.insert(id),
                            Err(_) => {
                                c.push_str("Q\n");
                                continue;
                            }
                        },
                    };
                    if xo_res.is_empty() {
                        xo_res.push(("TspImg".into(), id));
                    }
                    let _ = writeln!(
                        c,
                        "{} 0 0 {} {} {} cm /TspImg Do",
                        n(item_w),
                        n(item_h),
                        n(-item_w / 2.0),
                        n(-item_h / 2.0)
                    );
                }
                (None, Some(runs)) => {
                    text_ops(
                        &mut c,
                        runs,
                        wm.size,
                        -item_w / 2.0,
                        -wm.size * 0.35,
                        book,
                        &mut fonts_used,
                    );
                }
                _ => {}
            }
            c.push_str("Q\n");
        }
        let gs = Dictionary::from_iter([
            ("Type", Object::Name(b"ExtGState".to_vec())),
            ("ca", Object::Real(wm.opacity.clamp(0.0, 1.0))),
            ("CA", Object::Real(wm.opacity.clamp(0.0, 1.0))),
        ]);
        let id = form(dst, media_box, c, fonts_used, xo_res, Some(gs));
        tag(dst, id, WATERMARK_KEY, serde_json::to_string(wm).ok());
        let name = format!("TspWm{index}");
        let block =
            format!("/Artifact <</Type /Pagination /Subtype /Watermark>> BDC q /{name} Do Q EMC\n");
        if wm.behind {
            under.push_str(&block);
        } else {
            over.push_str(&block);
        }
        xobjects.push((name, id));
    }

    if let (Some(hf), Some(slots)) = (&decor.header_footer, prepared.header_footer.get(&index)) {
        for (top, subtype) in [(true, "Header"), (false, "Footer")] {
            let mine: Vec<_> = slots.iter().filter(|(k, _)| (*k < 3) == top).collect();
            if mine.is_empty() {
                continue;
            }
            let mut c = String::new();
            let mut fonts_used = Vec::new();
            c.push_str(&cm);
            let _ = writeln!(
                c,
                "{} {} {} rg",
                n(hf.color.r),
                n(hf.color.g),
                n(hf.color.b)
            );
            let y = if top {
                h - hf.margin - hf.size * 0.8
            } else {
                hf.margin
            };
            for (k, runs) in mine {
                let tw = width(runs, hf.size);
                let x = match k % 3 {
                    0 => hf.margin,
                    1 => (w - tw) / 2.0,
                    _ => w - hf.margin - tw,
                };
                text_ops(&mut c, runs, hf.size, x, y, book, &mut fonts_used);
            }
            let id = form(dst, media_box, c, fonts_used, Vec::new(), None);
            tag(dst, id, HEADER_FOOTER_KEY, serde_json::to_string(hf).ok());
            let name = format!("Tsp{subtype}{index}");
            let _ = writeln!(
                over,
                "/Artifact <</Type /Pagination /Subtype /{subtype}>> BDC q /{name} Do Q EMC"
            );
            xobjects.push((name, id));
        }
    }
    (
        (!under.is_empty()).then_some(under),
        (!over.is_empty()).then_some(over),
        xobjects,
    )
}

fn form(
    dst: &mut Document,
    bbox: [f32; 4],
    content: String,
    fonts: Vec<(String, ObjectId)>,
    xobjects: Vec<(String, ObjectId)>,
    gs: Option<Dictionary>,
) -> ObjectId {
    let mut res = Dictionary::new();
    if !fonts.is_empty() {
        res.set(
            "Font",
            Dictionary::from_iter(
                fonts
                    .iter()
                    .map(|(k, v)| (k.as_str(), Object::Reference(*v))),
            ),
        );
    }
    if !xobjects.is_empty() {
        res.set(
            "XObject",
            Dictionary::from_iter(
                xobjects
                    .iter()
                    .map(|(k, v)| (k.as_str(), Object::Reference(*v))),
            ),
        );
    }
    if let Some(gs) = gs {
        res.set(
            "ExtGState",
            Dictionary::from_iter([("TspGS", Object::Dictionary(gs))]),
        );
    }
    let dict = Dictionary::from_iter([
        ("Type", Object::Name(b"XObject".to_vec())),
        ("Subtype", Object::Name(b"Form".to_vec())),
        (
            "BBox",
            Object::Array(bbox.iter().map(|v| Object::Real(*v)).collect()),
        ),
        ("Resources", Object::Dictionary(res)),
    ]);
    let mut s = Stream::new(dict, content.into_bytes());
    let _ = s.compress();
    dst.add_object(s)
}

/// 콘텐츠 스트림을 다시 쓴 연산에서 표시된 블록을 뺀다. 뺀 것이 있으면 새 바이트.
pub(crate) fn strip_content(
    bytes: &[u8],
    decor: &Decor,
    props: Option<&Dictionary>,
    doc: &Document,
) -> Option<Vec<u8>> {
    let mut ops = Content::decode(bytes).ok()?.operations;
    strip_ops(
        &mut ops,
        decor.strip_watermark,
        decor.strip_header_footer,
        props,
        doc,
    )
    .then(|| Content { operations: ops }.encode().ok())
    .flatten()
}

pub(crate) fn properties_of(
    res: &Dictionary,
    resolve: impl Fn(ObjectId) -> Option<Dictionary>,
) -> Option<Dictionary> {
    match res.get(b"Properties").ok()? {
        Object::Reference(r) => resolve(*r),
        Object::Dictionary(d) => Some(d.clone()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_and_tokens() {
        assert!(PageFilter::Odd.includes(0) && !PageFilter::Odd.includes(1));
        assert!(PageFilter::Range { from: 2, to: 3 }.includes(2));
        assert!(!PageFilter::Range { from: 2, to: 3 }.includes(3));
        assert_eq!(
            expand("{page} / {total} · {date}", 3, 10, "2026-12-03"),
            "3 / 10 · 2026-12-03"
        );
    }

    #[test]
    fn strips_only_marked_blocks() {
        let src = b"q 1 0 0 1 0 0 cm Q /Artifact <</Type /Pagination /Subtype /Watermark>> BDC q /X Do Q EMC BT (keep) Tj ET /Artifact <</Subtype /Footer>> BDC /Span <<>> BDC (f) Tj EMC EMC";
        let doc = Document::new();
        let only_wm = Decor {
            strip_watermark: true,
            ..Default::default()
        };
        let out = String::from_utf8(strip_content(src, &only_wm, None, &doc).unwrap()).unwrap();
        assert!(!out.contains("/X Do") && out.contains("(keep)") && out.contains("/Footer"));
        let both = Decor {
            strip_watermark: true,
            strip_header_footer: true,
            ..Default::default()
        };
        let out = String::from_utf8(strip_content(src, &both, None, &doc).unwrap()).unwrap();
        assert!(!out.contains("Footer") && !out.contains("(f)") && out.contains("(keep)"));
        assert!(
            strip_content(b"BT (a) Tj ET", &both, None, &doc).is_none(),
            "바뀐 것 없음"
        );
    }

    #[test]
    fn tiles_are_bounded_on_absurd_pages() {
        let wm = Watermark {
            text: "X".into(),
            image_path: None,
            image: None,
            size: 10.0,
            color: Rgb {
                r: 0.0,
                g: 0.0,
                b: 0.0,
            },
            bold: false,
            opacity: 0.5,
            rotation: 45.0,
            scale: 0.5,
            tiled: true,
            behind: false,
            pages: PageFilter::All,
        };
        let decor = Decor {
            watermark: Some(wm),
            ..Default::default()
        };
        let mut book = FontBook::default();
        let prepared = prepare(&decor, 1, &mut book);
        let mut doc = Document::new();
        book.embed(&mut doc).unwrap();
        let t = std::time::Instant::now();
        let mut img = None;
        let (_, over, _) = page_streams(
            &mut doc,
            &decor,
            &prepared,
            &book,
            0,
            [0.0, 0.0, 595.0, 99_999_999_841.0],
            0,
            &mut img,
        );
        assert!(over.is_some());
        assert!(t.elapsed().as_secs() < 2, "{:?}", t.elapsed());
        let form = doc
            .objects
            .values()
            .filter_map(|o| o.as_stream().ok())
            .find(|s| s.dict.has(b"TSPWatermark"))
            .unwrap();
        let content = form.decompressed_content().unwrap();
        let tiles = String::from_utf8_lossy(&content).matches(" cm\n").count();
        assert!(tiles <= MAX_TILES + 2, "{tiles}");
    }

    #[test]
    fn display_frame_maps_top_left() {
        // 90° 회전: 보이는 왼쪽 위(0, H')는 PDF의 왼쪽 위... 를 확인하는 대신 모서리 넷이 상자 안에 드는지 본다.
        for r in [0, 90, 180, 270] {
            let (m, w, h) = display_frame([0.0, 0.0, 600.0, 800.0], r);
            for (u, v) in [(0.0, 0.0), (w, 0.0), (0.0, h), (w, h)] {
                let x = m[0] * u + m[2] * v + m[4];
                let y = m[1] * u + m[3] * v + m[5];
                assert!(
                    (-0.01..=600.01).contains(&x) && (-0.01..=800.01).contains(&y),
                    "r={r} ({u},{v}) → ({x},{y})"
                );
            }
        }
        // 90°: 보이는 위쪽(v=H')은 PDF의 오른쪽 가장자리가 아니라 왼쪽(x=0)… 시계 방향 회전에서 위쪽 가장자리 = 원래 왼쪽
        let (m, _, h) = display_frame([0.0, 0.0, 600.0, 800.0], 90);
        let x_top = m[2] * h + m[4];
        assert!(x_top.abs() < 0.01, "{x_top}");
    }
}
