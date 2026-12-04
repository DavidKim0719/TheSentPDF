//! 양식(AcroForm) 필드: 읽기, 값 바꾸기, 외관 스트림 만들기 (ISO 32000-1 12.7).
//!
//! - 필드 ID는 **끝 필드(terminal field) 객체 번호**(`obj12-0`)다. 증분 저장은 객체 번호를 바꾸지 않으므로
//!   저장한 뒤에도 같은 ID로 이어서 고칠 수 있다. 화면에는 전체 이름(`addr.city`)을 함께 보여 준다.
//! - 값을 바꾼 필드만 다시 쓴다: 필드의 `/V`, 위젯의 `/AS`(체크·라디오), 위젯의 `/AP`(텍스트·선택).
//!   외관을 직접 만들어 넣으므로 `/NeedAppearances` 없이도 어느 뷰어에서나 같은 값이 보인다.
//! - 외관 글꼴: 글이 출력 가능한 ASCII뿐이고 `/DA` 글꼴을 `/DR`에서 찾으면 그 글꼴을, 아니면(한국어 등)
//!   주석과 같은 비내장 한국어 CID 글꼴을 쓴다.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write;

use lopdf::{Dictionary, Document, Object, ObjectId, Stream};
use serde::{Deserialize, Serialize};

use tsp_edit::fonts::FontBook;

use crate::appearance::{char_width_em, wrap_lines};
use crate::model::{Rect, Rgb};
use crate::textout::{self, TextBlock, TextLine};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum FieldKind {
    Text {
        multiline: bool,
        password: bool,
        max_len: Option<u32>,
        /// 칸마다 한 글자(`MaxLen`과 함께).
        comb: bool,
    },
    Checkbox,
    Radio,
    Combo {
        editable: bool,
    },
    List {
        multi: bool,
    },
    /// 누름 단추: 값이 없다(보여 주기만).
    Button,
    /// 서명 칸: 서명은 1차 이후(보여 주기만).
    Signature,
}

/// 필드 값. 체크·라디오는 켜진 상태 이름(꺼짐은 `Off`), 선택은 내보내기 값 목록.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "camelCase")]
pub enum FormValue {
    Text(String),
    Choice(Vec<String>),
    State(String),
}

pub const OFF: &str = "Off";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChoiceOption {
    /// 내보내기 값(`/V`에 들어가는 값).
    pub value: String,
    pub label: String,
}

/// 필드가 화면에 놓이는 자리 하나.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Widget {
    /// 원래 파일의 페이지 번호.
    pub page: u32,
    /// PDF 공간.
    pub rect: Rect,
    /// 체크·라디오에서 이 위젯이 켜졌을 때의 상태 이름.
    pub on: Option<String>,
    #[serde(skip)]
    pub obj: ObjectId,
    #[serde(skip)]
    rotate: i32,
}

/// `/DA`(기본 모양)에서 읽은 글자 모양.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextStyle {
    #[serde(skip)]
    font: Option<String>,
    /// pt. 0이면 자동 크기.
    pub size: f32,
    pub color: Rgb,
    /// 0 왼쪽, 1 가운데, 2 오른쪽.
    pub align: u8,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Field {
    pub id: String,
    /// 전체 이름(`addr.city`).
    pub name: String,
    pub kind: FieldKind,
    pub value: FormValue,
    pub read_only: bool,
    pub required: bool,
    pub options: Vec<ChoiceOption>,
    pub widgets: Vec<Widget>,
    pub style: TextStyle,
    #[serde(skip)]
    pub obj: ObjectId,
    /// `/Fields`에만 있는 똑같은 사본(어느 페이지에도 없는 객체). macOS 미리보기(Quartz)가
    /// 저장한 양식에서 생긴다. 값을 쓸 때 `/V`를 함께 맞춘다.
    #[serde(skip)]
    pub(crate) twins: Vec<ObjectId>,
}

/// 필드 ID → 현재 값.
pub type FormValues = BTreeMap<String, FormValue>;

pub fn field_id(obj: ObjectId) -> String {
    format!("obj{}-{}", obj.0, obj.1)
}

/// 값이 필드 종류에 맞는지. 맞지 않으면 쓰지 않는다.
pub fn value_fits(f: &Field, v: &FormValue) -> bool {
    match (&f.kind, v) {
        (FieldKind::Text { max_len, .. }, FormValue::Text(s)) => {
            max_len.is_none_or(|m| s.chars().count() <= m as usize)
        }
        (FieldKind::Checkbox | FieldKind::Radio, FormValue::State(s)) => {
            s == OFF || f.widgets.iter().any(|w| w.on.as_deref() == Some(s))
        }
        (FieldKind::Combo { editable }, FormValue::Choice(v)) => {
            v.len() <= 1 && (*editable || v.iter().all(|x| f.options.iter().any(|o| &o.value == x)))
        }
        (FieldKind::List { multi }, FormValue::Choice(v)) => {
            (*multi || v.len() <= 1) && v.iter().all(|x| f.options.iter().any(|o| &o.value == x))
        }
        _ => false,
    }
}

// ───────────────────────── 읽기 ─────────────────────────

fn resolve<'a>(doc: &'a Document, o: &'a Object) -> &'a Object {
    match o {
        Object::Reference(r) => doc.get_object(*r).unwrap_or(o),
        _ => o,
    }
}

