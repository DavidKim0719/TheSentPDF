//! 이미지 → PDF: 사진·스캔 여러 장을 한 PDF로 묶는다(쪽마다 이미지 하나).
//!
//! - JPEG은 다시 압축하지 않고 그대로 넣는다(화질 손실 없음). PNG 알파는 SMask로.
//! - 휴대폰 사진의 회전 정보(EXIF Orientation)를 반영한다. 회전이 필요하면 그 이미지만 다시 인코딩한다.
//! - 페이지 크기: 이미지에 맞춤(긴 변 A4 길이), A4, Letter. 가로 이미지는 가로 페이지로.

use std::io::Cursor;

use lopdf::{Dictionary, Document, Object, SaveOptions, Stream};
use serde::{Deserialize, Serialize};
use tsp_edit::ImageData;
use tsp_edit::rewrite::add_image;

use crate::pdf::{Error, Result, pdf_date_now, text_string};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PageLayout {
    /// 이미지 비율 그대로, 긴 변이 A4 긴 변(842pt).
    Fit,
    A4,
    Letter,
}

const A4: (f32, f32) = (595.28, 841.89);
const LETTER: (f32, f32) = (612.0, 792.0);

/// EXIF 회전을 반영한 이미지 파일 바이트.
fn oriented(bytes: Vec<u8>) -> Result<Vec<u8>> {
    use image::ImageDecoder;
    let (format, orientation) = {
        let reader = image::ImageReader::new(Cursor::new(&bytes))
            .with_guessed_format()
            .map_err(|e| Error::Edit(format!("이미지: {e}")))?;
        let format = reader.format();
        let mut decoder = reader
            .into_decoder()
            .map_err(|e| Error::Edit(format!("이미지를 읽을 수 없음: {e}")))?;
        let o = decoder
            .orientation()
            .unwrap_or(image::metadata::Orientation::NoTransforms);
        (format, o)
    };
    if orientation == image::metadata::Orientation::NoTransforms {
        return Ok(bytes);
    }
    let mut img = image::load_from_memory(&bytes)
        .map_err(|e| Error::Edit(format!("이미지를 읽을 수 없음: {e}")))?;
    img.apply_orientation(orientation);
    let mut out = Vec::new();
    if format == Some(image::ImageFormat::Jpeg) {
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 92)
            .encode_image(&img.to_rgb8())
            .map_err(|e| Error::Edit(e.to_string()))?;
    } else {
        img.write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png)
            .map_err(|e| Error::Edit(e.to_string()))?;
    }
    Ok(out)
}

