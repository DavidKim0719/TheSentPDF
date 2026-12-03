//! 실제 libpdfium(vendor/pdfium)과 tests/corpus로 렌더 서비스를 검증한다.
//! 먼저 `scripts/fetch-pdfium.sh`와 `swift scripts/make-corpus.swift tests/corpus`가 필요하다.

use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::Instant;

use tsp_core::AppError;
use tsp_render::{DEFAULT_CACHE_BYTES, RenderService};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn corpus(name: &str) -> PathBuf {
    root().join("tests/corpus").join(name)
}

/// PDFium은 프로세스당 한 번만 바인딩할 수 있으므로 서비스를 테스트끼리 공유한다.
fn service() -> &'static RenderService {
    static SVC: OnceLock<RenderService> = OnceLock::new();
    SVC.get_or_init(|| {
        RenderService::start(&root().join("vendor/pdfium"), DEFAULT_CACHE_BYTES)
            .expect("vendor/pdfium/libpdfium.dylib 필요: scripts/fetch-pdfium.sh")
    })
}

#[test]
fn opens_and_renders_basic_document() {
    let svc = service();
    let info = svc.open(&corpus("basic-ko-en.pdf"), None).unwrap();
    assert_eq!(info.page_count, 2);
    assert_eq!(info.pages.len(), 2);
    assert!(info.pages[0].width > 500.0 && info.pages[0].height > 700.0);

    let page = svc.render_png(info.id, 0, 800).unwrap();
    assert_eq!(page.width, 800);
    let ratio = info.pages[0].height / info.pages[0].width;
    assert!((page.height as f32 - 800.0 * ratio).abs() <= 1.0);
    assert_eq!(&page.png[..8], b"\x89PNG\r\n\x1a\n");

    // 같은 요청은 캐시에서 같은 버퍼를 돌려준다.
    let again = svc.render_png(info.id, 0, 800).unwrap();
    assert!(std::sync::Arc::ptr_eq(&page.png, &again.png));

    assert_eq!(
        svc.render_png(info.id, 2, 800).unwrap_err(),
        AppError::PageOutOfRange(2)
    );
    svc.close(info.id);
    assert_eq!(
        svc.render_png(info.id, 1, 800).unwrap_err(),
        AppError::NoSuchDocument
    );
}

#[test]
fn encrypted_document_requires_password() {
    let svc = service();
    let path = corpus("encrypted-aes256.pdf");
    assert_eq!(
        svc.open(&path, None).unwrap_err(),
        AppError::PasswordRequired
    );
    assert_eq!(
        svc.open(&path, Some("wrong")).unwrap_err(),
        AppError::WrongPassword
    );
    let info = svc.open(&path, Some("test1234")).unwrap();
    assert!(info.page_count >= 1);
    svc.render_png(info.id, 0, 400).unwrap();
    svc.close(info.id);
}

#[test]
fn damaged_and_missing_files_return_errors() {
    let svc = service();
    let dir = std::env::temp_dir().join(format!("tsp-render-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();

    let garbage = dir.join("garbage.pdf");
    std::fs::write(&garbage, b"%PDF-1.7\nthis is not a pdf\n").unwrap();
    assert!(matches!(svc.open(&garbage, None), Err(AppError::Pdf(_))));

    // 원본을 반으로 자른 파일: PDFium이 복구해 열거나 오류를 내되, 죽지 않아야 한다.
    let bytes = std::fs::read(corpus("basic-ko-en.pdf")).unwrap();
    let truncated = dir.join("truncated.pdf");
    std::fs::write(&truncated, &bytes[..bytes.len() / 2]).unwrap();
    if let Ok(info) = svc.open(&truncated, None) {
        for p in 0..info.page_count {
            let _ = svc.render_png(info.id, p, 300);
        }
        svc.close(info.id);
    }

    assert!(matches!(
        svc.open(&dir.join("nope.pdf"), None),
        Err(AppError::Io(_))
    ));
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn large_document_opens_fast() {
    let svc = service();
    let t = Instant::now();
    let info = svc.open(&corpus("long-500.pdf"), None).unwrap();
    svc.render_png(info.id, 0, 1240).unwrap();
    let first_screen = t.elapsed();
    assert_eq!(info.page_count, 500);
    eprintln!("long-500: 열기+첫 페이지 렌더 {first_screen:?}");
    // 완료 기준은 1초. 디버그 빌드·CI 편차를 감안해 테스트는 3초로 둔다.
    assert!(first_screen.as_secs_f32() < 3.0, "{first_screen:?}");

    // 여러 스레드에서 동시에 요청해도 순서와 무관하게 모두 성공한다.
    let handles: Vec<_> = (0..16)
        .map(|i| {
            let svc = svc.clone();
            std::thread::spawn(move || svc.render_png(info.id, i * 30, 600).map(|p| p.width))
        })
        .collect();
    for h in handles {
        assert_eq!(h.join().unwrap().unwrap(), 600);
    }
    svc.close(info.id);
}

/// 레티나 폭(2304px) 한 페이지의 렌더+PNG 인코딩 시간. 빈 페이지 노출(< 200ms) 판단용.
/// `cargo test --release -p tsp-render --test render retina -- --nocapture`
#[test]
fn retina_page_render_time() {
    let svc = service();
    let info = svc.open(&corpus("long-500.pdf"), None).unwrap();
    let mut times = Vec::new();
    for p in 100..110 {
        let t = Instant::now();
        svc.render_png(info.id, p, 2304).unwrap();
        times.push(t.elapsed().as_secs_f32() * 1000.0);
    }
    times.sort_by(f32::total_cmp);
    eprintln!(
        "2304px 렌더+인코딩: 중앙값 {:.1}ms, 최대 {:.1}ms",
        times[5], times[9]
    );
    svc.close(info.id);
}
