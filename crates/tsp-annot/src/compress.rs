//! 파일 크기 줄이기(압축). 파일 전체를 다시 쓴다.
//!
//! 1. 이미지: 단계별 최대 크기로 줄이고 다시 압축한다. 원래 JPEG이거나 사진 같은 이미지는 JPEG로,
//!    도표·스크린샷 같은 이미지와 투명 마스크(SMask)는 무손실(Flate)로. 결과가 10% 이상 줄 때만 바꾼다.
//!    다루지 않는 형식(JBIG2·CCITT·JPX, CMYK·Indexed·Separation, 8비트가 아닌 것, /Decode·/Mask가 있는 것)은 그대로 둔다.
//! 2. 똑같은 스트림(병합한 문서에서 겹친 글꼴·이미지 등)을 하나로 합친다.
//! 3. 압축되지 않은 스트림을 Flate로 압축하고, 쓰지 않는 객체를 버린다.
//! 4. 객체 스트림·교차 참조 스트림으로 저장한다(암호가 있으면 같은 키로 다시 잠근다).

use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};

use lopdf::{Dictionary, Document, Object, ObjectId, SaveOptions, Stream};
use serde::{Deserialize, Serialize};

use crate::pdf::{Error, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CompressLevel {
    /// 화질 거의 그대로(인쇄용).
    Low,
    /// 화면·메일용.
    Medium,
    /// 가장 작게.
    High,
}

impl CompressLevel {
    /// 이미지 긴 변 최대 픽셀(A4 긴 변 약 11.7인치 기준 300·150·100dpi 안팎).
    fn max_px(self) -> u32 {
        match self {
            CompressLevel::Low => 3500,
            CompressLevel::Medium => 1800,
            CompressLevel::High => 1150,
        }
    }

    fn jpeg_quality(self) -> u8 {
        match self {
            CompressLevel::Low => 85,
            CompressLevel::Medium => 72,
            CompressLevel::High => 55,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CompressReport {
    pub original: u64,
    pub compressed: u64,
    /// 다시 압축한 이미지 수.
    pub images: u32,
    /// 합친 중복 스트림 수.
    pub duplicates: u32,
}

/// 풀어 볼 이미지 데이터 상한(바이트). 너무 큰 이미지는 건너뛴다.
const MAX_PIXELS_BYTES: usize = 400_000_000;

enum Pixels {
    Gray(image::GrayImage),
    Rgb(image::RgbImage),
}

fn name<'a>(d: &'a Dictionary, key: &[u8]) -> Option<&'a [u8]> {
    d.get(key).ok().and_then(|o| o.as_name().ok())
}

fn int(d: &Dictionary, key: &[u8]) -> Option<i64> {
    d.get(key).ok().and_then(|o| o.as_i64().ok())
}

/// 색 성분 수(DeviceGray·DeviceRGB·ICCBased N=1/3만).
fn components(doc: &Document, d: &Dictionary) -> Option<u8> {
    let cs = d.get(b"ColorSpace").ok()?;
    let cs = match cs {
        Object::Reference(r) => doc.get_object(*r).ok()?,
        o => o,
    };
    match cs {
        Object::Name(n) if n == b"DeviceGray" => Some(1),
        Object::Name(n) if n == b"DeviceRGB" => Some(3),
        Object::Array(a) if a.len() == 2 && a[0].as_name().ok() == Some(b"ICCBased") => {
            let icc = a[1]
                .as_reference()
                .ok()
                .and_then(|r| doc.get_object(r).ok())?;
            match icc.as_stream().ok()?.dict.get(b"N").ok()?.as_i64().ok()? {
                1 => Some(1),
                3 => Some(3),
                _ => None,
            }
        }
        _ => None,
    }
}

/// 사진처럼 색이 많은가(표본에서 서로 다른 색 수).
fn photo_like(p: &Pixels) -> bool {
    let mut seen = HashSet::new();
    match p {
        Pixels::Rgb(img) => {
            let step = (img.width() as usize * img.height() as usize / 20_000).max(1);
            for px in img.pixels().step_by(step) {
                seen.insert((px[0] >> 2, px[1] >> 2, px[2] >> 2));
                if seen.len() > 1500 {
                    return true;
                }
            }
        }
        Pixels::Gray(img) => {
            let step = (img.width() as usize * img.height() as usize / 20_000).max(1);
            for px in img.pixels().step_by(step) {
                seen.insert((px[0], 0, 0));
            }
            return seen.len() > 120;
        }
    }
    false
}

fn zlib(data: &[u8]) -> Option<Vec<u8>> {
    let mut s = Stream::new(Dictionary::new(), data.to_vec());
    s.compress().ok()?;
    Some(s.content)
}

/// 이미지 스트림을 다시 압축한 것(더 작아질 때만).
fn recompress(doc: &Document, s: &Stream, level: CompressLevel, lossless: bool) -> Option<Stream> {
    let d = &s.dict;
    if d.get(b"ImageMask")
        .and_then(|o| o.as_bool())
        .unwrap_or(false)
        || d.has(b"Decode")
        || matches!(d.get(b"Mask"), Ok(Object::Array(_)))
        || int(d, b"BitsPerComponent") != Some(8)
    {
        return None;
    }
    let (w, h) = (int(d, b"Width")? as u32, int(d, b"Height")? as u32);
    if w == 0 || h == 0 || (w as usize) * (h as usize) * 3 > MAX_PIXELS_BYTES {
        return None;
    }
    let comps = components(doc, d)?;
    let filters: Vec<Vec<u8>> = s.filters().ok()?.iter().map(|f| f.to_vec()).collect();
    let was_jpeg = filters.as_slice() == [b"DCTDecode".to_vec()];
    let pixels = if was_jpeg {
        let img = image::load_from_memory_with_format(&s.content, image::ImageFormat::Jpeg).ok()?;
        if img.width() != w || img.height() != h {
            return None;
        }
        match comps {
            1 => Pixels::Gray(img.to_luma8()),
            _ => Pixels::Rgb(img.to_rgb8()),
        }
    } else if filters.is_empty() || filters.as_slice() == [b"FlateDecode".to_vec()] {
        let raw = s.decompressed_content_with_limit(MAX_PIXELS_BYTES).ok()?;
        if raw.len() < (w * h * comps as u32) as usize {
            return None;
        }
        let raw = raw[..(w * h * comps as u32) as usize].to_vec();
        match comps {
            1 => Pixels::Gray(image::GrayImage::from_raw(w, h, raw)?),
            _ => Pixels::Rgb(image::RgbImage::from_raw(w, h, raw)?),
        }
    } else {
        return None; // JBIG2·CCITT·JPX·LZW 등
    };

    // 크기 줄이기
    let max = level.max_px();
    let (nw, nh) = if w.max(h) > max {
        let k = max as f32 / w.max(h) as f32;
        (
            ((w as f32 * k).round() as u32).max(1),
            ((h as f32 * k).round() as u32).max(1),
        )
    } else {
        (w, h)
    };
    let filter = image::imageops::FilterType::Triangle;
    let pixels = if (nw, nh) != (w, h) {
        match pixels {
            Pixels::Gray(i) => Pixels::Gray(image::imageops::resize(&i, nw, nh, filter)),
            Pixels::Rgb(i) => Pixels::Rgb(image::imageops::resize(&i, nw, nh, filter)),
        }
    } else {
        pixels
    };

    let to_jpeg = !lossless && (was_jpeg || (level != CompressLevel::Low && photo_like(&pixels)));
    let (content, filter_name) = if to_jpeg {
        let mut out = Vec::new();
        let mut enc =
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, level.jpeg_quality());
        match &pixels {
            Pixels::Gray(i) => enc.encode_image(i).ok()?,
            Pixels::Rgb(i) => enc.encode_image(i).ok()?,
        }
        (out, "DCTDecode")
    } else {
        let raw = match &pixels {
            Pixels::Gray(i) => i.as_raw().clone(),
            Pixels::Rgb(i) => i.as_raw().clone(),
        };
        (zlib(&raw)?, "FlateDecode")
    };
    if content.len() as f32 > s.content.len() as f32 * 0.9 {
        return None;
    }
    let mut nd = d.clone();
    nd.set("Width", nw as i64);
    nd.set("Height", nh as i64);
    nd.set("Filter", Object::Name(filter_name.as_bytes().to_vec()));
    nd.remove(b"DecodeParms");
    nd.remove(b"Length");
    Some(Stream::new(nd, content))
}

/// 스트림 비교용 해시(길이 항목 빼고).
fn stream_key(s: &Stream) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    let mut dict: Vec<(Vec<u8>, String)> = s
        .dict
        .iter()
        .filter(|(k, _)| k.as_slice() != b"Length")
        .map(|(k, v)| (k.clone(), format!("{v:?}")))
        .collect();
    dict.sort();
    dict.hash(&mut h);
    s.content.hash(&mut h);
    h.finish()
}