fn dict_of<'a>(doc: &'a Document, o: &'a Object) -> Option<&'a Dictionary> {
    resolve(doc, o).as_dict().ok()
}

fn get<'a>(doc: &'a Document, d: &'a Dictionary, key: &[u8]) -> Option<&'a Object> {
    d.get(key).ok().map(|o| resolve(doc, o))
}

fn int(o: &Object) -> Option<i64> {
    match o {
        Object::Integer(i) => Some(*i),
        Object::Real(r) => Some(*r as i64),
        _ => None,
    }
}

fn text(doc: &Document, o: &Object) -> Option<String> {
    match resolve(doc, o) {
        Object::String(b, _) => Some(crate::pdf::decode_text(b)),
        Object::Name(n) => Some(String::from_utf8_lossy(n).into_owned()),
        _ => None,
    }
}

/// 상속되는 속성(12.7.3.1 표 220 등).
#[derive(Clone, Default)]
struct Inherited {
    name: String,
    ft: Option<Vec<u8>>,
    ff: i64,
    v: Option<Object>,
    da: Option<Vec<u8>>,
    q: i64,
    opt: Option<Object>,
    max_len: Option<i64>,
    dr: Option<Dictionary>,
}

fn is_widget(d: &Dictionary) -> bool {
    d.get(b"Subtype")
        .and_then(Object::as_name)
        .is_ok_and(|n| n == b"Widget")
}

/// 문서의 양식 필드. 양식이 없으면 빈 목록.
pub fn read_fields(doc: &Document, pages: &[ObjectId]) -> Vec<Field> {
    let mut page_of: HashMap<ObjectId, u32> = HashMap::new();
    for (i, &p) in pages.iter().enumerate() {
        for a in crate::pdf::annot_refs(doc, p) {
            page_of.entry(a).or_insert(i as u32);
        }
    }
    let page_index: HashMap<ObjectId, u32> = pages
        .iter()
        .enumerate()
        .map(|(i, &p)| (p, i as u32))
        .collect();

    let Some(acro) = doc
        .catalog()
        .ok()
        .and_then(|c| get(doc, c, b"AcroForm"))
        .and_then(|o| o.as_dict().ok())
    else {
        return Vec::new();
    };
    let root = Inherited {
        da: get(doc, acro, b"DA")
            .and_then(|o| o.as_str().ok())
            .map(<[u8]>::to_vec),
        q: get(doc, acro, b"Q").and_then(int).unwrap_or(0),
        dr: get(doc, acro, b"DR")
            .and_then(|o| o.as_dict().ok())
            .cloned(),
        ..Default::default()
    };
    let Some(Object::Array(fields)) = get(doc, acro, b"Fields") else {
        return Vec::new();
    };
    // 페이지 위젯을 (이름, 자리)로: 페이지에 없는 `/Fields` 항목의 짝을 찾는다.
    let mut on_page: HashMap<(Vec<u8>, [i64; 4]), ObjectId> = HashMap::new();
    for &w in page_of.keys() {
        if let Some(key) = doc.get_dictionary(w).ok().and_then(|d| twin_key(doc, d)) {
            on_page.entry(key).or_insert(w);
        }
    }
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let ctx = Ctx {
        doc,
        page_of: &page_of,
        page_index: &page_index,
        on_page: &on_page,
    };
    for f in fields {
        if let Ok(id) = f.as_reference() {
            ctx.walk(id, &root, 0, &mut seen, &mut out);
        }
    }
    // `/Fields`에서 닿지 않은 페이지 위젯도 필드로(필드 목록이 빠졌거나 사본을 가리키는 파일).
    let mut covered: HashSet<ObjectId> = out
        .iter()
        .flat_map(|f| f.widgets.iter().map(|w| w.obj))
        .collect();
    for &p in pages {
        for a in crate::pdf::annot_refs(doc, p) {
            if covered.contains(&a) || seen.contains(&a) {
                continue;
            }
            let Ok(d) = doc.get_dictionary(a) else {
                continue;
            };
            if !is_widget(d) {
                continue;
            }
            let top = top_field(doc, a);
            if seen.contains(&top) {
                continue;
            }
            let before = out.len();
            ctx.walk(top, &root, 0, &mut seen, &mut out);
            covered.extend(
                out[before..]
                    .iter()
                    .flat_map(|f| f.widgets.iter().map(|w| w.obj)),
            );
        }
    }
    out
}

/// 맨 위 조상 필드(`/Parent`를 따라간다).
fn top_field(doc: &Document, id: ObjectId) -> ObjectId {
    let mut cur = id;
    for _ in 0..32 {
        match doc
            .get_dictionary(cur)
            .ok()
            .and_then(|d| d.get(b"Parent").ok())
            .and_then(|o| o.as_reference().ok())
        {
            Some(p) if doc.get_dictionary(p).is_ok() => cur = p,
            _ => break,
        }
    }
    cur
}

/// 홀로 선 위젯 필드의 (이름, 자리). 짝 찾기에 쓴다.
fn twin_key(doc: &Document, d: &Dictionary) -> Option<(Vec<u8>, [i64; 4])> {
    if !is_widget(d) || d.has(b"Kids") || d.has(b"Parent") {
        return None;
    }
    let t = get(doc, d, b"T")?.as_str().ok()?.to_vec();
    let r = crate::pdf::rect_of(d)?;
    let q = |v: f32| (v * 100.0).round() as i64;
    Some((t, [q(r.x0), q(r.y0), q(r.x1), q(r.y1)]))
}