/// 이미지 파일 바이트들로 새 PDF를 만든다. `margin`은 pt.
pub fn images_to_pdf(images: Vec<Vec<u8>>, layout: PageLayout, margin: f32) -> Result<Vec<u8>> {
    if images.is_empty() {
        return Err(Error::Edit("이미지가 없음".into()));
    }
    let margin = margin.clamp(0.0, 144.0);
    let mut doc = Document::with_version("1.7");
    let pages_id = doc.new_object_id();
    let mut kids = Vec::new();
    for (i, bytes) in images.into_iter().enumerate() {
        let bytes = oriented(bytes)?;
        let data = ImageData::from_bytes(bytes)
            .map_err(|e| Error::Edit(format!("{}번째 이미지: {e}", i + 1)))?;
        let (iw, ih) = (data.pixel_width as f32, data.pixel_height as f32);
        let landscape = iw > ih;
        let (pw, ph) = match layout {
            PageLayout::Fit => {
                let k = A4.1 / iw.max(ih);
                (iw * k + margin * 2.0, ih * k + margin * 2.0)
            }
            PageLayout::A4 | PageLayout::Letter => {
                let (a, b) = if layout == PageLayout::A4 { A4 } else { LETTER };
                if landscape { (b, a) } else { (a, b) }
            }
        };
        // 여백 안에 비율대로 맞춰 가운데
        let (bw, bh) = ((pw - margin * 2.0).max(1.0), (ph - margin * 2.0).max(1.0));
        let k = (bw / iw).min(bh / ih);
        let (w, h) = (iw * k, ih * k);
        let (x, y) = ((pw - w) / 2.0, (ph - h) / 2.0);

        let img = add_image(&mut doc, &data).map_err(Error::Edit)?;
        let content = format!("q {w:.3} 0 0 {h:.3} {x:.3} {y:.3} cm /Im0 Do Q\n");
        let mut cs = Stream::new(Dictionary::new(), content.into_bytes());
        let _ = cs.compress();
        let contents = doc.add_object(cs);
        let page = doc.add_object(Dictionary::from_iter([
            ("Type", Object::Name(b"Page".to_vec())),
            ("Parent", Object::Reference(pages_id)),
            (
                "MediaBox",
                Object::Array(vec![0.into(), 0.into(), Object::Real(pw), Object::Real(ph)]),
            ),
            (
                "Resources",
                Object::Dictionary(Dictionary::from_iter([(
                    "XObject",
                    Object::Dictionary(Dictionary::from_iter([("Im0", Object::Reference(img))])),
                )])),
            ),
            ("Contents", Object::Reference(contents)),
        ]));
        kids.push(Object::Reference(page));
    }
    let count = kids.len() as i64;
    doc.objects.insert(
        pages_id,
        Object::Dictionary(Dictionary::from_iter([
            ("Type", Object::Name(b"Pages".to_vec())),
            ("Kids", Object::Array(kids)),
            ("Count", Object::Integer(count)),
        ])),
    );
    let catalog = doc.add_object(Dictionary::from_iter([
        ("Type", Object::Name(b"Catalog".to_vec())),
        ("Pages", Object::Reference(pages_id)),
    ]));
    doc.trailer.set("Root", Object::Reference(catalog));
    let now = pdf_date_now();
    let info = doc.add_object(Dictionary::from_iter([
        ("Producer", text_string("TheSentPDF")),
        ("CreationDate", text_string(&now)),
        ("ModDate", text_string(&now)),
    ]));
    doc.trailer.set("Info", Object::Reference(info));
    let mut out = Vec::new();
    let options = SaveOptions::builder()
        .use_object_streams(true)
        .use_xref_streams(true)
        .build();
    doc.save_with_options(&mut out, options)
        .map_err(lopdf::Error::from)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::AnnotFile;

    fn png(w: u32, h: u32, alpha: u8) -> Vec<u8> {
        let mut out = Vec::new();
        image::RgbaImage::from_pixel(w, h, image::Rgba([200, 30, 30, alpha]))
            .write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png)
            .unwrap();
        out
    }

    fn media_boxes(bytes: &[u8]) -> Vec<(f32, f32)> {
        let doc = Document::load_mem(bytes).unwrap();
        doc.get_pages()
            .values()
            .map(|id| {
                let d = doc.get_dictionary(*id).unwrap();
                let v: Vec<f32> = d
                    .get(b"MediaBox")
                    .unwrap()
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|o| o.as_float().unwrap())
                    .collect();
                (v[2], v[3])
            })
            .collect()
    }

    #[test]
    fn jpeg_kept_as_is_and_layouts() {
        let jpg = std::fs::read(
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../tests/corpus/scan-ko-en.jpg"),
        )
        .unwrap();
        let out = images_to_pdf(
            vec![jpg.clone(), png(400, 200, 255), png(10, 10, 128)],
            PageLayout::A4,
            20.0,
        )
        .unwrap();
        let f = AnnotFile::load(out.clone(), None).unwrap();
        assert_eq!(f.page_count(), 3);
        let boxes = media_boxes(&out);
        assert!((boxes[0].0 - 595.28).abs() < 0.1, "세로 이미지는 세로 A4");
        assert!((boxes[1].0 - 841.89).abs() < 0.1, "가로 이미지는 가로 A4");
        // JPEG 바이트가 그대로 들어 있다(다시 압축하지 않음)
        assert!(
            out.windows(jpg.len().min(4096))
                .any(|w| w == &jpg[..jpg.len().min(4096)])
        );
        // 알파가 있는 PNG는 SMask
        assert!(
            String::from_utf8_lossy(&out).contains("SMask") || {
                let doc = Document::load_mem(&out).unwrap();
                doc.objects
                    .values()
                    .any(|o| o.as_stream().is_ok_and(|s| s.dict.has(b"SMask")))
            }
        );

        let fit = images_to_pdf(vec![png(400, 200, 255)], PageLayout::Fit, 0.0).unwrap();
        let b = media_boxes(&fit)[0];
        assert!(
            (b.0 - 841.89).abs() < 0.1 && (b.1 - 420.945).abs() < 0.1,
            "{b:?}"
        );
    }

    #[test]
    fn exif_rotation_is_applied() {
        // 가로 100×50 JPEG에 EXIF Orientation=6(시계 방향 90°)을 붙이면 세로 50×100이 되어야 한다.
        let mut jpg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpg, 90)
            .encode_image(&image::RgbImage::from_pixel(
                100,
                50,
                image::Rgb([10, 200, 10]),
            ))
            .unwrap();
        // APP1 Exif(빅엔디언 TIFF, IFD0에 Orientation 하나)를 SOI 뒤에 끼운다.
        let tiff: Vec<u8> = [
            &b"MM\x00\x2a\x00\x00\x00\x08"[..],
            &[0x00, 0x01],
            &[
                0x01, 0x12, 0x00, 0x03, 0x00, 0x00, 0x00, 0x01, 0x00, 0x06, 0x00, 0x00,
            ],
            &[0x00, 0x00, 0x00, 0x00],
        ]
        .concat();
        let mut app1 = b"Exif\x00\x00".to_vec();
        app1.extend_from_slice(&tiff);
        let len = (app1.len() + 2) as u16;
        let mut with_exif = jpg[..2].to_vec();
        with_exif.extend_from_slice(&[0xFF, 0xE1]);
        with_exif.extend_from_slice(&len.to_be_bytes());
        with_exif.extend_from_slice(&app1);
        with_exif.extend_from_slice(&jpg[2..]);

        let out = images_to_pdf(vec![with_exif], PageLayout::Fit, 0.0).unwrap();
        let b = media_boxes(&out)[0];
        assert!(b.1 > b.0, "회전 반영해 세로 페이지: {b:?}");
    }

    #[test]
    fn rejects_non_images() {
        assert!(images_to_pdf(vec![], PageLayout::A4, 0.0).is_err());
        assert!(images_to_pdf(vec![b"not an image".to_vec()], PageLayout::A4, 0.0).is_err());
    }
}
