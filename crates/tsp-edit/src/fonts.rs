//! 시스템 글꼴 찾기·고르기, 글자 폭 재기, 줄 나누기, 서브셋 임베드.
//!
//! - 원래 글꼴 이름과 같은 시스템 글꼴이 있으면 그것을, 없으면 세리프·산세리프·고정폭 계열 기본 글꼴을 쓴다.
//! - 그 글꼴에 없는 글자(예: 한글)는 글자마다 대체 글꼴(애플 SD 산돌고딕 Neo / 애플명조)로 그린다.
//! - 문서에는 쓴 글리프만 서브셋으로 넣는다(CID 글꼴, Identity-H, ToUnicode 포함).
//!   OS/2 fsType이 Restricted인 글꼴은 고르지 않는다.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use lopdf::{Dictionary, Document, Object, ObjectId, Stream, StringFormat};

use crate::model::FontStyle;

/// 글꼴 파일 안의 글꼴 하나(.ttc는 여러 개).
#[derive(Debug, Clone)]
pub struct FaceInfo {
    pub path: PathBuf,
    pub index: u32,
    pub family: String,
    pub postscript: String,
    pub bold: bool,
    pub italic: bool,
    pub monospace: bool,
    /// OS/2 fsType: 문서에 넣어도 되는지(Restricted가 아니면 된다).
    pub embeddable: bool,
    /// CFF(OpenType PostScript) 윤곽인지. 아니면 TrueType.
    pub cff: bool,
}

/// 글꼴을 가리키는 키(파일 경로, 번호).
pub type FaceKey = (PathBuf, u32);

impl FaceInfo {
    pub fn key(&self) -> FaceKey {
        (self.path.clone(), self.index)
    }
}

const DIRS: [&str; 4] = [
    "/System/Library/Fonts",
    "/System/Library/Fonts/Supplemental",
    "/Library/Fonts",
    "~/Library/Fonts",
];

fn name_of(face: &ttf_parser::Face<'_>, id: u16) -> Option<String> {
    let names = face.names();
    names
        .into_iter()
        .filter(|n| n.name_id == id && n.is_unicode())
        .find_map(|n| n.to_string())
        .or_else(|| {
            // Mac Roman 이름(애플 글꼴): ASCII 범위만 쓰므로 그대로 읽는다.
            names
                .into_iter()
                .filter(|n| n.name_id == id && n.platform_id == ttf_parser::PlatformId::Macintosh)
                .map(|n| n.name.iter().map(|&b| b as char).collect::<String>())
                .find(|s| !s.is_empty())
        })
}

/// 글꼴 파일을 메모리 매핑한다. 이름 표처럼 필요한 부분만 디스크에서 읽히고,
/// 파일 페이지는 앱 메모리 사용량(physical footprint)에 거의 잡히지 않는다.
fn map_file(path: &Path) -> Option<memmap2::Mmap> {
    let file = std::fs::File::open(path).ok()?;
    // SAFETY: 시스템·사용자 글꼴 파일은 앱이 도는 동안 바뀌지 않는다고 본다(fontdb 등과 같은 가정).
    // 누가 파일을 줄이면 접근 시 SIGBUS가 날 수 있다.
    unsafe { memmap2::Mmap::map(&file) }.ok()
}

fn scan_file(path: &Path, out: &mut Vec<FaceInfo>) {
    let Some(data) = map_file(path) else {
        return;
    };
    let count = ttf_parser::fonts_in_collection(&data).unwrap_or(1);
    for index in 0..count {
        let Ok(face) = ttf_parser::Face::parse(&data, index) else {
            continue;
        };
        let Some(family) = name_of(&face, ttf_parser::name_id::TYPOGRAPHIC_FAMILY)
            .or_else(|| name_of(&face, ttf_parser::name_id::FAMILY))
        else {
            continue;
        };
        let embeddable = !matches!(
            face.permissions(),
            Some(ttf_parser::Permissions::Restricted)
        );
        out.push(FaceInfo {
            path: path.to_path_buf(),
            index,
            family,
            postscript: name_of(&face, ttf_parser::name_id::POST_SCRIPT_NAME).unwrap_or_default(),
            bold: face.is_bold(),
            italic: face.is_italic(),
            monospace: face.is_monospaced(),
            embeddable,
            cff: face.tables().cff.is_some(),
        });
    }
}

