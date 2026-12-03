//! 편집을 반영한 새 콘텐츠 스트림 만들기.
//!
//! 새 스트림 = `q` + (원래 연산자, 지운 텍스트·바꾼 이미지만 고침) + `Q` + (새 텍스트·이미지).
//! - 지운 텍스트 연산자는 그냥 빼면 같은 줄에서 뒤따르는 글자가 앞으로 당겨진다(텍스트 위치가 이어지므로).
//!   그래서 뒤따르는 글자가 그 위치에 기대고 있으면, 원래 전진 거리만큼 글자 없이 움직이는 `[-n] TJ`로 바꾼다.
//!   거리는 PDFium이 알려 준 두 객체의 기준점 차이에서 구하므로 글꼴 폭을 몰라도 된다.
//! - 원래 이미지는 제자리에서 `q X cm … Q`로 감싸 옮기거나 바꾼다(겹침 순서 유지).

use std::collections::HashMap;

use lopdf::content::{Content, Operation};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream};

use crate::content::{self, Error, Mark, MarkKind};
use crate::fonts::{self, FaceKey, FontBook, Run};
use crate::matrix::{self, Matrix};
use crate::model::{ContentEdits, ImageData, ImageEdit, NewText};

/// 새 텍스트 한 줄: 기준점 행렬(글자 크기 1 기준)과 글꼴 묶음.
pub struct LaidLine {
    pub matrix: Matrix,
    pub runs: Vec<Run>,
    pub width: f32,
}

/// 줄 간격 기본값(글자 크기 배수).
pub const LINE_GAP: f32 = 1.2;

/// 새 텍스트를 줄로 배치한다.
pub fn layout(t: &NewText) -> Vec<LaidLine> {
    let lines = match t.width {
        Some(w) if w > 0.0 => fonts::wrap(&t.text, &t.font, t.size, w),
        _ => t.text.split('\n').map(str::to_owned).collect(),
    };
    let lh = t.line_height.unwrap_or(t.size * LINE_GAP);
    lines
        .iter()
        .enumerate()
        .map(|(k, line)| {
            let runs = fonts::shape(line, &t.font);
            let width = runs.iter().map(|r| r.width(t.size)).sum();
            let shift: Matrix = [1.0, 0.0, 0.0, 1.0, 0.0, -(k as f32) * lh];
            LaidLine {
                matrix: matrix::mul(&shift, &t.matrix),
                runs,
                width,
            }
        })
        .collect()
}

/// 새 텍스트의 페이지 공간 경계 [x0, y0, x1, y1](화면 표시·클릭 판정용).
pub fn text_bounds(t: &NewText) -> [f32; 4] {
    let lines = layout(t);
    let mut b = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
    for l in &lines {
        // 글자 크기 1 기준 텍스트 공간에서 [0, 너비] × [아래 0.25, 위 0.9] 상자
        let w = l.width.max(t.size * 0.5);
        for (x, y) in [
            (0.0, -0.25 * t.size),
            (w, -0.25 * t.size),
            (0.0, 0.9 * t.size),
            (w, 0.9 * t.size),
        ] {
            let (px, py) = matrix::apply(&l.matrix, x, y);
            b = [b[0].min(px), b[1].min(py), b[2].max(px), b[3].max(py)];
        }
    }
    if lines.is_empty() {
        let (x, y) = matrix::apply(&t.matrix, 0.0, 0.0);
        b = [x, y, x + t.size, y + t.size];
    }
    b
}

/// 페이지의 새 텍스트를 모두 배치하고 쓸 글리프를 글꼴 장부에 올린다.
pub fn prepare(edits: &ContentEdits, book: &mut FontBook) -> Vec<Vec<LaidLine>> {
    edits
        .new_texts
        .iter()
        .map(|t| {
            let lines = layout(t);
            for l in &lines {
                book.use_runs(&l.runs);
            }
            lines
        })
        .collect()
}

fn op(name: &str, operands: Vec<Object>) -> Operation {
    Operation::new(name, operands)
}

fn reals(v: &[f32]) -> Vec<Object> {
    v.iter().map(|x| Object::Real(*x)).collect()
}