fn replace_refs(o: &mut Object, map: &HashMap<ObjectId, ObjectId>) {
    match o {
        Object::Reference(r) => {
            if let Some(n) = map.get(r) {
                *r = *n;
            }
        }
        Object::Array(a) => a.iter_mut().for_each(|x| replace_refs(x, map)),
        Object::Dictionary(d) => d.iter_mut().for_each(|(_, v)| replace_refs(v, map)),
        Object::Stream(s) => s.dict.iter_mut().for_each(|(_, v)| replace_refs(v, map)),
        _ => {}
    }
}

/// `bytes`(지금 `password`로 열리는 파일)를 줄인 새 파일과 결과.
pub fn compress(
    bytes: &[u8],
    password: Option<&str>,
    level: CompressLevel,
) -> Result<(Vec<u8>, CompressReport)> {
    let mut doc = crate::pdf::load_doc_pub(bytes, password)?;
    let old_state = doc.encryption_state.take();
    if let Ok(Object::Reference(id)) = doc.trailer.get(b"Encrypt").cloned() {
        doc.objects.remove(&id);
    }
    doc.trailer.remove(b"Encrypt");
    for k in [&b"Prev"[..], b"XRefStm"] {
        doc.trailer.remove(k);
    }
    let mut report = CompressReport {
        original: bytes.len() as u64,
        ..Default::default()
    };

    // 0) 썸네일·앱 전용 데이터(보통·높음)
    if level != CompressLevel::Low {
        for obj in doc.objects.values_mut() {
            if let Object::Dictionary(d) = obj
                && name(d, b"Type") == Some(b"Page")
            {
                d.remove(b"Thumb");
                d.remove(b"PieceInfo");
            }
        }
    }

    // 1) 이미지
    let masks: HashSet<ObjectId> = doc
        .objects
        .values()
        .filter_map(|o| o.as_stream().ok())
        .filter_map(|s| s.dict.get(b"SMask").ok()?.as_reference().ok())
        .collect();
    let images: Vec<ObjectId> = doc
        .objects
        .iter()
        .filter(|(_, o)| {
            o.as_stream()
                .is_ok_and(|s| name(&s.dict, b"Subtype") == Some(b"Image"))
        })
        .map(|(id, _)| *id)
        .collect();
    for id in images {
        let Ok(Object::Stream(s)) = doc.get_object(id) else {
            continue;
        };
        if let Some(new) = recompress(&doc, s, level, masks.contains(&id)) {
            doc.objects.insert(id, Object::Stream(new));
            report.images += 1;
        }
    }

    // 2) 중복 스트림 합치기
    let mut first: HashMap<u64, ObjectId> = HashMap::new();
    let mut map: HashMap<ObjectId, ObjectId> = HashMap::new();
    let mut ids: Vec<ObjectId> = doc.objects.keys().copied().collect();
    ids.sort();
    for id in ids {
        if let Ok(Object::Stream(s)) = doc.get_object(id) {
            let key = stream_key(s);
            match first.get(&key) {
                Some(&keep) => {
                    map.insert(id, keep);
                }
                None => {
                    first.insert(key, id);
                }
            }
        }
    }
    if !map.is_empty() {
        report.duplicates = map.len() as u32;
        for o in doc.objects.values_mut() {
            replace_refs(o, &map);
        }
        let mut trailer = Object::Dictionary(std::mem::take(&mut doc.trailer));
        replace_refs(&mut trailer, &map);
        if let Object::Dictionary(t) = trailer {
            doc.trailer = t;
        }
        for id in map.keys() {
            doc.objects.remove(id);
        }
    }

    // 3) 압축되지 않은 스트림 압축, 쓰지 않는 객체 버리기
    for o in doc.objects.values_mut() {
        if let Object::Stream(s) = o {
            let _ = s.compress();
        }
    }
    doc.prune_objects();

    // 4) 저장
    let mut out = Vec::with_capacity(bytes.len() / 2);
    if let Some(state) = &old_state {
        doc.encrypt(state)?;
    }
    let options = SaveOptions::builder()
        .use_object_streams(old_state.is_none())
        .use_xref_streams(true)
        .compression_level(9)
        .build();
    doc.save_with_options(&mut out, options)
        .map_err(lopdf::Error::from)
        .map_err(Error::from)?;
    report.compressed = out.len() as u64;
    // 줄지 않았으면 원본 그대로(다시 쓰기만으로 커질 수 있다).
    if out.len() >= bytes.len() {
        report.compressed = bytes.len() as u64;
        return Ok((bytes.to_vec(), report));
    }
    Ok((out, report))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AnnotFile, PageSlot, PageSource};

    fn corpus(name: &str) -> Vec<u8> {
        let p = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/corpus")
            .join(name);
        std::fs::read(p).unwrap()
    }

    fn image_widths(bytes: &[u8], pw: Option<&str>) -> Vec<i64> {
        let doc = crate::pdf::load_doc_pub(bytes, pw).unwrap();
        doc.objects
            .values()
            .filter_map(|o| o.as_stream().ok())
            .filter(|s| name(&s.dict, b"Subtype") == Some(b"Image"))
            .filter_map(|s| int(&s.dict, b"Width"))
            .collect()
    }

    #[test]
    fn scanned_jpeg_is_downsampled() {
        let src = corpus("scan-ko-en.pdf");
        assert_eq!(image_widths(&src, None), vec![1240]);
        let (low, r) = compress(&src, None, CompressLevel::Low).unwrap();
        assert_eq!(r.images, 0, "300dpi 안쪽이고 이미 JPEG이면 거의 그대로");
        assert!(low.len() <= src.len());
        let (high, r) = compress(&src, None, CompressLevel::High).unwrap();
        assert_eq!(r.images, 1);
        assert!(
            high.len() < src.len() * 3 / 4,
            "{} → {}",
            src.len(),
            high.len()
        );
        assert_eq!(image_widths(&high, None), vec![813]);
        assert_eq!(AnnotFile::load(high, None).unwrap().page_count(), 1);
    }

    #[test]
    fn uncompressed_form_shrinks_and_keeps_fields() {
        let src = corpus("form-basic.pdf");
        let (out, r) = compress(&src, None, CompressLevel::Low).unwrap();
        assert!(out.len() < src.len(), "{} → {}", src.len(), out.len());
        assert_eq!(r.compressed, out.len() as u64);
        let a = AnnotFile::load(src, None).unwrap();
        let b = AnnotFile::load(out, None).unwrap();
        assert_eq!(
            a.form_values().values().collect::<Vec<_>>(),
            b.form_values().values().collect::<Vec<_>>()
        );
        assert_eq!(a.fields().len(), b.fields().len());
    }

    #[test]
    fn merged_duplicates_are_shared() {
        let src = corpus("basic-ko-en.pdf");
        let mut f = AnnotFile::load(src.clone(), None).unwrap();
        let (file, n) = f.import(&src, None, None).unwrap();
        let mut pages = f.identity_pages();
        pages.extend((0..n).map(|index| PageSlot::new(PageSource::Imported { file, index })));
        let merged = f.build_with(&pages, f.annotations(), None).unwrap();
        let (out, r) = compress(&merged, None, CompressLevel::Low).unwrap();
        assert!(r.duplicates > 0, "겹친 글꼴·콘텐츠");
        assert!(
            out.len() < merged.len() * 3 / 4,
            "{} → {}",
            merged.len(),
            out.len()
        );
        assert_eq!(AnnotFile::load(out, None).unwrap().page_count(), 4);
    }

    #[test]
    fn encrypted_file_keeps_password() {
        let src = corpus("encrypted-aes256.pdf");
        let (out, _) = compress(&src, Some("test1234"), CompressLevel::Medium).unwrap();
        assert!(
            AnnotFile::load(out.clone(), None)
                .err()
                .unwrap()
                .is_password()
        );
        assert!(AnnotFile::load(out, Some("test1234")).is_ok());
    }
}