/// 설치된 글꼴 목록(처음 한 번만 읽는다).
pub fn system_fonts() -> &'static [FaceInfo] {
    static FONTS: OnceLock<Vec<FaceInfo>> = OnceLock::new();
    FONTS.get_or_init(|| {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_default();
        let mut out = Vec::new();
        for d in DIRS {
            let dir = match d.strip_prefix("~/") {
                Some(rest) => home.join(rest),
                None => PathBuf::from(d),
            };
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            let mut files: Vec<PathBuf> =
                entries.filter_map(|e| e.ok().map(|e| e.path())).collect();
            files.sort();
            for f in files {
                let ext = f
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                if matches!(ext.as_str(), "ttf" | "otf" | "ttc") {
                    scan_file(&f, &mut out);
                }
            }
        }
        out.retain(|f| f.embeddable);
        out
    })
}

/// 글꼴 파일 데이터(경로별로 한 번만 매핑한다).
fn font_data(path: &Path) -> Option<Arc<memmap2::Mmap>> {
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, Arc<memmap2::Mmap>>>> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    if let Some(d) = cache.lock().expect("poisoned").get(path) {
        return Some(Arc::clone(d));
    }
    let d = Arc::new(map_file(path)?);
    cache
        .lock()
        .expect("poisoned")
        .insert(path.to_path_buf(), Arc::clone(&d));
    Some(d)
}

/// 이름 비교용: 영숫자만 소문자로.
fn norm(s: &str) -> String {
    s.chars()
        .filter(char::is_ascii_alphanumeric)
        .flat_map(char::to_lowercase)
        .collect()
}

/// 서브셋 접두어(`ABCDEF+`)를 뗀 이름.
pub fn base_name(name: &str) -> &str {
    match name.split_once('+') {
        Some((tag, rest)) if tag.len() == 6 && tag.bytes().all(|b| b.is_ascii_uppercase()) => rest,
        _ => name,
    }
}

fn find_family<'a>(family: &str, bold: bool, italic: bool) -> Option<&'a FaceInfo> {
    let fonts = system_fonts();
    let fam = norm(family);
    let cands: Vec<&FaceInfo> = fonts.iter().filter(|f| norm(&f.family) == fam).collect();
    // 굵기·기울임이 같은 것 → 굵기만 같은 것 → 아무것
    cands
        .iter()
        .find(|f| f.bold == bold && f.italic == italic)
        .or_else(|| cands.iter().find(|f| f.bold == bold && !f.italic))
        .or_else(|| cands.iter().find(|f| !f.bold && !f.italic))
        .or(cands.first())
        .copied()
}

/// 원래 글꼴 특징에 맞는 시스템 글꼴(라틴 문자용 1순위).
pub fn pick(style: &FontStyle) -> &'static FaceInfo {
    let fonts = system_fonts();
    let base = norm(base_name(&style.name));
    if !base.is_empty() {
        // 1) PostScript 이름이 같은 것(예: TimesNewRomanPS-BoldMT, AppleSDGothicNeo-Medium)
        if let Some(f) = fonts
            .iter()
            .find(|f| !f.postscript.is_empty() && norm(&f.postscript) == base)
        {
            return f;
        }
        // 2) 이름이 계열 이름으로 시작하는 것(가장 긴 계열 이름 우선)
        let mut by_family: Vec<&FaceInfo> = fonts
            .iter()
            .filter(|f| {
                let fam = norm(&f.family);
                fam.len() >= 4 && base.starts_with(&fam)
            })
            .collect();
        by_family.sort_by_key(|f| std::cmp::Reverse(norm(&f.family).len()));
        if let Some(fam) = by_family.first()
            && let Some(f) = find_family(&fam.family, style.bold, style.italic)
        {
            return f;
        }
    }
    // 3) 계열 기본값
    let family_order: &[&str] = if style.mono || base.contains("courier") || base.contains("mono") {
        &["Courier New", "Courier", "Menlo"]
    } else if style.serif
        || base.contains("times")
        || base.contains("serif")
        || base.contains("myungjo")
    {
        &["Times New Roman", "Times", "Georgia"]
    } else {
        &["Helvetica", "Arial", "Apple SD Gothic Neo"]
    };
    family_order
        .iter()
        .find_map(|fam| find_family(fam, style.bold, style.italic))
        .or_else(|| fonts.first())
        .expect("시스템 글꼴이 하나도 없음")
}

