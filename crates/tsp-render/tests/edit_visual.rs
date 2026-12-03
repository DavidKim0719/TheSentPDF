//! 내용 편집 시각 비교: 편집 코퍼스 20개에서 한 줄(영문·한글)을 고쳐 저장한 결과가 원본과 눈에 띄게 다르지 않은지.
//!
//! - 같은 글로 다시 쓰기: 페이지 전체 픽셀 차이가 아주 작아야 한다(글꼴·위치·크기·색 보존).
//! - 다른 글로 고치기: 고친 줄 바깥은 그대로여야 하고, 새 글이 텍스트로 추출돼야 한다.
//! - 문단(여러 줄) 같은 글로 다시 쓰기: 줄 나눔과 위치가 유지돼야 한다.

use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use tsp_annot::AnnotFile;
use tsp_edit::ContentEdits;
use tsp_edit::blocks::{self, Line};
use tsp_render::{DEFAULT_CACHE_BYTES, Priority, RenderService};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn service() -> &'static RenderService {
    static SVC: OnceLock<RenderService> = OnceLock::new();
    SVC.get_or_init(|| {
        RenderService::start(&root().join("vendor/pdfium"), DEFAULT_CACHE_BYTES).unwrap()
    })
}

const WIDTH: u32 = 1224; // 612pt × 2

struct Bitmap {
    rgba: Vec<u8>,
    w: u32,
    h: u32,
}

fn render(svc: &RenderService, doc: tsp_core::DocId) -> Bitmap {
    let r = svc.render_png(doc, 0, WIDTH).unwrap();
    let img = image::load_from_memory(&r.png).unwrap().to_rgba8();
    Bitmap {
        w: img.width(),
        h: img.height(),
        rgba: img.into_raw(),
    }
}

/// 눈에 띄게 다른 픽셀 수(채널 차이 > 64). `skip`(화면 픽셀 사각형) 안은 세지 않는다.
fn diff(a: &Bitmap, b: &Bitmap, skip: Option<[u32; 4]>) -> usize {
    assert_eq!((a.w, a.h), (b.w, b.h));
    let mut n = 0;
    for y in 0..a.h {
        for x in 0..a.w {
            if let Some([x0, y0, x1, y1]) = skip
                && x >= x0
                && x < x1
                && y >= y0
                && y < y1
            {
                continue;
            }
            let i = ((y * a.w + x) * 4) as usize;
            if (0..3).any(|c| (a.rgba[i + c] as i32 - b.rgba[i + c] as i32).abs() > 64) {
                n += 1;
            }
        }
    }
    n
}

/// 페이지 공간 경계 → 화면 픽셀 사각형(여유 포함).
fn to_px(b: [f32; 4], page_w: f32, page_h: f32, bmp: &Bitmap, pad: f32) -> [u32; 4] {
    let sx = bmp.w as f32 / page_w;
    let sy = bmp.h as f32 / page_h;
    [
        ((b[0] - pad) * sx).max(0.0) as u32,
        ((page_h - b[3] - pad) * sy).max(0.0) as u32,
        ((b[2] + pad) * sx).min(bmp.w as f32) as u32,
        ((page_h - b[1] + pad) * sy).min(bmp.h as f32) as u32,
    ]
}

/// 편집을 적용해 저장한 바이트(앱 저장과 같은 경로).
fn build(bytes: &[u8], edits: ContentEdits) -> Vec<u8> {
    let file = AnnotFile::load(bytes.to_vec(), None).unwrap();
    let mut pages = file.identity_pages();
    pages[0].content = Some(Arc::new(edits));
    file.build_with(&pages, file.annotations(), None).unwrap()
}

fn corpus() -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(root().join("tests/corpus/edit"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "pdf"))
        .collect();
    v.sort();
    v
}

/// 가장 긴 본문 줄(제목이 아닌).
fn body_line<'a>(lines: &'a [Line], name: &str) -> &'a Line {
    let body = lines.iter().map(|l| l.size).fold(f32::MAX, f32::min);
    lines
        .iter()
        .filter(|l| l.size < body * 1.2)
        .max_by_key(|l| l.text.chars().count())
        .unwrap_or_else(|| {
            panic!(
                "{name}: 본문 줄이 없음 {:?}",
                lines.iter().map(|l| (&l.text, l.size)).collect::<Vec<_>>()
            )
        })
}