struct Ctx<'a> {
    doc: &'a Document,
    page_of: &'a HashMap<ObjectId, u32>,
    page_index: &'a HashMap<ObjectId, u32>,
    on_page: &'a HashMap<(Vec<u8>, [i64; 4]), ObjectId>,
}

impl Ctx<'_> {
    fn walk(
        &self,
        id: ObjectId,
        parent: &Inherited,
        depth: u32,
        seen: &mut HashSet<ObjectId>,
        out: &mut Vec<Field>,
    ) {
        let doc = self.doc;
        if depth > 32 || !seen.insert(id) {
            return;
        }
        let Ok(d) = doc.get_dictionary(id) else {
            return;
        };
        // 어느 페이지에도 없는 홀로 선 위젯이면 페이지에 있는 똑같은 위젯(짝)을 대신 읽는다.
        if !self.page_of.contains_key(&id)
            && !self.has_page(d)
            && let Some(&twin) = twin_key(doc, d).and_then(|k| self.on_page.get(&k))
            && twin != id
            && !seen.contains(&twin)
        {
            let before = out.len();
            self.walk(twin, parent, depth + 1, seen, out);
            if let Some(f) = out[before..].iter_mut().find(|f| f.obj == twin) {
                f.twins.push(id);
            }
            return;
        }
        let mut inh = parent.clone();
        if let Some(t) = d.get(b"T").ok().and_then(|o| text(doc, o)) {
            inh.name = if parent.name.is_empty() {
                t
            } else {
                format!("{}.{t}", parent.name)
            };
        }
        if let Some(Object::Name(n)) = get(doc, d, b"FT") {
            inh.ft = Some(n.clone());
        }
        if let Some(f) = get(doc, d, b"Ff").and_then(int) {
            inh.ff = f;
        }
        if let Some(v) = get(doc, d, b"V") {
            inh.v = Some(v.clone());
        }
        if let Some(s) = get(doc, d, b"DA").and_then(|o| o.as_str().ok()) {
            inh.da = Some(s.to_vec());
        }
        if let Some(q) = get(doc, d, b"Q").and_then(int) {
            inh.q = q;
        }
        if let Some(o) = get(doc, d, b"Opt") {
            inh.opt = Some(o.clone());
        }
        if let Some(m) = get(doc, d, b"MaxLen").and_then(int) {
            inh.max_len = Some(m);
        }
        if let Some(dr) = get(doc, d, b"DR").and_then(|o| o.as_dict().ok()) {
            inh.dr = Some(dr.clone());
        }

        let kids: Vec<ObjectId> = match get(doc, d, b"Kids") {
            Some(Object::Array(a)) => a.iter().filter_map(|o| o.as_reference().ok()).collect(),
            _ => Vec::new(),
        };
        // 이름이 있거나 자식이 있는 자식은 하위 필드, 이름 없는 위젯은 이 필드의 위젯.
        let is_field = |k: ObjectId| {
            doc.get_dictionary(k)
                .is_ok_and(|kd| kd.has(b"T") || kd.has(b"Kids") || !is_widget(kd))
        };
        if kids.iter().any(|&k| is_field(k)) {
            for k in kids {
                if is_field(k) {
                    self.walk(k, &inh, depth + 1, seen, out);
                }
            }
            return;
        }
        let widget_ids = if kids.is_empty() { vec![id] } else { kids };
        if let Some(f) = self.field(id, &inh, &widget_ids) {
            out.push(f);
        }
    }

    fn has_page(&self, d: &Dictionary) -> bool {
        d.get(b"P")
            .and_then(Object::as_reference)
            .is_ok_and(|p| self.page_index.contains_key(&p))
    }

    fn field(&self, id: ObjectId, inh: &Inherited, widget_ids: &[ObjectId]) -> Option<Field> {
        let doc = self.doc;
        let ff = inh.ff;
        let ft = inh.ft.as_deref()?;
        let kind = match ft {
            b"Tx" => {
                let multiline = ff & (1 << 12) != 0;
                let password = ff & (1 << 13) != 0;
                let max_len = inh.max_len.filter(|m| *m > 0).map(|m| m as u32);
                FieldKind::Text {
                    multiline,
                    password,
                    max_len,
                    comb: ff & (1 << 24) != 0 && max_len.is_some() && !multiline && !password,
                }
            }
            b"Btn" if ff & (1 << 16) != 0 => FieldKind::Button,
            b"Btn" if ff & (1 << 15) != 0 => FieldKind::Radio,
            b"Btn" => FieldKind::Checkbox,
            b"Ch" if ff & (1 << 17) != 0 => FieldKind::Combo {
                editable: ff & (1 << 18) != 0,
            },
            b"Ch" => FieldKind::List {
                multi: ff & (1 << 21) != 0,
            },
            b"Sig" => FieldKind::Signature,
            _ => return None,
        };

        let mut widgets = Vec::new();
        for &w in widget_ids {
            let Ok(wd) = doc.get_dictionary(w) else {
                continue;
            };
            let Some(rect) = crate::pdf::rect_of(wd) else {
                continue;
            };
            let page = self.page_of.get(&w).copied().or_else(|| {
                wd.get(b"P")
                    .and_then(Object::as_reference)
                    .ok()
                    .and_then(|p| self.page_index.get(&p).copied())
            });
            let Some(page) = page else {
                continue; // 어느 페이지에도 없는 위젯(숨은 필드)
            };
            let on = matches!(kind, FieldKind::Checkbox | FieldKind::Radio)
                .then(|| on_state(doc, wd))
                .flatten();
            let rotate = get(doc, wd, b"MK")
                .and_then(|o| o.as_dict().ok())
                .and_then(|mk| get(doc, mk, b"R"))
                .and_then(int)
                .unwrap_or(0) as i32;
            widgets.push(Widget {
                page,
                rect,
                on,
                obj: w,
                rotate: rotate.rem_euclid(360),
            });
        }
        if widgets.is_empty() {
            return None;
        }

        let options: Vec<ChoiceOption> = match inh.opt.as_ref().map(|o| resolve(doc, o)) {
            Some(Object::Array(a)) => a
                .iter()
                .filter_map(|o| match resolve(doc, o) {
                    Object::Array(pair) if pair.len() >= 2 => Some(ChoiceOption {
                        value: text(doc, &pair[0])?,
                        label: text(doc, &pair[1])?,
                    }),
                    other => text(doc, other).map(|s| ChoiceOption {
                        value: s.clone(),
                        label: s,
                    }),
                })
                .collect(),
            _ => Vec::new(),
        };

        let v = inh.v.as_ref().map(|o| resolve(doc, o));
        let value = match &kind {
            FieldKind::Text { .. } => {
                FormValue::Text(v.and_then(|o| text(doc, o)).unwrap_or_default())
            }
            FieldKind::Checkbox | FieldKind::Radio => {
                let from_v = v
                    .and_then(|o| o.as_name().ok())
                    .map(|n| String::from_utf8_lossy(n).into_owned());
                let from_as = || {
                    widget_ids.iter().find_map(|&w| {
                        let s = doc
                            .get_dictionary(w)
                            .ok()?
                            .get(b"AS")
                            .ok()?
                            .as_name()
                            .ok()?;
                        (s != OFF.as_bytes()).then(|| String::from_utf8_lossy(s).into_owned())
                    })
                };
                FormValue::State(from_v.or_else(from_as).unwrap_or_else(|| OFF.into()))
            }
            FieldKind::Combo { .. } | FieldKind::List { .. } => FormValue::Choice(match v {
                Some(Object::Array(a)) => a.iter().filter_map(|o| text(doc, o)).collect(),
                Some(o) => text(doc, o).into_iter().collect(),
                None => Vec::new(),
            }),
            FieldKind::Button | FieldKind::Signature => FormValue::Text(String::new()),
        };

        let (font, size, color) = parse_da(inh.da.as_deref().unwrap_or(b""));
        Some(Field {
            id: field_id(id),
            name: inh.name.clone(),
            kind,
            value,
            read_only: ff & 1 != 0,
            required: ff & 2 != 0,
            options,
            widgets,
            style: TextStyle {
                font,
                size,
                color,
                align: inh.q.clamp(0, 2) as u8,
            },
            obj: id,
            twins: Vec::new(),
        })
    }
}