/// `pick`한 글꼴에 없는 글자를 그릴 대체 글꼴.
pub fn fallback(c: char, style: &FontStyle) -> Option<&'static FaceInfo> {
    let hangul_or_cjk = matches!(c as u32,
        0x1100..=0x11FF | 0x3000..=0x303F | 0x3130..=0x318F | 0x4E00..=0x9FFF | 0xAC00..=0xD7AF | 0xFF00..=0xFFEF);
    let serif = style.serif || norm(base_name(&style.name)).contains("myungjo");
    let order: Vec<(&str, bool)> = if hangul_or_cjk && serif {
        vec![("AppleMyungjo", false), ("Apple SD Gothic Neo", style.bold)]
    } else {
        vec![
            ("Apple SD Gothic Neo", style.bold),
            ("Arial Unicode MS", false),
            ("Arial Unicode", false),
        ]
    };
    order
        .into_iter()
        .filter_map(|(fam, bold)| find_family(fam, bold, false))
        .find(|f| covers(f, c))
}

fn covers(f: &FaceInfo, c: char) -> bool {
    with_face(f, |face| face.glyph_index(c).is_some()).unwrap_or(false)
}

/// 글꼴을 열어 `f`를 부른다.
pub fn with_face<T>(f: &FaceInfo, run: impl FnOnce(&ttf_parser::Face<'_>) -> T) -> Option<T> {
    let data = font_data(&f.path)?;
    let face = ttf_parser::Face::parse(&data, f.index).ok()?;
    Some(run(&face))
}

/// 같은 글꼴로 이어지는 글자 묶음.
#[derive(Debug, Clone)]
pub struct Run {
    pub face: &'static FaceInfo,
    /// (원래 글리프 번호, 글자, 전진 폭 — 글자 크기 1 기준)
    pub glyphs: Vec<(u16, char, f32)>,
    /// 각 글리프 뒤 커닝(글자 크기 1 기준, 음수 = 좁힘). `glyphs`와 길이가 같다.
    pub kerns: Vec<f32>,
}

impl Run {
    pub fn width(&self, size: f32) -> f32 {
        (self.glyphs.iter().map(|g| g.2).sum::<f32>() + self.kerns.iter().sum::<f32>()) * size
    }
}

/// 글리프 쌍 커닝(글꼴 단위). OpenType `GPOS`의 `kern` 기능이 있으면 그것을, 없으면 옛 `kern` 표를 쓴다.
fn pair_kern(f: &ttf_parser::Face<'_>, left: u16, right: u16) -> i16 {
    let (l, r) = (ttf_parser::GlyphId(left), ttf_parser::GlyphId(right));
    if let Some(v) = gpos_kern(f, l, r) {
        return v;
    }
    let Some(kern) = f.tables().kern else {
        return 0;
    };
    kern.subtables
        .into_iter()
        .filter(|t| t.horizontal && !t.variable && !t.has_cross_stream && !t.has_state_machine)
        .find_map(|t| t.glyphs_kerning(l, r))
        .unwrap_or(0)
}

/// `GPOS` `kern` 기능의 쌍 위치 조정(첫 글리프 전진 폭 변화). 해당 기능이 없으면 `None`.
fn gpos_kern(
    f: &ttf_parser::Face<'_>,
    l: ttf_parser::GlyphId,
    r: ttf_parser::GlyphId,
) -> Option<i16> {
    use ttf_parser::gpos::{PairAdjustment, PositioningSubtable};
    let gpos = f.tables().gpos?;
    let tag = ttf_parser::Tag::from_bytes(b"kern");
    let mut has_feature = false;
    let mut seen = Vec::new();
    for i in 0..gpos.features.len() {
        let Some(feature) = gpos.features.get(i) else {
            continue;
        };
        if feature.tag != tag {
            continue;
        }
        has_feature = true;
        for li in feature.lookup_indices {
            // 언어마다 같은 조회표를 가리키는 경우가 많다.
            if seen.contains(&li) {
                continue;
            }
            seen.push(li);
            let Some(lookup) = gpos.lookups.get(li) else {
                continue;
            };
            for st in lookup.subtables.into_iter::<PositioningSubtable<'_>>() {
                let PositioningSubtable::Pair(pair) = st else {
                    continue;
                };
                let value = match pair {
                    PairAdjustment::Format1 { coverage, sets } => coverage
                        .get(l)
                        .and_then(|i| sets.get(i))
                        .and_then(|set| set.get(r)),
                    PairAdjustment::Format2 {
                        coverage,
                        classes,
                        matrix,
                    } => {
                        if !coverage.contains(l) {
                            continue;
                        }
                        matrix.get((classes.0.get(l), classes.1.get(r)))
                    }
                };
                if let Some((first, _)) = value {
                    return Some(first.x_advance);
                }
            }
        }
    }
    has_feature.then_some(0)
}

