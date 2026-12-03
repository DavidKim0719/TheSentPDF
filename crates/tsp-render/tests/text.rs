//! 텍스트 추출·목차·검색 속도. vendor/pdfium과 tests/corpus가 필요하다.

use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::Instant;

use tsp_render::{DEFAULT_CACHE_BYTES, Priority, RenderService};
use tsp_text::{SearchOptions, find_all};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn corpus(name: &str) -> PathBuf {
    root().join("tests/corpus").join(name)
}

fn service() -> &'static RenderService {
    static SVC: OnceLock<RenderService> = OnceLock::new();
    SVC.get_or_init(|| {
        RenderService::start(&root().join("vendor/pdfium"), DEFAULT_CACHE_BYTES).unwrap()
    })
}

#[test]
fn extracts_mixed_korean_english_in_reading_order() {
    let svc = service();
    let info = svc.open(&corpus("basic-ko-en.pdf"), None).unwrap();
    let t = svc.page_text(Priority::Visible, info.id, 0).unwrap();

    assert_eq!(t.text.chars().count(), t.boxes.len());
    let line = "첫 번째 문단입니다. 한글과 English가 섞인 문장입니다.";
    let m = find_all(&t, line, SearchOptions::default());
    assert_eq!(m.len(), 1, "{:?}", t.text);
    assert_eq!(t.copy_text(m[0].start, m[0].end), line);

    // 줄 순서가 원문과 같다.
    let a = t.text.find("첫 번째").unwrap();
    let b = t.text.find("두 번째").unwrap();
    let c = t.text.find("Third line").unwrap();
    assert!(a < b && b < c);

    // 모든 글자 사각형은 0–1 안이고, 제목은 페이지 위쪽에 있다.
    for r in t.boxes.iter().filter(|r| !r.is_empty()) {
        assert!(
            r.x0 >= 0.0 && r.x1 <= 1.0 && r.y0 >= 0.0 && r.y1 <= 1.0,
            "{r:?}"
        );
    }
    let title = find_all(&t, "TheSentPDF 테스트 문서", SearchOptions::default())[0];
    let rects = t.range_rects(title.start, title.end);
    assert_eq!(rects.len(), 1);
    assert!(rects[0].y0 < 0.2 && rects[0].x0 < 0.3, "{:?}", rects[0]);

    assert_eq!(find_all(&t, "바나나", SearchOptions::default()).len(), 1);
    assert_eq!(find_all(&t, "APPLE", SearchOptions::default()).len(), 1);
    svc.close(info.id);
}

#[test]
fn rotated_page_boxes_follow_display_orientation() {
    let svc = service();
    let info = svc.open(&corpus("rotated-90.pdf"), None).unwrap();
    // 90° 회전: 화면 기준으로 가로가 더 길다.
    assert!(info.pages[0].width > info.pages[0].height);
    let t = svc.page_text(Priority::Visible, info.id, 0).unwrap();
    let m = find_all(&t, "TheSentPDF", SearchOptions::default())[0];
    let rects = t.range_rects(m.start, m.end);
    let r = rects.iter().copied().reduce(|a, b| a.union(&b)).unwrap();
    // 시계 방향 90°: 원래 위쪽 왼편의 제목은 화면 오른쪽 위로 가고, 글자는 위→아래로 흐른다.
    assert!(r.x0 > 0.7, "{r:?}");
    assert!(r.y1 - r.y0 > r.x1 - r.x0, "{r:?}");
    svc.close(info.id);
}

#[test]
fn reads_outline_tree() {
    let svc = service();
    let info = svc.open(&corpus("outline-10.pdf"), None).unwrap();
    let outline = svc.outline(info.id).unwrap();
    assert_eq!(outline.len(), 2);
    assert_eq!(outline[0].title, "1부: 시작");
    assert_eq!(outline[0].page, Some(0));
    assert_eq!(outline[0].children.len(), 2);
    assert_eq!(outline[0].children[1].title, "2장 Details");
    assert_eq!(outline[0].children[1].page, Some(3));
    assert_eq!(outline[1].children[0].page, Some(9));
    svc.close(info.id);

    let plain = svc.open(&corpus("pages-10.pdf"), None).unwrap();
    assert!(svc.outline(plain.id).unwrap().is_empty());
    svc.close(plain.id);
}

/// 완료 기준: 1,000페이지 문서에서 검색 첫 결과 < 300ms.
/// `cargo test --release -p tsp-render --test text search_speed -- --nocapture`
#[test]
fn search_speed_on_1000_pages() {
    let svc = service();
    let info = svc.open(&corpus("long-1000.pdf"), None).unwrap();
    assert_eq!(info.page_count, 1000);

    // 색인이 없는 상태에서, 뒤쪽 페이지에만 있는 단어의 첫 결과까지.
    let t0 = Instant::now();
    let mut first = None;
    for p in 0..info.page_count {
        let text = svc.page_text(Priority::Background, info.id, p).unwrap();
        if !find_all(&text, "300-1 성능", SearchOptions::default()).is_empty() {
            first = Some((p, t0.elapsed()));
            break;
        }
    }
    let (page, t_first) = first.expect("300페이지에서 찾아야 함");
    assert_eq!(page, 299);

    // 전체 색인 후 문서 전체 검색.
    let t1 = Instant::now();
    for p in 0..info.page_count {
        svc.page_text(Priority::Background, info.id, p).unwrap();
    }
    let t_index = t1.elapsed() + t_first;
    let t2 = Instant::now();
    let mut hits = 0;
    for p in 0..info.page_count {
        let text = svc.page_text(Priority::Background, info.id, p).unwrap();
        hits += find_all(&text, "lazy dog", SearchOptions::default()).len();
    }
    let t_search = t2.elapsed();
    eprintln!(
        "1000p: 300페이지 첫 결과 {t_first:?}, 전체 색인 {t_index:?}, 색인 후 전체 검색 {t_search:?} ({hits}건)"
    );
    assert!(hits >= 1000);
    svc.close(info.id);
}
