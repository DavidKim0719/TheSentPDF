//! 압축한 파일이 원본과 같아 보이는지(PDFium 렌더 비교).

use std::path::PathBuf;
use std::sync::OnceLock;

use tsp_annot::compress::{CompressLevel, compress};
use tsp_render::{DEFAULT_CACHE_BYTES, RenderService};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn service() -> &'static RenderService {
    static SVC: OnceLock<RenderService> = OnceLock::new();
    SVC.get_or_init(|| {
        RenderService::start(&root().join("vendor/pdfium"), DEFAULT_CACHE_BYTES).unwrap()
    })
}

fn render(bytes: &[u8], name: &str) -> image::RgbaImage {
    let dir = std::env::temp_dir().join(format!("tsp-compress-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("{name}.pdf"));
    std::fs::write(&path, bytes).unwrap();
    let svc = service();
    let info = svc.open(&path, None).unwrap();
    let png = svc.render_png(info.id, 0, 600).unwrap();
    svc.close(info.id);
    image::load_from_memory(&png.png).unwrap().to_rgba8()
}

/// 픽셀 평균 차이(0–255).
fn mean_diff(a: &image::RgbaImage, b: &image::RgbaImage) -> f64 {
    assert_eq!(a.dimensions(), b.dimensions());
    let sum: u64 = a
        .pixels()
        .zip(b.pixels())
        .map(|(x, y)| (0..3).map(|i| x.0[i].abs_diff(y.0[i]) as u64).sum::<u64>())
        .sum();
    sum as f64 / (a.width() as f64 * a.height() as f64 * 3.0)
}

#[test]
fn compressed_files_look_the_same() {
    for (file, level, max) in [
        ("basic-ko-en.pdf", CompressLevel::High, 0.01),
        ("form-basic.pdf", CompressLevel::Medium, 0.01),
        ("edit/ko-myungjo-image.pdf", CompressLevel::High, 1.5),
        ("scan-ko-en.pdf", CompressLevel::High, 2.0),
    ] {
        let src = std::fs::read(root().join("tests/corpus").join(file)).unwrap();
        let (out, r) = compress(&src, None, level).unwrap();
        let d = mean_diff(&render(&src, "a"), &render(&out, "b"));
        eprintln!(
            "{file}: {} → {} bytes, images {}, diff {d:.3}",
            src.len(),
            out.len(),
            r.images
        );
        assert!(d <= max, "{file}: 평균 차이 {d}");
    }
}