/// 이미지 데이터 → 이미지 XObject.
pub fn image_xobject(data: &ImageData) -> Result<Stream, String> {
    let bytes = data.bytes.as_slice();
    let mut dict = Dictionary::new();
    dict.set("Type", Object::Name(b"XObject".to_vec()));
    dict.set("Subtype", Object::Name(b"Image".to_vec()));
    dict.set("BitsPerComponent", 8);
    if bytes.starts_with(&[0xFF, 0xD8]) {
        // JPEG은 그대로 넣는다(재압축 없음).
        let img = image::load_from_memory_with_format(bytes, image::ImageFormat::Jpeg)
            .map_err(|e| format!("JPEG: {e}"))?;
        let cs: &[u8] = match img.color().channel_count() {
            1 => b"DeviceGray",
            4 => b"DeviceCMYK",
            _ => b"DeviceRGB",
        };
        dict.set("Width", img.width() as i64);
        dict.set("Height", img.height() as i64);
        dict.set("ColorSpace", Object::Name(cs.to_vec()));
        dict.set("Filter", Object::Name(b"DCTDecode".to_vec()));
        return Ok(Stream::new(dict, bytes.to_vec()).with_compression(false));
    }
    let img = image::load_from_memory(bytes)
        .map_err(|e| format!("이미지: {e}"))?
        .to_rgba8();
    let (w, h) = img.dimensions();
    let mut rgb = Vec::with_capacity((w * h * 3) as usize);
    let mut alpha = Vec::with_capacity((w * h) as usize);
    for p in img.pixels() {
        rgb.extend_from_slice(&p.0[..3]);
        alpha.push(p.0[3]);
    }
    dict.set("Width", w as i64);
    dict.set("Height", h as i64);
    dict.set("ColorSpace", Object::Name(b"DeviceRGB".to_vec()));
    let mut s = Stream::new(dict, rgb);
    let _ = s.compress();
    if alpha.iter().any(|&a| a < 255) {
        // 투명도는 SMask로(호출자가 객체로 넣고 참조를 건다).
        s.dict.set(
            "TSPAlpha",
            Object::String(alpha, lopdf::StringFormat::Hexadecimal),
        );
    }
    Ok(s)
}

/// 이미지 XObject를 문서에 넣는다(투명도가 있으면 SMask도).
pub fn add_image(dst: &mut Document, data: &ImageData) -> Result<ObjectId, String> {
    let mut s = image_xobject(data)?;
    if let Some(Object::String(alpha, _)) = s.dict.remove(b"TSPAlpha") {
        let mut d = Dictionary::new();
        d.set("Type", Object::Name(b"XObject".to_vec()));
        d.set("Subtype", Object::Name(b"Image".to_vec()));
        d.set(
            "Width",
            s.dict.get(b"Width").cloned().unwrap_or(Object::Integer(1)),
        );
        d.set(
            "Height",
            s.dict.get(b"Height").cloned().unwrap_or(Object::Integer(1)),
        );
        d.set("ColorSpace", Object::Name(b"DeviceGray".to_vec()));
        d.set("BitsPerComponent", 8);
        let mut mask = Stream::new(d, alpha);
        let _ = mask.compress();
        let mask_id = dst.add_object(mask);
        s.dict.set("SMask", Object::Reference(mask_id));
    }
    Ok(dst.add_object(s))
}

/// 리소스 딕셔너리에서 쓰지 않는 이름(`TSP{prefix}{n}`).
fn fresh_name(sub: &Dictionary, prefix: &str, n: &mut u32) -> Vec<u8> {
    loop {
        let name = format!("TSP{prefix}{n}").into_bytes();
        *n += 1;
        if !sub.has(&name) {
            return name;
        }
    }
}

fn sub_dict(res: &Dictionary, key: &[u8]) -> Dictionary {
    match res.get(key) {
        Ok(Object::Dictionary(d)) => d.clone(),
        _ => Dictionary::new(),
    }
}

/// 다시 쓴 페이지: 콘텐츠 바이트와 리소스에 더할 이름들(값은 `dst`의 객체).
pub struct Rewritten {
    pub content: Vec<u8>,
    pub fonts: Vec<(Vec<u8>, ObjectId)>,
    pub xobjects: Vec<(Vec<u8>, ObjectId)>,
}

