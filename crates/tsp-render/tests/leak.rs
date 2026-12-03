//! 누수 점검(Instruments 대신): 열기·렌더·텍스트·객체·편집 저장 다시 불러오기·닫기를 반복하며
//! 프로세스 메모리(RSS)가 계속 늘지 않는지 본다. 오래 걸리므로 손으로 돌린다:
//!   cargo test --release -p tsp-render --test leak -- --ignored --nocapture

use std::path::PathBuf;
use std::sync::Arc;

use tsp_render::{Priority, RenderService};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn rss_mb() -> f64 {
    let out = std::process::Command::new("ps")
        .args(["-o", "rss=", "-p", &std::process::id().to_string()])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout)
        .trim()
        .parse::<f64>()
        .unwrap()
        / 1024.0
}

#[test]
#[ignore]
fn repeated_open_render_edit_close_does_not_grow() {
    // 렌더 캐시가 커지는 것과 누수를 가르려고 캐시를 작게 둔다.
    let svc = RenderService::start(&root().join("vendor/pdfium"), 8 << 20).unwrap();
    let path = root().join("tests/corpus/edit/ko-mixed.pdf");
    let bytes = std::fs::read(&path).unwrap();
    let cycle = |svc: &RenderService| {
        let info = svc.open(&path, None).unwrap();
        let _ = svc.render_png(info.id, 0, 1200).unwrap();
        let _ = svc.page_text(Priority::Control, info.id, 0).unwrap();
        let base = svc.page_objects(info.id, 0).unwrap().to_base();
        let lines = tsp_edit::blocks::lines(&base);
        let mut e = tsp_edit::ContentEdits::new(base);
        e.removed_texts.extend(lines[1].objects.iter().copied());
        e.new_texts.push(tsp_edit::blocks::line_text(
            &lines[1],
            "t",
            "고친 줄 edited",
        ));
        let file = tsp_annot::AnnotFile::load(bytes.clone(), None).unwrap();
        let mut pages = file.identity_pages();
        pages[0].content = Some(Arc::new(e));
        let out = file.build_with(&pages, file.annotations(), None).unwrap();
        svc.reload_from_bytes(info.id, &path, out, None, None)
            .unwrap();
        let _ = svc.render_png(info.id, 0, 1200).unwrap();
        svc.close(info.id);
    };
    for _ in 0..50 {
        cycle(&svc); // 데우기(글꼴 캐시·할당자 풀)
    }
    let warm = rss_mb();
    let mut samples = Vec::new();
    for round in 0..6 {
        for _ in 0..100 {
            cycle(&svc);
        }
        samples.push(rss_mb());
        eprintln!(
            "{}회 뒤 RSS {:.1}MB",
            50 + (round + 1) * 100,
            samples.last().unwrap()
        );
    }
    let growth = samples.last().unwrap() - warm;
    // 뒤쪽 300회의 기울기(100회당 증가량): 데우기·할당자 반환이 끝난 구간
    let slope = (samples[5] - samples[2]) / 3.0;
    assert!(
        samples.iter().all(|&m| m < warm + 64.0),
        "데운 뒤보다 64MB 넘게 커짐: {samples:?}"
    );
    eprintln!(
        "데운 뒤 {warm:.1}MB → {:.1}MB (+{growth:.1}MB), 후반 100회당 {slope:+.2}MB",
        samples[5]
    );
    assert!(
        slope < 2.0,
        "반복할수록 메모리가 계속 는다: 100회당 {slope:.2}MB"
    );
}
