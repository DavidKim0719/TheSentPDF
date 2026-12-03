//! 워터마크·머리글/바닥글을 PDFium이 그리는지, 회전된 페이지에서 방향이 맞는지, 지우면 원래대로인지.

use std::path::PathBuf;
use std::sync::OnceLock;

use tsp_annot::{AnnotFile, Decor, HeaderFooter, PageFilter, Rgb, Watermark};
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

fn render(bytes: &[u8], name: &str, page: u32) -> image::RgbaImage {
    let dir = std::env::temp_dir().join(format!("tsp-decor-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("{name}.pdf"));
    std::fs::write(&path, bytes).unwrap();
    let svc = service();
    let info = svc.open(&path, None).unwrap();
    let png = svc.render_png(info.id, page, 800).unwrap();
    svc.close(info.id);
    if std::env::var_os("TSP_KEEP_PNG").is_some() {
        let out = dir.join(format!("{name}-{page}.png"));
        std::fs::write(&out, png.png.as_slice()).unwrap();
        eprintln!("{}", out.display());
    }
    image::load_from_memory(&png.png).unwrap().to_rgba8()
}

/// 비율 영역(0–1) 안에서 조건에 맞는 픽셀 수.
fn count(img: &image::RgbaImage, area: [f32; 4], f: impl Fn([u8; 4]) -> bool) -> usize {
    let (w, h) = (img.width() as f32, img.height() as f32);
    let mut n = 0;
    for y in (area[1] * h) as u32..(area[3] * h) as u32 {
        for x in (area[0] * w) as u32..(area[2] * w) as u32 {
            if f(img.get_pixel(x, y).0) {
                n += 1;
            }
        }
    }
    n
}

fn reddish(p: [u8; 4]) -> bool {
    p[0] > 150 && p[1] < 200 && (p[0] as i32 - p[1] as i32) > 40
}

fn dark(p: [u8; 4]) -> bool {
    (p[0] as u32 + p[1] as u32 + p[2] as u32) < 300
}

fn watermark(text: &str) -> Watermark {
    Watermark {
        text: text.into(),
        image_path: None,
        image: None,
        size: 60.0,
        color: Rgb {
            r: 0.9,
            g: 0.1,
            b: 0.1,
        },
        bold: true,
        opacity: 0.5,
        rotation: 45.0,
        scale: 0.5,
        tiled: false,
        behind: false,
        pages: PageFilter::All,
    }
}

fn footer() -> HeaderFooter {
    HeaderFooter {
        slots: [
            "TheSentPDF".into(),
            String::new(),
            String::new(),
            String::new(),
            "{page} / {total}".into(),
            String::new(),
        ],
        size: 12.0,
        color: Rgb {
            r: 0.0,
            g: 0.0,
            b: 0.0,
        },
        margin: 24.0,
        start: 1,
        date: "2026-12-03".into(),
        pages: PageFilter::All,
    }
}

#[test]
fn watermark_and_footer_draw_and_strip() {
    let src = std::fs::read(root().join("tests/corpus/basic-ko-en.pdf")).unwrap();
    let file = AnnotFile::load(src.clone(), None).unwrap();
    assert_eq!(file.existing_decor(), (false, false));
    let before = render(&src, "plain", 1);

    let decor = Decor {
        watermark: Some(watermark("대외비 CONFIDENTIAL")),
        header_footer: Some(footer()),
        ..Default::default()
    };
    let out = file
        .build_full(
            &file.identity_pages(),
            file.annotations(),
            &file.form_values(),
            &decor,
            None,
        )
        .unwrap();
    assert!(out.starts_with(&src), "증분 업데이트");
    let after = render(&out, "decorated", 1);

    let middle = [0.25, 0.3, 0.75, 0.7];
    assert_eq!(count(&before, middle, reddish), 0);
    assert!(count(&after, middle, reddish) > 500, "가운데 붉은 워터마크");
    let bottom = [0.4, 0.93, 0.6, 0.99];
    assert_eq!(count(&before, bottom, dark), 0);
    assert!(count(&after, bottom, dark) > 20, "아래 가운데 쪽 번호");
    let top_left = [0.0, 0.0, 0.3, 0.07];
    assert!(count(&after, top_left, dark) > 20, "위 왼쪽 머리글");

    // 저장한 파일에서 찾아 지우면 원래 모습
    let saved = AnnotFile::load(out, None).unwrap();
    assert_eq!(saved.existing_decor(), (true, true));
    let strip = Decor {
        strip_watermark: true,
        strip_header_footer: true,
        ..Default::default()
    };
    let cleaned = saved
        .build_full(
            &saved.identity_pages(),
            saved.annotations(),
            &saved.form_values(),
            &strip,
            None,
        )
        .unwrap();
    let back = render(&cleaned, "stripped", 1);
    let diff = before
        .pixels()
        .zip(back.pixels())
        .filter(|(a, b)| a.0.iter().zip(b.0.iter()).any(|(x, y)| x.abs_diff(*y) > 8))
        .count();
    assert_eq!(diff, 0, "지운 뒤 원래 렌더와 같아야 함");
    assert_eq!(
        AnnotFile::load(cleaned, None).unwrap().existing_decor(),
        (false, false)
    );
}

#[test]
fn rotated_page_header_is_on_visible_top() {
    let src = std::fs::read(root().join("tests/corpus/rotated-90.pdf")).unwrap();
    let file = AnnotFile::load(src.clone(), None).unwrap();
    let mut hf = footer();
    hf.slots = [
        String::new(),
        "HEADER {page}".into(),
        String::new(),
        String::new(),
        String::new(),
        String::new(),
    ];
    let decor = Decor {
        header_footer: Some(hf),
        ..Default::default()
    };
    let out = file
        .build_full(
            &file.identity_pages(),
            file.annotations(),
            &file.form_values(),
            &decor,
            None,
        )
        .unwrap();
    let before = render(&src, "rot-plain", 0);
    let after = render(&out, "rot-header", 0);
    let top = [0.3, 0.0, 0.7, 0.08];
    let added = count(&after, top, dark) as i64 - count(&before, top, dark) as i64;
    assert!(added > 20, "보이는 위쪽 가운데에 머리글: {added}");
    // 글자가 가로로 놓였는지: 머리글 영역의 어두운 픽셀이 세로보다 가로로 넓게 퍼져 있다.
    let (w, h) = (after.width(), after.height());
    let (mut x0, mut x1, mut y0, mut y1) = (w, 0, h, 0);
    for y in 0..(h as f32 * 0.08) as u32 {
        for x in (w as f32 * 0.3) as u32..(w as f32 * 0.7) as u32 {
            if dark(after.get_pixel(x, y).0) && !dark(before.get_pixel(x, y).0) {
                x0 = x0.min(x);
                x1 = x1.max(x);
                y0 = y0.min(y);
                y1 = y1.max(y);
            }
        }
    }
    assert!(x1 - x0 > (y1 - y0) * 3, "가로 글: {x0}..{x1} × {y0}..{y1}");
}

#[test]
fn image_watermark_behind_on_selected_pages() {
    let src = std::fs::read(root().join("tests/corpus/basic-ko-en.pdf")).unwrap();
    let file = AnnotFile::load(src.clone(), None).unwrap();
    // 빨간 사각형 PNG
    let mut png = Vec::new();
    image::RgbaImage::from_pixel(40, 20, image::Rgba([220, 30, 30, 255]))
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
    let mut wm = watermark("");
    wm.image = Some(tsp_edit::ImageData::from_bytes(png).unwrap());
    wm.rotation = 0.0;
    wm.behind = true;
    wm.pages = PageFilter::Range { from: 2, to: 2 };
    let decor = Decor {
        watermark: Some(wm),
        ..Default::default()
    };
    let out = file
        .build_full(
            &file.identity_pages(),
            file.annotations(),
            &file.form_values(),
            &decor,
            None,
        )
        .unwrap();
    let middle = [0.4, 0.45, 0.6, 0.55];
    assert_eq!(
        count(&render(&out, "img-p1", 0), middle, reddish),
        0,
        "1쪽은 범위 밖"
    );
    assert!(
        count(&render(&out, "img-p2", 1), middle, reddish) > 500,
        "2쪽 가운데 이미지"
    );
}

#[test]
fn footer_on_long_document_is_fast() {
    let src = std::fs::read(root().join("tests/corpus/long-1000.pdf")).unwrap();
    let file = AnnotFile::load(src, None).unwrap();
    let decor = Decor {
        watermark: Some(watermark("DRAFT 초안")),
        header_footer: Some(footer()),
        ..Default::default()
    };
    let t = std::time::Instant::now();
    let out = file
        .build_full(
            &file.identity_pages(),
            file.annotations(),
            &file.form_values(),
            &decor,
            None,
        )
        .unwrap();
    let ms = t.elapsed().as_millis();
    eprintln!("1000쪽 워터마크+바닥글: {ms}ms, {}KB", out.len() / 1024);
    assert!(ms < 3000, "{ms}ms");
}