/// 원래 페이지 연산자 `ops`에 편집을 반영하고, 새 텍스트·이미지를 덧붙인 콘텐츠 바이트.
///
/// `resources`는 원래 페이지 리소스(하위 `/Font`·`/XObject`는 직접 딕셔너리로 풀어 둔 것, 이름 충돌 확인용).
/// 새 이미지 객체는 `dst`에 넣고, 더할 리소스 이름은 결과로 돌려준다.
#[allow(clippy::too_many_arguments)]
pub fn rewrite(
    src: &Document,
    page_id: ObjectId,
    ops: Vec<Operation>,
    edits: &ContentEdits,
    laid: &[Vec<LaidLine>],
    book: &FontBook,
    dst: &mut Document,
    resources: &Dictionary,
) -> Result<Rewritten, Error> {
    let marks = content::marks(src, page_id, &ops);
    let (nt, ni) = content::counts(&marks);
    if nt != edits.base.texts.len() || ni != edits.base.images.len() {
        return Err(Error::Mismatch);
    }
    let mut fonts_res = sub_dict(resources, b"Font");
    let mut xobj_res = sub_dict(resources, b"XObject");
    let mut counter = 0;
    let mut added = Rewritten {
        content: Vec::new(),
        fonts: Vec::new(),
        xobjects: Vec::new(),
    };

    // 연산자 위치 → 표시
    let mark_at: HashMap<usize, (MarkKind, u32)> = {
        let (mut t, mut i) = (0u32, 0u32);
        marks
            .iter()
            .map(|Mark { op, kind }| {
                let idx = match kind {
                    MarkKind::Text => {
                        t += 1;
                        t - 1
                    }
                    MarkKind::Image => {
                        i += 1;
                        i - 1
                    }
                };
                (*op, (*kind, idx))
            })
            .collect()
    };
    let text_ops: Vec<usize> = marks
        .iter()
        .filter(|m| m.kind == MarkKind::Text)
        .map(|m| m.op)
        .collect();

    let mut out: Vec<Operation> = Vec::with_capacity(ops.len() + 8);
    out.push(op("q", vec![]));
    // 수평 배율(Tz)은 q/Q로 저장·복원된다.
    let mut th = 1.0f32;
    let mut th_stack: Vec<f32> = Vec::new();
    for (k, o) in ops.iter().enumerate() {
        match o.operator.as_str() {
            "q" => th_stack.push(th),
            "Q" => th = th_stack.pop().unwrap_or(1.0),
            "Tz" => {
                if let Some(v) = o.operands.first().and_then(|v| v.as_float().ok()) {
                    th = v / 100.0;
                }
            }
            _ => {}
        }
        match mark_at.get(&k) {
            Some((MarkKind::Text, t)) if edits.removed_texts.contains(t) => {
                // ' 와 " 는 줄 바꿈(과 간격 설정)도 한다: 그 부분은 남긴다.
                match (o.operator.as_str(), o.operands.as_slice()) {
                    ("'", _) => out.push(op("T*", vec![])),
                    ("\"", [aw, ac, _]) => {
                        out.push(op("Tw", vec![aw.clone()]));
                        out.push(op("Tc", vec![ac.clone()]));
                        out.push(op("T*", vec![]));
                    }
                    _ => {}
                }
                // 다음 텍스트 연산자가 이 위치에 기대는지(사이에 위치 지정이 없는지)
                let ti = *t as usize;
                let dependent = text_ops.get(ti + 1).is_some_and(|&next| {
                    !matches!(ops[next].operator.as_str(), "'" | "\"")
                        && !ops[k + 1..next].iter().any(|x| {
                            matches!(x.operator.as_str(), "Td" | "TD" | "Tm" | "T*" | "BT" | "ET")
                        })
                });
                if dependent {
                    let cur = &edits.base.texts[ti];
                    let next = &edits.base.texts[ti + 1];
                    if let Some(inv) = matrix::invert(&cur.matrix)
                        && cur.font_size.abs() > 1e-6
                    {
                        let (dx, _) = matrix::apply_vec(
                            &inv,
                            next.matrix[4] - cur.matrix[4],
                            next.matrix[5] - cur.matrix[5],
                        );
                        let n = -dx * 1000.0 / (cur.font_size * th);
                        out.push(op("TJ", vec![Object::Array(vec![Object::Real(n)])]));
                    }
                }
            }
            Some((MarkKind::Image, i)) => match edits.images.get(i) {
                None => out.push(o.clone()),
                Some(ImageEdit::Delete) => {}
                Some(ImageEdit::Place { matrix: m }) => {
                    let old = edits.base.images[*i as usize].matrix;
                    let x = matrix::invert(&old)
                        .map(|inv| matrix::mul(m, &inv))
                        .unwrap_or(matrix::IDENTITY);
                    out.push(op("q", vec![]));
                    out.push(op("cm", reals(&x)));
                    out.push(o.clone());
                    out.push(op("Q", vec![]));
                }
                Some(ImageEdit::Replace { data, matrix: m }) => {
                    let old = edits.base.images[*i as usize].matrix;
                    let x = matrix::invert(&old)
                        .map(|inv| matrix::mul(m, &inv))
                        .unwrap_or(matrix::IDENTITY);
                    let id = add_image(dst, data).map_err(|_| Error::Image)?;
                    let name = fresh_name(&xobj_res, "I", &mut counter);
                    xobj_res.set(name.clone(), Object::Reference(id));
                    added.xobjects.push((name.clone(), id));
                    out.push(op("q", vec![]));
                    out.push(op("cm", reals(&x)));
                    out.push(op("Do", vec![Object::Name(name)]));
                    out.push(op("Q", vec![]));
                }
            },
            _ => out.push(o.clone()),
        }
    }
    out.push(op("Q", vec![]));

    // 새 텍스트
    let mut font_names: HashMap<FaceKey, Vec<u8>> = HashMap::new();
    for (t, lines) in edits.new_texts.iter().zip(laid) {
        out.push(op("BT", vec![]));
        out.push(op("rg", reals(&t.color)));
        for l in lines {
            let mut first = true;
            for r in &l.runs {
                let key = r.face.key();
                let name = match font_names.get(&key) {
                    Some(n) => n.clone(),
                    None => {
                        let id = book.font_id(r.face).ok_or(Error::Font)?;
                        let n = fresh_name(&fonts_res, "F", &mut counter);
                        fonts_res.set(n.clone(), Object::Reference(id));
                        added.fonts.push((n.clone(), id));
                        font_names.insert(key, n.clone());
                        n
                    }
                };
                out.push(op("Tf", vec![Object::Name(name), Object::Real(t.size)]));
                if first {
                    out.push(op("Tm", reals(&l.matrix)));
                    first = false;
                }
                out.push(op("TJ", vec![book.encode(r)]));
            }
        }
        out.push(op("ET", vec![]));
    }

    // 새 이미지
    for img in &edits.new_images {
        let id = add_image(dst, &img.data).map_err(|_| Error::Image)?;
        let name = fresh_name(&xobj_res, "I", &mut counter);
        xobj_res.set(name.clone(), Object::Reference(id));
        added.xobjects.push((name.clone(), id));
        out.push(op("q", vec![]));
        out.push(op("cm", reals(&img.matrix)));
        out.push(op("Do", vec![Object::Name(name)]));
        out.push(op("Q", vec![]));
    }

    added.content = Content { operations: out }.encode().map_err(Error::Pdf)?;
    Ok(added)
}

/// 페이지 리소스를 직접 딕셔너리로 풀고, 하위 `/Font`·`/XObject`도 직접 딕셔너리로 푼 복사본.
pub fn owned_resources(
    resources: Option<&Object>,
    resolve: impl Fn(ObjectId) -> Option<Dictionary>,
) -> Dictionary {
    let mut res = match resources {
        Some(Object::Dictionary(d)) => d.clone(),
        Some(Object::Reference(id)) => resolve(*id).unwrap_or_default(),
        _ => Dictionary::new(),
    };
    for key in [&b"Font"[..], b"XObject"] {
        if let Ok(Object::Reference(id)) = res.get(key) {
            let d = resolve(*id).unwrap_or_default();
            res.set(key, d);
        }
    }
    res
}