fn edited_text(path: &Path) -> &'static str {
    if path
        .file_name()
        .unwrap()
        .to_string_lossy()
        .starts_with("ko")
    {
        "고친 한글 줄입니다 Edited 123"
    } else {
        "This line was edited 123"
    }
}

#[test]
fn one_line_edits_keep_the_page_intact() {
    let svc = service();
    let files = corpus();
    assert_eq!(files.len(), 20);
    let mut report = Vec::new();
    for path in &files {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let bytes = std::fs::read(path).unwrap();
        let info = svc.open(path, None).unwrap();
        let size = info.pages[0];
        let base = svc.page_objects(info.id, 0).unwrap().to_base();
        let lines = blocks::lines(&base);
        let line = body_line(&lines, &name).clone();
        let original = render(svc, info.id);
        let total = (original.w * original.h) as usize;

        // 1) 같은 글로 다시 쓰기
        let mut e = ContentEdits::new(base.clone());
        e.removed_texts.extend(line.objects.iter().copied());
        e.new_texts.push(blocks::line_text(&line, "t", &line.text));
        let out = build(&bytes, e);
        svc.reload_from_bytes(info.id, path, out, None, None)
            .unwrap();
        let same = diff(&original, &render(svc, info.id), None);

        // 2) 다른 글로 고치기: 줄 바깥은 그대로
        let new_text = edited_text(path);
        let mut e = ContentEdits::new(base.clone());
        e.removed_texts.extend(line.objects.iter().copied());
        e.new_texts.push(blocks::line_text(&line, "t", new_text));
        let out = build(&bytes, e);
        svc.reload_from_bytes(info.id, path, out, None, None)
            .unwrap();
        let edited = render(svc, info.id);
        let mut area = line.bounds;
        area[2] = area[2].max(area[0] + tsp_edit::fonts::measure(new_text, &line.font, line.size));
        let outside = diff(
            &original,
            &edited,
            Some(to_px(area, size.width, size.height, &original, 2.0)),
        );
        let text = svc.page_text(Priority::Control, info.id, 0).unwrap();
        let found = text.text.contains(new_text);
        let gone = !text.text.contains(&line.text);

        report.push(format!(
            "{name:28} same={same:5} ({:.4}%) outside={outside:3} found={found} gone={gone} line={:?}",
            same as f64 * 100.0 / total as f64,
            line.text
        ));
        assert!(found, "{name}: 새 글이 추출돼야 함");
        assert!(gone, "{name}: 원래 줄이 지워져야 함");
        assert!(outside == 0, "{name}: 고친 줄 바깥이 바뀜 ({outside}px)");
        // 같은 글: 글자 모양 차이(힌팅·커닝)만 허용. 페이지의 0.05% 미만.
        assert!(same * 2000 < total, "{name}: 같은 글인데 {same}px 다름");
        svc.close(info.id);
    }
    eprintln!("{}", report.join("\n"));
}

#[test]
fn paragraph_rewrite_keeps_line_breaks() {
    let svc = service();
    let mut checked = 0;
    let mut report = Vec::new();
    for path in corpus() {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let bytes = std::fs::read(&path).unwrap();
        let info = svc.open(&path, None).unwrap();
        let base = svc.page_objects(info.id, 0).unwrap().to_base();
        let lines = blocks::lines(&base);
        let bs = blocks::blocks(&lines);
        let Some(block) = bs
            .iter()
            .filter(|b| b.lines.len() >= 3)
            .max_by_key(|b| b.lines.len())
        else {
            svc.close(info.id);
            continue;
        };
        let original = render(svc, info.id);
        let total = (original.w * original.h) as usize;
        let mut e = ContentEdits::new(base.clone());
        for &i in &block.lines {
            e.removed_texts
                .extend(lines[i as usize].objects.iter().copied());
        }
        let text = blocks::block_string(&lines, block);
        e.new_texts
            .push(blocks::block_text(&lines, block, "p", &text));
        let out = build(&bytes, e);
        svc.reload_from_bytes(info.id, &path, out, None, None)
            .unwrap();
        let same = diff(&original, &render(svc, info.id), None);
        report.push(format!(
            "{name:28} lines={} same={same:5} ({:.4}%)",
            block.lines.len(),
            same as f64 * 100.0 / total as f64
        ));
        assert!(
            same * 1000 < total,
            "{name}: 문단을 같은 글로 다시 썼는데 {same}px 다름"
        );
        checked += 1;
        svc.close(info.id);
    }
    eprintln!("{}", report.join("\n"));
    assert!(checked >= 15, "문단이 있는 문서 수: {checked}");
}