/// 위젯 외관(`/AP /N` 또는 `/D`)에서 꺼짐이 아닌 상태 이름.
fn on_state(doc: &Document, wd: &Dictionary) -> Option<String> {
    let ap = get(doc, wd, b"AP")?.as_dict().ok()?;
    for key in [&b"N"[..], b"D"] {
        if let Some(Object::Dictionary(states)) = get(doc, ap, key)
            && let Some((k, _)) = states.iter().find(|(k, _)| k.as_slice() != OFF.as_bytes())
        {
            return Some(String::from_utf8_lossy(k).into_owned());
        }
    }
    // 외관이 없는 체크박스: 관례상 Yes
    Some("Yes".into())
}

/// `/DA` 문자열에서 글꼴 이름·크기·색.
fn parse_da(da: &[u8]) -> (Option<String>, f32, Rgb) {
    let s = String::from_utf8_lossy(da);
    let toks: Vec<&str> = s.split_whitespace().collect();
    let mut font = None;
    let mut size = 0.0;
    let mut color = Rgb {
        r: 0.0,
        g: 0.0,
        b: 0.0,
    };
    let f = |t: &str| t.parse::<f32>().ok();
    for (i, t) in toks.iter().enumerate() {
        match *t {
            "Tf" if i >= 2 => {
                font = toks[i - 2].strip_prefix('/').map(str::to_owned);
                size = f(toks[i - 1]).unwrap_or(0.0);
            }
            "g" if i >= 1 => {
                if let Some(v) = f(toks[i - 1]) {
                    color = Rgb { r: v, g: v, b: v };
                }
            }
            "rg" if i >= 3 => {
                if let (Some(r), Some(g), Some(b)) =
                    (f(toks[i - 3]), f(toks[i - 2]), f(toks[i - 1]))
                {
                    color = Rgb { r, g, b };
                }
            }
            "k" if i >= 4 => {
                let v: Vec<f32> = toks[i - 4..i].iter().filter_map(|t| f(t)).collect();
                if v.len() == 4 {
                    color = Rgb {
                        r: (1.0 - v[0]) * (1.0 - v[3]),
                        g: (1.0 - v[1]) * (1.0 - v[3]),
                        b: (1.0 - v[2]) * (1.0 - v[3]),
                    };
                }
            }
            _ => {}
        }
    }
    (font, size.max(0.0), color)
}