/// 글자마다 글꼴을 골라 묶음으로 나눈다. 그릴 수 없는 글자는 빠진다(제어 문자 등).
pub fn shape(text: &str, style: &FontStyle) -> Vec<Run> {
    let primary = pick(style);
    let mut runs: Vec<Run> = Vec::new();
    for c in text.chars().filter(|c| !c.is_control()) {
        let face = if covers(primary, c) {
            Some(primary)
        } else {
            fallback(c, style)
        };
        let Some(face) = face else { continue };
        let Some((gid, adv)) = with_face(face, |f| {
            let gid = f.glyph_index(c)?;
            let adv = f.glyph_hor_advance(gid).unwrap_or(0) as f32 / f.units_per_em() as f32;
            Some((gid.0, adv))
        })
        .flatten() else {
            continue;
        };
        match runs.last_mut() {
            Some(r) if std::ptr::eq(r.face, face) => {
                let prev = r.glyphs.last().map(|g| g.0).unwrap_or(0);
                let k = with_face(face, |f| {
                    pair_kern(f, prev, gid) as f32 / f.units_per_em() as f32
                })
                .unwrap_or(0.0);
                if let Some(last) = r.kerns.last_mut() {
                    *last = k;
                }
                r.glyphs.push((gid, c, adv));
                r.kerns.push(0.0);
            }
            _ => runs.push(Run {
                face,
                glyphs: vec![(gid, c, adv)],
                kerns: vec![0.0],
            }),
        }
    }
    runs
}

/// 텍스트 폭(pt).
pub fn measure(text: &str, style: &FontStyle, size: f32) -> f32 {
    shape(text, style).iter().map(|r| r.width(size)).sum()
}

/// `width`(pt) 안에서 줄을 나눈다. 띄어쓰기에서 나누고, 한 낱말이 폭보다 길면 글자 단위로 나눈다.
/// 줄바꿈 문자는 그대로 줄을 바꾼다.
pub fn wrap(text: &str, style: &FontStyle, size: f32, width: f32) -> Vec<String> {
    let fits = |s: &str| measure(s.trim_end(), style, size) <= width;
    let mut lines = Vec::new();
    for para in text.split('\n') {
        let mut line = String::new();
        for word in para.split_inclusive(' ') {
            let candidate = format!("{line}{word}");
            if line.is_empty() || fits(&candidate) {
                line = candidate;
            } else {
                lines.push(line.trim_end().to_string());
                line = word.to_string();
            }
            // 한 낱말이 폭보다 길면(줄 맨 앞에 와도) 글자 단위로 자른다.
            while !fits(&line) && line.trim_end().chars().count() > 1 {
                let mut cut = String::new();
                for c in line.chars() {
                    if !cut.is_empty() && !fits(&format!("{cut}{c}")) {
                        break;
                    }
                    cut.push(c);
                }
                lines.push(cut.trim_end().to_string());
                line = line[cut.len()..].to_string();
            }
        }
        lines.push(line.trim_end().to_string());
    }
    lines
}

