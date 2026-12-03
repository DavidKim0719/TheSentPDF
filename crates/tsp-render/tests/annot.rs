//! tsp-annot가 쓴 주석을 PDFium이 그리는지, 문서 바꿔 끼우기·페이지 변환이 맞는지 검증한다.

use std::path::PathBuf;
use std::sync::OnceLock;

use tsp_annot::{AnnotFile, AnnotKind, Annotation, Point, Rect, Rgb};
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

fn pixel(png: &[u8], x: u32, y: u32) -> [u8; 4] {
    let img = image::load_from_memory(png).unwrap().to_rgba8();
    img.get_pixel(x, y).0
}

fn view(t: &[f32; 6], x: f32, y: f32) -> (f32, f32) {
    let [ox, oy, a, b, c, d] = *t;
    (ox + a * x + c * y, oy + b * x + d * y)
}

#[test]
fn page_transform_maps_corners_of_upright_page() {
    let svc = service();
    let info = svc
        .open(&root().join("tests/corpus/basic-ko-en.pdf"), None)
        .unwrap();
    let t = svc.page_transform(info.id, 0).unwrap();
    let size = info.pages[0];
    let (x, y) = view(&t, 0.0, 0.0);
    assert!(x.abs() < 1e-3 && (y - 1.0).abs() < 1e-3, "{x},{y}");
    let (x, y) = view(&t, size.width, size.height);
    assert!((x - 1.0).abs() < 1e-3 && y.abs() < 1e-3, "{x},{y}");
    svc.close(info.id);
}

#[test]
fn rotated_page_transform_is_rotated() {
    let svc = service();
    let info = svc
        .open(&root().join("tests/corpus/rotated-90.pdf"), None)
        .unwrap();
    let t = svc.page_transform(info.id, 0).unwrap();
    // 90° 회전: PDF의 x가 화면의 y로 간다.
    assert!(t[2].abs() < 1e-6 || t[3].abs() < 1e-6, "{t:?}");
    assert!(t[2].abs() > 1e-4 || t[3].abs() > 1e-4, "{t:?}");
    svc.close(info.id);
}

#[test]
fn reloaded_document_renders_new_annotation() {
    let svc = service();
    let path = root().join("tests/corpus/basic-ko-en.pdf");
    let info = svc.open(&path, None).unwrap();
    let size = info.pages[0];
    let w = 600;
    let h = (w as f32 * size.height / size.width).round() as u32;

    // 칠한 사각형: 페이지 왼쪽 위 사분면 근처(글자가 없는 여백 쪽).
    let r = Rect::new(20.0, size.height - 60.0, 60.0, size.height - 20.0);
    let a = Annotation {
        id: "sq".into(),
        page: 0,
        kind: AnnotKind::Square {
            rect: r,
            width: 1.0,
            fill: Some(Rgb {
                r: 1.0,
                g: 0.0,
                b: 0.0,
            }),
        },
        color: Rgb {
            r: 1.0,
            g: 0.0,
            b: 0.0,
        },
        opacity: 1.0,
        contents: String::new(),
        author: None,
    };
    let t = svc.page_transform(info.id, 0).unwrap();
    let (cx, cy) = view(&t, 40.0, size.height - 40.0);
    let (px, py) = ((cx * w as f32) as u32, (cy * h as f32) as u32);

    let before = svc.render_png(info.id, 0, w).unwrap();
    assert_eq!(pixel(&before.png, px, py), [255, 255, 255, 255]);

    let file = AnnotFile::load(std::fs::read(&path).unwrap(), None).unwrap();
    let bytes = file.build(&[a], None).unwrap();
    svc.reload_from_bytes(info.id, &path, bytes, None, Some(&[0]))
        .unwrap();

    let after = svc.render_png(info.id, 0, w).unwrap();
    let p = pixel(&after.png, px, py);
    assert!(p[0] > 240 && p[1] < 20 && p[2] < 20, "{p:?}");

    // 메모 아이콘도 그려진다(노란 바탕).
    let note = Annotation {
        id: "nt".into(),
        page: 0,
        kind: AnnotKind::Note {
            at: Point::new(100.0, size.height - 20.0),
        },
        color: Rgb::YELLOW,
        opacity: 1.0,
        contents: "메모".into(),
        author: None,
    };
    let bytes = file.build(&[note], None).unwrap();
    svc.reload_from_bytes(info.id, &path, bytes, None, Some(&[0]))
        .unwrap();
    let after = svc.render_png(info.id, 0, w).unwrap();
    let (cx, cy) = view(&t, 110.0, size.height - 30.0);
    let p = pixel(&after.png, (cx * w as f32) as u32, (cy * h as f32) as u32);
    assert!(p[2] < 200, "메모 아이콘이 보여야 함: {p:?}");
    svc.close(info.id);
}

#[test]
fn structural_reload_returns_new_page_count_and_sizes() {
    use tsp_annot::pages::{insert_pages, rotate_pages};
    use tsp_annot::{Layout, PageSlot, PageSource};
    let svc = service();
    let path = root().join("tests/corpus/basic-ko-en.pdf");
    let info = svc.open(&path, None).unwrap();
    let file = AnnotFile::load(std::fs::read(&path).unwrap(), None).unwrap();
    let l = Layout {
        pages: file.identity_pages(),
        annotations: vec![],
    };
    let l = rotate_pages(&l, &[0], 90);
    let blank = PageSlot::new(PageSource::Blank {
        width: 200.0,
        height: 100.0,
    });
    let l = insert_pages(&l, 2, &[blank]);
    let bytes = file.build_with(&l.pages, &l.annotations, None).unwrap();
    let before = svc.render_png(info.id, 0, 400).unwrap();
    let new = svc
        .reload_from_bytes(info.id, &path, bytes, None, None)
        .unwrap();
    assert_eq!(new.page_count, 3);
    // 회전한 첫 페이지는 가로가 길어진다.
    assert!(
        (new.pages[0].width - info.pages[0].height).abs() < 0.5,
        "{:?}",
        new.pages[0]
    );
    assert_eq!((new.pages[2].width, new.pages[2].height), (200.0, 100.0));
    // 캐시를 비웠으므로 다시 그린 첫 페이지는 가로 방향이다.
    let after = svc.render_png(info.id, 0, 400).unwrap();
    assert!(before.height > before.width && after.height < after.width);
    svc.close(info.id);
}
