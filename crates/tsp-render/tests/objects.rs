//! PDFium 페이지 객체 ↔ 콘텐츠 스트림 연산자 대응(내용 편집의 전제)을 코퍼스로 확인한다.

use std::path::PathBuf;
use std::sync::OnceLock;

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

/// (파일, 암호)
const CORPUS: [(&str, Option<&str>); 6] = [
    ("basic-ko-en.pdf", None),
    ("pages-10.pdf", None),
    ("outline-10.pdf", None),
    ("rotated-90.pdf", None),
    ("long-500.pdf", None),
    ("encrypted-aes256.pdf", Some("test1234")),
];

#[test]
fn pdfium_objects_match_content_operators() {
    let svc = service();
    for (name, pw) in CORPUS {
        let path = root().join("tests/corpus").join(name);
        let info = svc.open(&path, pw).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        let opts = match pw {
            Some(p) => lopdf::LoadOptions::with_password(p),
            None => lopdf::LoadOptions::default(),
        };
        let doc = lopdf::Document::load_mem_with_options(&bytes, opts).unwrap();
        let pages: Vec<_> = doc.get_pages().into_values().collect();
        for (i, &pid) in pages.iter().enumerate().take(20) {
            let objs = svc.page_objects(info.id, i as u32).unwrap();
            let ops = tsp_edit::content::decode_page(&doc, pid).unwrap();
            let marks = tsp_edit::content::marks(&doc, pid, &ops);
            let (t, im) = tsp_edit::content::counts(&marks);
            assert_eq!(
                (objs.texts.len(), objs.images.len()),
                (t, im),
                "{name} p{i}: PDFium (텍스트, 이미지) vs 연산자"
            );
        }
        svc.close(info.id);
    }
    // 편집 코퍼스 20개(이미지 포함)
    let dir = root().join("tests/corpus/edit");
    let mut images = 0;
    for e in std::fs::read_dir(&dir).unwrap() {
        let path = e.unwrap().path();
        let info = svc.open(&path, None).unwrap();
        let doc = lopdf::Document::load(&path).unwrap();
        let pid = doc.get_pages()[&1];
        let objs = svc.page_objects(info.id, 0).unwrap();
        let ops = tsp_edit::content::decode_page(&doc, pid).unwrap();
        let (t, im) = tsp_edit::content::counts(&tsp_edit::content::marks(&doc, pid, &ops));
        assert_eq!(
            (objs.texts.len(), objs.images.len()),
            (t, im),
            "{}",
            path.display()
        );
        images += im;
        svc.close(info.id);
    }
    assert!(images >= 5, "이미지가 있는 문서가 있어야 함: {images}");
}

#[test]
fn text_object_geometry_is_consistent() {
    let svc = service();
    let info = svc
        .open(&root().join("tests/corpus/basic-ko-en.pdf"), None)
        .unwrap();
    let objs = svc.page_objects(info.id, 0).unwrap();
    assert!(!objs.texts.is_empty());
    for t in objs.texts.iter().take(6) {
        eprintln!(
            "{:?} font={} size={} m={:?} b=({:.3},{:.3})-({:.3},{:.3})",
            t.text,
            t.font.name,
            t.font_size,
            t.matrix,
            t.bounds.x0,
            t.bounds.y0,
            t.bounds.x1,
            t.bounds.y1
        );
        // 기준점 (e, f)는 경계 상자의 왼쪽 아래 근처에 있다(화면 좌표로 왼쪽 가장자리, 아래쪽 가까이).
        let size = info.pages[0];
        let (vx, vy) = (t.matrix[4] / size.width, 1.0 - t.matrix[5] / size.height);
        assert!((vx - t.bounds.x0).abs() < 0.02, "x {vx} vs {}", t.bounds.x0);
        assert!(
            vy > t.bounds.y0 && vy <= t.bounds.y1 + 0.01,
            "y {vy} in {:?}",
            t.bounds
        );
    }
    svc.close(info.id);
}

#[test]
#[ignore]
fn dump_edit_corpus_objects() {
    let svc = service();
    for name in [
        "en-times.pdf",
        "ko-gothic.pdf",
        "ko-mixed.pdf",
        "ko-myungjo-image.pdf",
    ] {
        let info = svc
            .open(&root().join("tests/corpus/edit").join(name), None)
            .unwrap();
        let objs = svc.page_objects(info.id, 0).unwrap();
        eprintln!(
            "== {name}: {} texts {} images",
            objs.texts.len(),
            objs.images.len()
        );
        for t in objs.texts.iter().take(12) {
            eprintln!(
                "  {:?} font={} size={} m={:?} b={:?}",
                t.text, t.font.name, t.font_size, t.matrix, t.pdf_bounds
            );
        }
        for i in &objs.images {
            eprintln!(
                "  img m={:?} {}x{}",
                i.matrix, i.pixel_width, i.pixel_height
            );
        }
        svc.close(info.id);
    }
}