/// 문서 하나에 넣을 글꼴들. 쓴 글리프를 모았다가 한 번에 서브셋으로 넣는다.
#[derive(Default)]
pub struct FontBook {
    used: BTreeMap<FaceKey, (&'static FaceInfo, BTreeMap<u16, char>)>,
    embedded: HashMap<FaceKey, (ObjectId, HashMap<u16, u16>)>,
}

impl FontBook {
    pub fn use_runs(&mut self, runs: &[Run]) {
        for r in runs {
            let entry = self
                .used
                .entry(r.face.key())
                .or_insert_with(|| (r.face, BTreeMap::new()));
            for &(gid, c, _) in &r.glyphs {
                entry.1.entry(gid).or_insert(c);
            }
        }
    }

    /// 모은 글꼴을 서브셋으로 문서에 넣는다.
    pub fn embed(&mut self, doc: &mut Document) -> Result<(), String> {
        for (key, (face, glyphs)) in &self.used {
            let data = font_data(&face.path).ok_or("글꼴 파일을 읽을 수 없음")?;
            let mut remapper = subsetter::GlyphRemapper::new();
            let mut map = HashMap::new();
            for &old in glyphs.keys() {
                map.insert(old, remapper.remap(old));
            }
            let subset = subsetter::subset(&data, face.index, &remapper)
                .map_err(|e| format!("서브셋 실패({}): {e:?}", face.family))?;
            let (upem, widths) = with_face(face, |f| {
                let upem = f.units_per_em() as f32;
                let w: Vec<(u16, f32)> = glyphs
                    .keys()
                    .map(|&g| {
                        let adv = f.glyph_hor_advance(ttf_parser::GlyphId(g)).unwrap_or(0) as f32;
                        (map[&g], adv * 1000.0 / upem)
                    })
                    .collect();
                (upem, w)
            })
            .ok_or("글꼴을 열 수 없음")?;
            let _ = upem;
            let id = write_cid_font(doc, face, &subset, &widths, glyphs, &map);
            self.embedded.insert(key.clone(), (id, map));
        }
        Ok(())
    }

    /// 넣은 글꼴의 객체 번호.
    pub fn font_id(&self, face: &FaceInfo) -> Option<ObjectId> {
        self.embedded.get(&face.key()).map(|e| e.0)
    }