#[test]
#[ignore]
fn dump_lines() {
    let svc = service();
    let out = std::env::var("TSP_DUMP").unwrap();
    for path in corpus() {
        let name = path.file_stem().unwrap().to_string_lossy().into_owned();
        if !name.contains(&std::env::var("TSP_ONLY").unwrap_or_default()) {
            continue;
        }
        let bytes = std::fs::read(&path).unwrap();
        let info = svc.open(&path, None).unwrap();
        let base = svc.page_objects(info.id, 0).unwrap().to_base();
        let lines = blocks::lines(&base);
        for l in &lines {
            eprintln!(
                "{name}: {:?} size={} m={:?} objs={:?}",
                l.text, l.size, l.matrix, l.objects
            );
        }
        for b in blocks::blocks(&lines) {
            eprintln!("  block {:?} lh={} w={}", b.lines, b.line_height, b.width);
        }
        std::fs::write(
            format!("{out}/{name}-orig.png"),
            &*svc.render_png(info.id, 0, WIDTH).unwrap().png,
        )
        .unwrap();
        let bs = blocks::blocks(&lines);
        if let Some(block) = bs.iter().max_by_key(|b| b.lines.len()) {
            let mut e = ContentEdits::new(base.clone());
            for &i in &block.lines {
                e.removed_texts
                    .extend(lines[i as usize].objects.iter().copied());
            }
            let text = blocks::block_string(&lines, block);
            e.new_texts
                .push(blocks::block_text(&lines, block, "p", &text));
            let built = build(&bytes, e);
            std::fs::write(format!("{out}/{name}-edit.pdf"), &built).unwrap();
            svc.reload_from_bytes(info.id, &path, built, None, None)
                .unwrap();
            std::fs::write(
                format!("{out}/{name}-edit.png"),
                &*svc.render_png(info.id, 0, WIDTH).unwrap().png,
            )
            .unwrap();
        }
        svc.close(info.id);
    }
}

/// 페이지 공간 사각형 안 픽셀의 평균 밝기(0–255).
fn brightness(bmp: &Bitmap, b: [f32; 4], page_w: f32, page_h: f32) -> f32 {
    let [x0, y0, x1, y1] = to_px(b, page_w, page_h, bmp, -2.0);
    let (mut sum, mut n) = (0u64, 0u64);
    for y in y0..y1 {
        for x in x0..x1 {
            let i = ((y * bmp.w + x) * 4) as usize;
            sum += (bmp.rgba[i] as u64 + bmp.rgba[i + 1] as u64 + bmp.rgba[i + 2] as u64) / 3;
            n += 1;
        }
    }
    sum as f32 / n.max(1) as f32
}