// ───────────────────────── 쓰기 ─────────────────────────

fn n(v: f32) -> String {
    let s = format!("{v:.3}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.into() }
}

fn literal(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('(');
    for ch in s.chars() {
        match ch {
            '(' | ')' | '\\' => {
                out.push('\\');
                out.push(ch);
            }
            _ => out.push(ch),
        }
    }
    out.push(')');
    out
}

fn printable_ascii(s: &str) -> bool {
    s.chars().all(|c| c == '\n' || (' '..='~').contains(&c))
}

/// 바뀐 필드를 `dst`(증분 업데이트 문서)에 쓴다. `korean_font`는 한국어 글꼴 객체를 (한 번만) 만든다.
/// 쓴 것이 있으면 true.
pub(crate) fn write_changes(
    src: &Document,
    dst: &mut Document,
    fields: &[Field],
    current: &FormValues,
    book: &FontBook,
    korean_font: &mut dyn FnMut(&mut Document) -> ObjectId,
) -> bool {
    let acro_dr = acro_dr(src);
    // 필드와 위젯이 같은 객체일 수 있으므로 고친 딕셔너리를 모아 두었다가 한 번에 쓴다.
    let mut edited: BTreeMap<ObjectId, Dictionary> = BTreeMap::new();
    let take = |id: ObjectId, edited: &mut BTreeMap<ObjectId, Dictionary>| -> Option<Dictionary> {
        edited
            .remove(&id)
            .or_else(|| src.get_dictionary(id).ok().cloned())
    };
    let mut any = false;
    for f in fields {
        let Some(v) = current.get(&f.id) else {
            continue;
        };
        if *v == f.value || !value_fits(f, v) {
            continue;
        }
        any = true;
        let Some(mut fd) = take(f.obj, &mut edited) else {
            continue;
        };
        match v {
            FormValue::Text(s) => fd.set("V", crate::pdf::text_string(s)),
            FormValue::State(s) => fd.set("V", Object::Name(s.as_bytes().to_vec())),
            FormValue::Choice(list) => {
                match list.as_slice() {
                    [] => {
                        fd.remove(b"V");
                    }
                    [one] => fd.set("V", crate::pdf::text_string(one)),
                    many => fd.set(
                        "V",
                        Object::Array(many.iter().map(|s| crate::pdf::text_string(s)).collect()),
                    ),
                }
                if let FieldKind::List { .. } = f.kind {
                    let idx: Vec<Object> = f
                        .options
                        .iter()
                        .enumerate()
                        .filter(|(_, o)| list.contains(&o.value))
                        .map(|(i, _)| Object::Integer(i as i64))
                        .collect();
                    fd.set("I", Object::Array(idx));
                } else {
                    fd.remove(b"I");
                }
            }
        }
        // 사본에도 같은 값(`/V`, `/I`)
        for &t in &f.twins {
            let Some(mut td) = take(t, &mut edited) else {
                continue;
            };
            for key in [&b"V"[..], b"I"] {
                match fd.get(key) {
                    Ok(o) => td.set(key, o.clone()),
                    Err(_) => {
                        td.remove(key);
                    }
                }
            }
            edited.insert(t, td);
        }
        edited.insert(f.obj, fd);

        for w in &f.widgets {
            let Some(mut wd) = take(w.obj, &mut edited) else {
                continue;
            };
            match (&f.kind, v) {
                (FieldKind::Checkbox | FieldKind::Radio, FormValue::State(s)) => {
                    let on = w.on.as_deref() == Some(s.as_str());
                    wd.set(
                        "AS",
                        Object::Name(if on {
                            s.as_bytes().to_vec()
                        } else {
                            OFF.into()
                        }),
                    );
                    if !has_state_appearance(src, &wd, w.on.as_deref().unwrap_or("Yes")) {
                        let ap = toggle_appearance(dst, f, w);
                        wd.set("AP", ap);
                    }
                }
                _ => {
                    let dr = widget_dr(src, &wd, acro_dr.as_ref());
                    let id =
                        text_appearance(src, dst, f, w, &wd, v, dr.as_ref(), book, korean_font);
                    wd.set(
                        "AP",
                        Object::Dictionary(Dictionary::from_iter([("N", Object::Reference(id))])),
                    );
                }
            }
            edited.insert(w.obj, wd);
        }
    }
    for (id, d) in edited {
        dst.set_object(id, d);
    }
    any
}

fn has_state_appearance(doc: &Document, wd: &Dictionary, on: &str) -> bool {
    get(doc, wd, b"AP")
        .and_then(|o| o.as_dict().ok())
        .and_then(|ap| get(doc, ap, b"N"))
        .and_then(|o| o.as_dict().ok())
        .is_some_and(|states| states.has(on.as_bytes()))
}

/// 위젯 크기와 회전(`/MK /R`)에 맞춘 외관 틀: (폭, 높이, /Matrix).
fn frame(w: &Widget) -> (f32, f32, Option<Object>) {
    let (rw, rh) = (w.rect.width(), w.rect.height());
    let m = |v: [i64; 6]| {
        Some(Object::Array(
            v.iter().map(|&x| Object::Integer(x)).collect(),
        ))
    };
    match w.rotate {
        90 => (rh, rw, m([0, 1, -1, 0, 0, 0])),
        180 => (rw, rh, m([-1, 0, 0, -1, 0, 0])),
        270 => (rh, rw, m([0, -1, 1, 0, 0, 0])),
        _ => (rw, rh, None),
    }
}

fn form_xobject(
    dst: &mut Document,
    w: f32,
    h: f32,
    matrix: Option<Object>,
    resources: Dictionary,
    content: String,
) -> ObjectId {
    let mut dict = Dictionary::from_iter([
        ("Type", Object::Name(b"XObject".to_vec())),
        ("Subtype", Object::Name(b"Form".to_vec())),
        (
            "BBox",
            Object::Array(vec![0.into(), 0.into(), Object::Real(w), Object::Real(h)]),
        ),
        ("Resources", Object::Dictionary(resources)),
    ]);
    if let Some(m) = matrix {
        dict.set("Matrix", m);
    }
    dst.add_object(Stream::new(dict, content.into_bytes()))
}

/// 위젯의 배경(`/MK /BG`)과 테두리(`/MK /BC`).
fn decoration(src: &Document, wd: &Dictionary, w: f32, h: f32) -> String {
    let mut c = String::new();
    let Some(mk) = get(src, wd, b"MK").and_then(|o| o.as_dict().ok()) else {
        return c;
    };
    let color = |key: &[u8]| -> Option<String> {
        let v: Vec<f32> = match get(src, mk, key)? {
            Object::Array(a) => a
                .iter()
                .filter_map(|o| match o {
                    Object::Integer(i) => Some(*i as f32),
                    Object::Real(r) => Some(*r),
                    _ => None,
                })
                .collect(),
            _ => return None,
        };
        match v.len() {
            1 => Some(format!("{} g", n(v[0]))),
            3 => Some(format!("{} {} {} rg", n(v[0]), n(v[1]), n(v[2]))),
            4 => Some(format!("{} {} {} {} k", n(v[0]), n(v[1]), n(v[2]), n(v[3]))),
            _ => None,
        }
    };
    if let Some(bg) = color(b"BG") {
        let _ = writeln!(c, "q {bg} 0 0 {} {} re f Q", n(w), n(h));
    }
    if let Some(bc) = color(b"BC") {
        let stroke = bc
            .replace(" rg", " RG")
            .replace(" g", " G")
            .replace(" k", " K");
        let _ = writeln!(
            c,
            "q {stroke} 1 w 0.5 0.5 {} {} re S Q",
            n(w - 1.0),
            n(h - 1.0)
        );
    }
    c
}

/// 체크·라디오 위젯에 외관이 없을 때 만드는 켜짐/꺼짐 외관.
fn toggle_appearance(dst: &mut Document, f: &Field, w: &Widget) -> Object {
    let (bw, bh, matrix) = frame(w);
    let on_name = w.on.clone().unwrap_or_else(|| "Yes".into());
    let s = bw.min(bh);
    let (cx, cy) = (bw / 2.0, bh / 2.0);
    let on = if matches!(f.kind, FieldKind::Radio) {
        // 가운데 점(베지어 원)
        let r = s * 0.25;
        let k = r * 0.5523;
        format!(
            "q 0 g {} {} m {} {} {} {} {} {} c {} {} {} {} {} {} c {} {} {} {} {} {} c {} {} {} {} {} {} c f Q\n",
            n(cx + r),
            n(cy),
            n(cx + r),
            n(cy + k),
            n(cx + k),
            n(cy + r),
            n(cx),
            n(cy + r),
            n(cx - k),
            n(cy + r),
            n(cx - r),
            n(cy + k),
            n(cx - r),
            n(cy),
            n(cx - r),
            n(cy - k),
            n(cx - k),
            n(cy - r),
            n(cx),
            n(cy - r),
            n(cx + k),
            n(cy - r),
            n(cx + r),
            n(cy - k),
            n(cx + r),
            n(cy),
        )
    } else {
        format!(
            "q 0 g {} w 1 J 1 j {} {} m {} {} l {} {} l S Q\n",
            n(s * 0.12),
            n(cx - s * 0.3),
            n(cy),
            n(cx - s * 0.08),
            n(cy - s * 0.25),
            n(cx + s * 0.32),
            n(cy + s * 0.28),
        )
    };
    let on_id = form_xobject(dst, bw, bh, matrix.clone(), Dictionary::new(), on);
    let off_id = form_xobject(dst, bw, bh, matrix, Dictionary::new(), String::new());
    Object::Dictionary(Dictionary::from_iter([(
        "N",
        Object::Dictionary(Dictionary::from_iter([
            (on_name.as_str(), Object::Reference(on_id)),
            (OFF, Object::Reference(off_id)),
        ])),
    )]))
}

fn width_of(s: &str, size: f32) -> f32 {
    s.chars().map(char_width_em).sum::<f32>() * size
}

const PAD: f32 = 2.0;

/// 위젯에 그릴 원래 줄들(비밀번호는 `*`, 콤보는 표시 이름, 목록은 모든 항목).
fn raw_lines(f: &Field, v: &FormValue) -> Vec<String> {
    let label = |val: &str| {
        f.options
            .iter()
            .find(|o| o.value == val)
            .map_or_else(|| val.to_owned(), |o| o.label.clone())
    };
    match (&f.kind, v) {
        (FieldKind::Text { password: true, .. }, FormValue::Text(s)) => {
            vec!["*".repeat(s.chars().count())]
        }
        (FieldKind::Text { .. }, FormValue::Text(s)) => {
            vec![s.replace("\r\n", "\n").replace('\r', "\n")]
        }
        (FieldKind::Combo { .. }, FormValue::Choice(l)) => {
            vec![l.first().map(|s| label(s)).unwrap_or_default()]
        }
        (FieldKind::List { .. }, _) => f.options.iter().map(|o| o.label.clone()).collect(),
        _ => Vec::new(),
    }
}

/// `/DA` 글꼴이 `/DR`에 있는 단순 글꼴이면 (이름, 객체).
fn da_font(src: &Document, f: &Field, dr: Option<&Dictionary>) -> Option<(String, Object)> {
    let name = f.style.font.as_ref()?;
    let fonts = dr
        .and_then(|d| get(src, d, b"Font"))
        .and_then(|o| o.as_dict().ok())?;
    let obj = fonts.get(name.as_bytes()).ok()?.clone();
    let fd = dict_of(src, &obj)?;
    let simple = fd
        .get(b"Subtype")
        .and_then(Object::as_name)
        .is_ok_and(|s| s == b"Type1" || s == b"TrueType");
    simple.then(|| (name.clone(), obj))
}

/// 위젯이 쓰는 `/DR`(위젯 것, 없으면 양식 것).
fn widget_dr(src: &Document, wd: &Dictionary, acro_dr: Option<&Dictionary>) -> Option<Dictionary> {
    get(src, wd, b"DR")
        .and_then(|o| o.as_dict().ok())
        .cloned()
        .or_else(|| acro_dr.cloned())
}

fn acro_dr(src: &Document) -> Option<Dictionary> {
    src.catalog()
        .ok()
        .and_then(|c| get(src, c, b"AcroForm"))
        .and_then(|o| o.as_dict().ok())
        .and_then(|a| get(src, a, b"DR"))
        .and_then(|o| o.as_dict().ok())
        .cloned()
}

fn is_multiline(f: &Field) -> bool {
    matches!(
        f.kind,
        FieldKind::Text {
            multiline: true,
            ..
        } | FieldKind::List { .. }
    )
}

/// 글자 크기와 줄 위치. `measure`·`wrap`은 쓰는 글꼴의 폭 계산(추정 또는 실제).
fn layout(
    f: &Field,
    w: &Widget,
    lines: &[String],
    measure: &dyn Fn(&str, f32) -> f32,
    wrap: &dyn Fn(&str, f32, f32) -> Vec<String>,
) -> (f32, Vec<TextLine>) {
    let (bw, bh, _) = frame(w);
    let all: String = lines.concat();
    let multiline = is_multiline(f);
    let mut size = f.style.size;
    if size <= 0.0 {
        size = if multiline {
            12.0
        } else {
            ((bh - PAD * 2.0) / 1.15).min(12.0)
        };
        if !multiline {
            let tw = measure(&all, 1.0);
            if tw > 0.0 {
                size = size.min((bw - PAD * 2.0) / tw);
            }
        }
        size = size.max(4.0);
    }
    let leading = size * 1.15;
    let x_for = |s: &str| match f.style.align {
        1 => (bw - measure(s, size)) / 2.0,
        2 => bw - PAD - measure(s, size),
        _ => PAD,
    };
    let mut out = Vec::new();
    match &f.kind {
        FieldKind::Text {
            comb: true,
            max_len: Some(m),
            ..
        } => {
            let cell = bw / *m as f32;
            let y = (bh - size * 0.7) / 2.0;
            for (i, ch) in lines
                .first()
                .map(String::as_str)
                .unwrap_or("")
                .chars()
                .enumerate()
            {
                let s = ch.to_string();
                let x = cell * i as f32 + (cell - measure(&s, size)) / 2.0;
                out.push(TextLine { x, y, text: s });
            }
        }
        _ if multiline => {
            let wrapped: Vec<String> = if matches!(f.kind, FieldKind::List { .. }) {
                lines.to_vec()
            } else {
                wrap(&all, size, bw - PAD * 2.0)
            };
            for (i, line) in wrapped.into_iter().enumerate() {
                let y = bh - PAD - size * 0.88 - leading * i as f32;
                if y < -size {
                    break;
                }
                out.push(TextLine {
                    x: x_for(&line),
                    y,
                    text: line,
                });
            }
        }
        _ => {
            let line = lines.first().cloned().unwrap_or_default();
            out.push(TextLine {
                x: x_for(&line),
                y: (bh - size * 0.7) / 2.0,
                text: line,
            });
        }
    }
    (size, out)
}

fn real_measure(s: &str, size: f32) -> f32 {
    textout::measure(s, size)
}

fn real_wrap(s: &str, size: f32, width: f32) -> Vec<String> {
    textout::wrap(s, size, width)
}

fn est_wrap(s: &str, size: f32, width: f32) -> Vec<String> {
    wrap_lines(s, width, size)
}

/// 바뀐 필드 가운데 내장 글꼴로 쓸 것의 글리프를 모은다([`write_changes`] 전에).
pub(crate) fn prepare_fonts(
    src: &Document,
    fields: &[Field],
    current: &FormValues,
    book: &mut FontBook,
) {
    let acro = acro_dr(src);
    for f in fields {
        let Some(v) = current.get(&f.id) else {
            continue;
        };
        if *v == f.value || !value_fits(f, v) {
            continue;
        }
        if !matches!(
            f.kind,
            FieldKind::Text { .. } | FieldKind::Combo { .. } | FieldKind::List { .. }
        ) {
            continue;
        }
        let lines = raw_lines(f, v);
        for w in &f.widgets {
            let Ok(wd) = src.get_dictionary(w.obj) else {
                continue;
            };
            let dr = widget_dr(src, wd, acro.as_ref());
            if da_font(src, f, dr.as_ref()).is_some() && printable_ascii(&lines.concat()) {
                continue; // 문서의 기본 글꼴로 쓴다
            }
            let (size, items) = layout(f, w, &lines, &real_measure, &real_wrap);
            textout::prepare(
                &TextBlock {
                    size,
                    color: f.style.color,
                    lines: items,
                },
                book,
            );
        }
    }
}

/// 텍스트·콤보·목록 위젯의 외관.
#[allow(clippy::too_many_arguments)]
fn text_appearance(
    src: &Document,
    dst: &mut Document,
    f: &Field,
    w: &Widget,
    wd: &Dictionary,
    v: &FormValue,
    dr: Option<&Dictionary>,
    book: &FontBook,
    korean_font: &mut dyn FnMut(&mut Document) -> ObjectId,
) -> ObjectId {
    let (bw, bh, matrix) = frame(w);
    let lines = raw_lines(f, v);
    // 글꼴: 출력 가능 ASCII이고 `/DA` 글꼴이 있으면 그것, 아니면 내장 시스템 글꼴(한국어 등)
    let ascii_font = da_font(src, f, dr).filter(|_| printable_ascii(&lines.concat()));
    let (size, items) = match &ascii_font {
        Some(_) => layout(f, w, &lines, &width_of, &est_wrap),
        None => layout(f, w, &lines, &real_measure, &real_wrap),
    };
    let c = f.style.color;
    let mut content = decoration(src, wd, bw, bh);
    content.push_str("/Tx BMC\nq\n");
    let _ = writeln!(
        content,
        "{} {} {} {} re W n",
        n(1.0),
        n(1.0),
        n(bw - 2.0),
        n(bh - 2.0)
    );
    if let (FieldKind::List { .. }, FormValue::Choice(sel)) = (&f.kind, v) {
        // 고른 항목 바탕
        let leading = size * 1.15;
        for (i, o) in f.options.iter().enumerate() {
            if sel.contains(&o.value) {
                let y = bh - PAD - leading * (i as f32 + 1.0);
                let _ = writeln!(
                    content,
                    "0.6 0.75 0.88 rg 1 {} {} {} re f",
                    n(y),
                    n(bw - 2.0),
                    n(leading)
                );
            }
        }
    }
    let fonts: Vec<(String, Object)> = match ascii_font {
        Some((font_name, font_obj)) => {
            let _ = writeln!(
                content,
                "BT\n/{font_name} {} Tf\n{} {} {} rg",
                n(size),
                n(c.r),
                n(c.g),
                n(c.b)
            );
            for l in &items {
                let _ = writeln!(
                    content,
                    "1 0 0 1 {} {} Tm {} Tj",
                    n(l.x),
                    n(l.y),
                    literal(&l.text)
                );
            }
            content.push_str("ET\n");
            vec![(font_name, font_obj)]
        }
        None => {
            let block = TextBlock {
                size,
                color: c,
                lines: items,
            };
            let (ops, used) = textout::emit(&block, book, dst, korean_font);
            content.push_str(&ops);
            used.into_iter()
                .map(|(k, id)| (k, Object::Reference(id)))
                .collect()
        }
    };
    content.push_str("Q\nEMC\n");

    let resources = Dictionary::from_iter([(
        "Font",
        Object::Dictionary(Dictionary::from_iter(
            fonts.iter().map(|(k, v)| (k.as_str(), v.clone())),
        )),
    )]);
    form_xobject(dst, bw, bh, matrix, resources, content)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_default_appearance() {
        let (f, s, c) = parse_da(b"/Helv 10 Tf 0 0 1 rg");
        assert_eq!(f.as_deref(), Some("Helv"));
        assert_eq!(s, 10.0);
        assert_eq!(
            c,
            Rgb {
                r: 0.0,
                g: 0.0,
                b: 1.0
            }
        );
        let (f, s, c) = parse_da(b"0.5 g /F1 0 Tf");
        assert_eq!(f.as_deref(), Some("F1"));
        assert_eq!(s, 0.0);
        assert_eq!(c.r, 0.5);
    }

    #[test]
    fn literal_escapes() {
        assert_eq!(literal(r"a(b)\c"), r"(a\(b\)\\c)");
    }
}