    /// 묶음을 `TJ` 배열(2바이트 CID 문자열과 커닝 조정값)로.
    pub fn encode(&self, run: &Run) -> Object {
        let map = &self.embedded[&run.face.key()].1;
        let mut items = Vec::new();
        let mut bytes = Vec::with_capacity(run.glyphs.len() * 2);
        for (&(gid, ..), &k) in run.glyphs.iter().zip(&run.kerns) {
            bytes.extend_from_slice(&map[&gid].to_be_bytes());
            if k.abs() > 1e-6 {
                items.push(Object::String(
                    std::mem::take(&mut bytes),
                    StringFormat::Hexadecimal,
                ));
                // TJ 숫자는 1/1000 글자 크기 단위, 양수면 왼쪽(좁힘)으로 간다.
                items.push(Object::Real(-k * 1000.0));
            }
        }
        if !bytes.is_empty() {
            items.push(Object::String(bytes, StringFormat::Hexadecimal));
        }
        Object::Array(items)
    }
}

fn subset_tag(face: &FaceInfo, n: usize) -> String {
    // 서브셋 이름 접두어: 대문자 6자. 글꼴과 글리프 수로 정한다.
    let mut h: u32 = 2166136261;
    for b in face.postscript.bytes().chain(n.to_le_bytes()) {
        h = (h ^ b as u32).wrapping_mul(16777619);
    }
    (0..6)
        .map(|i| (b'A' + ((h >> (i * 5)) % 26) as u8) as char)
        .collect()
}

fn write_cid_font(
    doc: &mut Document,
    face: &FaceInfo,
    subset: &[u8],
    widths: &[(u16, f32)],
    glyphs: &BTreeMap<u16, char>,
    map: &HashMap<u16, u16>,
) -> ObjectId {
    let ps = if face.postscript.is_empty() {
        face.family.replace(' ', "")
    } else {
        face.postscript.clone()
    };
    let name = format!("{}+{}", subset_tag(face, glyphs.len()), ps);
    let (ascent, descent, cap, bbox, italic_angle) = with_face(face, |f| {
        let k = 1000.0 / f.units_per_em() as f32;
        let b = f.global_bounding_box();
        (
            f.ascender() as f32 * k,
            f.descender() as f32 * k,
            f.capital_height().unwrap_or(f.ascender()) as f32 * k,
            [b.x_min, b.y_min, b.x_max, b.y_max].map(|v| v as f32 * k),
            f.italic_angle(),
        )
    })
    .unwrap_or((800.0, -200.0, 700.0, [0.0, -200.0, 1000.0, 800.0], 0.0));

    let mut file = Stream::new(Dictionary::new(), subset.to_vec());
    if face.cff {
        file.dict.set("Subtype", Object::Name(b"OpenType".to_vec()));
    }
    let _ = file.compress();
    let file_id = doc.add_object(file);

    let mut flags = 4; // Symbolic(라틴 표준 문자 집합만 쓰지 않음)
    if face.monospace {
        flags |= 1;
    }
    if face.italic {
        flags |= 64;
    }
    let mut desc = Dictionary::new();
    desc.set("Type", Object::Name(b"FontDescriptor".to_vec()));
    desc.set("FontName", Object::Name(name.clone().into_bytes()));
    desc.set("Flags", flags);
    desc.set(
        "FontBBox",
        Object::Array(bbox.iter().map(|v| Object::Real(*v)).collect()),
    );
    desc.set("ItalicAngle", Object::Real(italic_angle));
    desc.set("Ascent", Object::Real(ascent));
    desc.set("Descent", Object::Real(descent));
    desc.set("CapHeight", Object::Real(cap));
    desc.set("StemV", 80);
    desc.set(
        if face.cff { "FontFile3" } else { "FontFile2" },
        Object::Reference(file_id),
    );
    let desc_id = doc.add_object(desc);

    // W: [cid [w]] 쌍
    let mut w = Vec::new();
    let mut sorted: Vec<_> = widths.to_vec();
    sorted.sort_by_key(|x| x.0);
    for (cid, width) in sorted {
        w.push(Object::Integer(cid as i64));
        w.push(Object::Array(vec![Object::Real(width.round())]));
    }
    let mut cid_font = Dictionary::new();
    cid_font.set("Type", Object::Name(b"Font".to_vec()));
    cid_font.set(
        "Subtype",
        Object::Name(if face.cff {
            b"CIDFontType0".to_vec()
        } else {
            b"CIDFontType2".to_vec()
        }),
    );
    cid_font.set("BaseFont", Object::Name(name.clone().into_bytes()));
    let mut sysinfo = Dictionary::new();
    sysinfo.set("Registry", Object::string_literal("Adobe"));
    sysinfo.set("Ordering", Object::string_literal("Identity"));
    sysinfo.set("Supplement", 0);
    cid_font.set("CIDSystemInfo", sysinfo);
    cid_font.set("FontDescriptor", Object::Reference(desc_id));
    cid_font.set("DW", 0);
    cid_font.set("W", Object::Array(w));
    if !face.cff {
        cid_font.set("CIDToGIDMap", Object::Name(b"Identity".to_vec()));
    }
    let cid_id = doc.add_object(cid_font);

    let to_unicode = Stream::new(Dictionary::new(), to_unicode_cmap(glyphs, map).into_bytes());
    let tu_id = doc.add_object(to_unicode);

    let mut font = Dictionary::new();
    font.set("Type", Object::Name(b"Font".to_vec()));
    font.set("Subtype", Object::Name(b"Type0".to_vec()));
    font.set("BaseFont", Object::Name(name.into_bytes()));
    font.set("Encoding", Object::Name(b"Identity-H".to_vec()));
    font.set(
        "DescendantFonts",
        Object::Array(vec![Object::Reference(cid_id)]),
    );
    font.set("ToUnicode", Object::Reference(tu_id));
    doc.add_object(font)
}

fn to_unicode_cmap(glyphs: &BTreeMap<u16, char>, map: &HashMap<u16, u16>) -> String {
    let mut pairs: Vec<(u16, char)> = glyphs.iter().map(|(g, c)| (map[g], *c)).collect();
    pairs.sort_by_key(|p| p.0);
    let mut s = String::from(
        "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n\
         /CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n\
         /CMapName /TSP-UCS def\n/CMapType 2 def\n\
         1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n",
    );
    for chunk in pairs.chunks(100) {
        s.push_str(&format!("{} beginbfchar\n", chunk.len()));
        for (cid, c) in chunk {
            let mut units = [0u16; 2];
            let hex: String = c
                .encode_utf16(&mut units)
                .iter()
                .map(|u| format!("{u:04X}"))
                .collect();
            s.push_str(&format!("<{cid:04X}> <{hex}>\n"));
        }
        s.push_str("endbfchar\n");
    }
    s.push_str("endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n");
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn style(name: &str) -> FontStyle {
        FontStyle {
            name: name.into(),
            ..Default::default()
        }
    }

    #[test]
    fn picks_matching_system_fonts() {
        assert_eq!(
            pick(&style("ABCDEF+TimesNewRomanPS-BoldMT")).postscript,
            "TimesNewRomanPS-BoldMT"
        );
        assert_eq!(pick(&style("ArialMT")).family, "Arial");
        assert_eq!(
            pick(&style("AAAAAC+AppleSDGothicNeo-Medium")).postscript,
            "AppleSDGothicNeo-Medium"
        );
        // 모르는 이름: 특징으로
        let mut s = style("Unknown-Serif");
        s.serif = true;
        assert!(pick(&s).family.contains("Times"), "{}", pick(&s).family);
        let mut m = style("Whatever");
        m.mono = true;
        assert!(pick(&m).monospace);
    }

    #[test]
    fn shapes_mixed_scripts_with_fallback() {
        let runs = shape("Hi 한글!", &style("ArialMT"));
        let faces: Vec<&str> = runs.iter().map(|r| r.face.family.as_str()).collect();
        assert_eq!(
            faces,
            vec!["Arial", "Apple SD Gothic Neo", "Arial"],
            "{runs:?}"
        );
        let w = measure("Hi", &style("ArialMT"), 10.0);
        assert!(w > 8.0 && w < 12.0, "{w}");
    }

    #[test]
    fn wraps_at_spaces_and_long_words() {
        let s = style("ArialMT");
        let lines = wrap(
            "aaa bbb ccc ddd",
            &s,
            10.0,
            measure("aaa bbb", &s, 10.0) + 0.1,
        );
        assert_eq!(lines, vec!["aaa bbb", "ccc ddd"]);
        let lines = wrap("abcdefghij", &s, 10.0, measure("abcd", &s, 10.0) + 0.1);
        assert_eq!(lines.concat(), "abcdefghij");
        assert!(lines.len() >= 2);
        assert_eq!(
            wrap("한 줄\n두 줄", &s, 10.0, 1000.0),
            vec!["한 줄", "두 줄"]
        );
        // 두 번째 이후 낱말도 폭보다 길면 자른다
        let w = measure("abcd", &s, 10.0) + 0.1;
        let lines = wrap("ab cdefghijkl", &s, 10.0, w);
        assert_eq!(lines.concat().replace(' ', ""), "abcdefghijkl");
        assert!(lines.iter().all(|l| measure(l, &s, 10.0) <= w), "{lines:?}");
    }
}
