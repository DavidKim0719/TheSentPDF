//! 변환 커맨드: 페이지 → 이미지(편집 세션), 이미지 → PDF(세션 없음).

use std::io::Cursor;
use std::path::Path;

use serde::{Deserialize, Serialize};
use tsp_annot::Point;
use tsp_core::AppError;
use tsp_render::RenderService;

use super::{Session, io_err, to_pdf, write_atomic};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ImageKind {
    Png,
    Jpeg,
}

impl Session {
    /// 페이지를 `dpi`로 그려 `to`에 PNG/JPEG로 저장한다(화면과 같이 주석·편집 포함).
    pub(super) fn export_page_image(
        &mut self,
        render: &RenderService,
        page: u32,
        kind: ImageKind,
        dpi: u32,
        quality: u8,
        to: &Path,
    ) -> Result<(), AppError> {
        if !to.is_absolute() {
            return Err(AppError::Io("절대 경로가 아님".into()));
        }
        let t = self.transform(render, page)?;
        let o = to_pdf(&t, Point::new(0.0, 0.0));
        let x = to_pdf(&t, Point::new(1.0, 0.0));
        let width_pt = ((x.x - o.x).powi(2) + (x.y - o.y).powi(2)).sqrt();
        let px = (width_pt * dpi.clamp(36, 1200) as f32 / 72.0).round() as u32;
        let img = render.render_rgba(self.doc, page, px.max(16))?;
        let mut out = Vec::new();
        match kind {
            ImageKind::Png => img
                .write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png)
                .map_err(|e| AppError::Engine(e.to_string()))?,
            ImageKind::Jpeg => {
                // 투명한 곳은 흰 바탕으로
                let mut rgb = image::RgbImage::new(img.width(), img.height());
                for (p, q) in img.pixels().zip(rgb.pixels_mut()) {
                    let a = p[3] as u32;
                    for c in 0..3 {
                        q[c] = ((p[c] as u32 * a + 255 * (255 - a)) / 255) as u8;
                    }
                }
                image::codecs::jpeg::JpegEncoder::new_with_quality(
                    &mut out,
                    quality.clamp(30, 100),
                )
                .encode_image(&rgb)
                .map_err(|e| AppError::Engine(e.to_string()))?;
            }
        }
        write_atomic(to, &out).map_err(io_err)
    }
}

/// 이미지 파일을 읽는다. PNG·JPEG이 아니면(HEIC·TIFF 등) macOS 기본 도구 `sips`로 JPEG로 바꿔 읽는다.
fn read_image_file(p: &Path) -> Result<Vec<u8>, AppError> {
    let ext = p
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    if matches!(ext.as_str(), "png" | "jpg" | "jpeg") {
        return std::fs::read(p).map_err(io_err);
    }
    let tmp = std::env::temp_dir().join(format!(
        "tsp-img-{}-{}.jpg",
        std::process::id(),
        tsp_annot::new_annot_id()
    ));
    let status = std::process::Command::new("/usr/bin/sips")
        .args(["-s", "format", "jpeg", "-s", "formatOptions", "92"])
        .arg(p)
        .arg("--out")
        .arg(&tmp)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map_err(io_err)?;
    let bytes = if status.success() {
        std::fs::read(&tmp).map_err(io_err)
    } else {
        Err(AppError::Engine(format!(
            "{}: 읽을 수 없는 이미지 형식",
            p.display()
        )))
    };
    let _ = std::fs::remove_file(&tmp);
    bytes
}

/// 이미지 파일들(절대 경로)로 새 PDF를 만들어 `out`에 저장한다.
pub fn images_to_pdf(
    paths: &[String],
    layout: tsp_annot::convert::PageLayout,
    margin: f32,
    out: &Path,
) -> Result<(), AppError> {
    if !out.is_absolute() {
        return Err(AppError::Io("절대 경로가 아님".into()));
    }
    let mut images = Vec::with_capacity(paths.len());
    for p in paths {
        let p = Path::new(p);
        if !p.is_absolute() {
            return Err(AppError::Io("절대 경로가 아님".into()));
        }
        images.push(read_image_file(p)?);
    }
    let bytes = tsp_annot::convert::images_to_pdf(images, layout, margin)
        .map_err(|e| AppError::Engine(e.to_string()))?;
    write_atomic(out, &bytes).map_err(io_err)
}

#[cfg(test)]
mod tests {
    use super::super::Edits;
    use super::super::tests_support::*;
    use super::*;

    #[test]
    fn exports_pages_and_builds_pdf_from_them() {
        let r = render();
        let dir = scratch("convert");
        let path = copy_corpus("basic-ko-en.pdf", &dir);
        let info = r.open(&path, None).unwrap();
        let edits = Edits::default();
        edits.register(info.id, path.clone(), None);
        edits.add(r, info.id, square(0)).unwrap();

        let png = dir.join("p1.png");
        let jpg = dir.join("p2.jpg");
        edits
            .export_page_image(r, info.id, 0, ImageKind::Png, 150, 90, &png)
            .unwrap();
        edits
            .export_page_image(r, info.id, 1, ImageKind::Jpeg, 72, 80, &jpg)
            .unwrap();
        let a = image::open(&png).unwrap().to_rgba8();
        assert_eq!(a.width(), 1240, "A4 폭 595pt × 150/72");
        // 주석(빨간 사각형 테두리)도 들어 있다
        assert!(a.pixels().any(|p| p[0] > 200 && p[1] < 80 && p[2] < 80));
        let b = image::open(&jpg).unwrap();
        assert_eq!(b.width(), 595);
        r.close(info.id);

        let out = dir.join("from-images.pdf");
        images_to_pdf(
            &[png.display().to_string(), jpg.display().to_string()],
            tsp_annot::convert::PageLayout::A4,
            0.0,
            &out,
        )
        .unwrap();
        let again = r.open(&out, None).unwrap();
        assert_eq!(again.page_count, 2);
        r.close(again.id);
        assert!(
            images_to_pdf(
                &["relative.png".into()],
                tsp_annot::convert::PageLayout::A4,
                0.0,
                &out
            )
            .is_err()
        );

        // HEIC(sips로 만든 것)도 받는다
        let heic = dir.join("photo.heic");
        let ok = std::process::Command::new("/usr/bin/sips")
            .args(["-s", "format", "heic"])
            .arg(&png)
            .arg("--out")
            .arg(&heic)
            .output()
            .is_ok_and(|o| o.status.success());
        if ok {
            let out2 = dir.join("heic.pdf");
            images_to_pdf(
                &[heic.display().to_string()],
                tsp_annot::convert::PageLayout::Fit,
                0.0,
                &out2,
            )
            .unwrap();
            let h = r.open(&out2, None).unwrap();
            assert_eq!(h.page_count, 1);
            r.close(h.id);
        } else {
            eprintln!("sips로 HEIC를 만들 수 없어 건너뜀");
        }
    }
}