fn png(w: u32, h: u32, rgba: [u8; 4]) -> Vec<u8> {
    let img = image::RgbaImage::from_pixel(w, h, image::Rgba(rgba));
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

#[test]
fn image_edits_move_replace_delete_and_insert() {
    use tsp_edit::{ImageData, ImageEdit, NewImage};
    let svc = service();
    let path = root().join("tests/corpus/edit/en-times.pdf");
    let bytes = std::fs::read(&path).unwrap();
    let info = svc.open(&path, None).unwrap();
    let (pw, ph) = (info.pages[0].width, info.pages[0].height);
    let base = svc.page_objects(info.id, 0).unwrap().to_base();
    assert_eq!(base.images.len(), 1);
    let m = base.images[0].matrix;
    let old = [m[4], m[5], m[4] + m[0], m[5] + m[3]];
    let original = render(svc, info.id);
    let ink = brightness(&original, old, pw, ph);
    assert!(ink < 230.0, "원래 이미지 자리는 어두워야 함: {ink}");
    let blank = [400.0, 100.0, 550.0, 160.0];
    assert!(brightness(&original, blank, pw, ph) > 250.0);

    let apply = |e: ContentEdits| {
        svc.reload_from_bytes(info.id, &path, build(&bytes, e), None, None)
            .unwrap();
        render(svc, info.id)
    };

    // 지우기
    let mut e = ContentEdits::new(base.clone());
    e.images.insert(0, ImageEdit::Delete);
    let b = apply(e);
    assert!(brightness(&b, old, pw, ph) > 250.0, "지운 자리는 비어야 함");

    // 옮기기·크기 바꾸기: 오른쪽 아래 빈 곳으로, 절반 크기
    let to = [150.0, 0.0, 0.0, 60.0, 400.0, 100.0];
    let mut e = ContentEdits::new(base.clone());
    e.images.insert(0, ImageEdit::Place { matrix: to });
    let b = apply(e);
    assert!(
        brightness(&b, old, pw, ph) > 250.0,
        "옮긴 뒤 원래 자리는 비어야 함"
    );
    assert!(
        brightness(&b, blank, pw, ph) < 230.0,
        "새 자리에 그려져야 함"
    );
    let objs = svc.page_objects(info.id, 0).unwrap();
    let got = objs.images[0].matrix;
    assert!(
        got.iter().zip(to).all(|(a, b)| (a - b).abs() < 0.01),
        "{got:?}"
    );

    // 바꾸기: 빨간 그림
    let mut e = ContentEdits::new(base.clone());
    let red = ImageData {
        bytes: Arc::new(png(8, 8, [255, 0, 0, 255])),
        pixel_width: 8,
        pixel_height: 8,
    };
    e.images.insert(
        0,
        ImageEdit::Replace {
            data: red,
            matrix: m,
        },
    );
    let b = apply(e);
    let [x0, y0, ..] = to_px(old, pw, ph, &b, -10.0);
    let i = ((y0 * b.w + x0) * 4) as usize;
    assert!(
        b.rgba[i] > 200 && b.rgba[i + 1] < 60,
        "빨갛게 바뀌어야 함: {:?}",
        &b.rgba[i..i + 4]
    );

    // 넣기: 반투명 파란 그림(SMask)
    let mut e = ContentEdits::new(base.clone());
    e.new_images.push(NewImage {
        id: "n".into(),
        data: ImageData {
            bytes: Arc::new(png(4, 4, [0, 0, 255, 128])),
            pixel_width: 4,
            pixel_height: 4,
        },
        matrix: [150.0, 0.0, 0.0, 60.0, 400.0, 100.0],
    });
    let b = apply(e);
    let [x0, y0, ..] = to_px(blank, pw, ph, &b, -10.0);
    let i = ((y0 * b.w + x0) * 4) as usize;
    let px = &b.rgba[i..i + 3];
    assert!(
        px[2] > 200 && px[0] > 90 && px[0] < 170,
        "반투명 파랑이어야 함: {px:?}"
    );
    assert_eq!(
        diff(&original, &b, Some(to_px(blank, pw, ph, &b, 2.0))),
        0,
        "다른 곳은 그대로"
    );
    svc.close(info.id);
}

#[test]
fn new_paragraph_text_wraps_and_extracts() {
    let svc = service();
    let path = root().join("tests/corpus/edit/ko-gothic.pdf");
    let bytes = std::fs::read(&path).unwrap();
    let info = svc.open(&path, None).unwrap();
    let base = svc.page_objects(info.id, 0).unwrap().to_base();
    let mut e = ContentEdits::new(base.clone());
    let text = "새로 넣은 문단입니다. 폭을 넘으면 낱말 사이에서 줄을 바꿉니다. Mixed English words wrap too.";
    e.new_texts.push(tsp_edit::NewText {
        id: "n".into(),
        text: text.into(),
        font: tsp_edit::FontStyle::default(),
        size: 14.0,
        color: [0.1, 0.2, 0.7],
        matrix: [1.0, 0.0, 0.0, 1.0, 72.0, 300.0],
        width: Some(200.0),
        line_height: None,
    });
    svc.reload_from_bytes(info.id, &path, build(&bytes, e), None, None)
        .unwrap();
    let objs = svc.page_objects(info.id, 0).unwrap().to_base();
    let lines = blocks::lines(&objs);
    let new: Vec<&Line> = lines
        .iter()
        .filter(|l| (l.size - 14.0).abs() < 0.01)
        .collect();
    assert!(new.len() >= 3, "여러 줄로 나뉘어야 함: {new:?}");
    for l in &new {
        assert!(blocks::line_width(l) <= 201.0, "폭 안: {l:?}");
        assert!((l.color[2] - 0.7).abs() < 0.02);
    }
    let joined: String = new
        .iter()
        .map(|l| l.text.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    assert_eq!(joined, text);
    svc.close(info.id);
}
