//! 손상 PDF 스모크 퍼징: 코퍼스를 무작위로 망가뜨려(비트 뒤집기·자르기·바이트 끼우기·구간 지우기)
//! 열기·렌더·텍스트·목차·객체, 그리고 lopdf 쪽 읽기·주석 저장·콘텐츠 해석이 패닉 없이 오류로 끝나는지 본다.
//!
//! `cargo fuzz`(nightly)를 쓰는 본격 퍼징 대신 결정적 난수로 매번 같은 입력을 만든다.
//! 반복 수는 `TSP_FUZZ_ROUNDS`(기본 40/파일)로 늘릴 수 있다.

use std::path::PathBuf;
use std::sync::OnceLock;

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

/// xorshift64*: 결정적 난수.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

fn mutate(src: &[u8], rng: &mut Rng) -> Vec<u8> {
    let mut b = src.to_vec();
    for _ in 0..1 + rng.below(4) {
        if b.is_empty() {
            break;
        }
        match rng.below(5) {
            // 비트 뒤집기 여러 개
            0 => {
                for _ in 0..1 + rng.below(16) {
                    let i = rng.below(b.len());
                    b[i] ^= 1 << rng.below(8);
                }
            }
            // 뒤를 잘라 냄(쓰다 만 파일)
            1 => {
                let n = rng.below(b.len());
                b.truncate(n.max(1));
            }
            // 구간 지우기
            2 => {
                let i = rng.below(b.len());
                let n = rng.below(256).min(b.len() - i);
                b.drain(i..i + n);
            }
            // 구조 문자 끼우기
            3 => {
                let junk: &[&[u8]] = &[
                    b"<<",
                    b">>",
                    b"[",
                    b"]",
                    b" 0 R",
                    b"endobj",
                    b"stream\n",
                    b"/Length 999999",
                    b"(",
                    b"\\",
                ];
                let i = rng.below(b.len());
                let j = junk[rng.below(junk.len())];
                b.splice(i..i, j.iter().copied());
            }
            // 숫자 키우기(길이·오프셋·개수)
            _ => {
                let i = rng.below(b.len());
                if b[i].is_ascii_digit() {
                    b.splice(i..i, b"99999999".iter().copied());
                }
            }
        }
    }
    b
}

#[test]
fn corrupted_files_never_panic() {
    let svc = service();
    let rounds: usize = std::env::var("TSP_FUZZ_ROUNDS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(40);
    let mut files: Vec<PathBuf> = [
        "basic-ko-en.pdf",
        "outline-10.pdf",
        "rotated-90.pdf",
        "pages-10.pdf",
        "encrypted-aes256.pdf",
        "form-basic.pdf",
    ]
    .iter()
    .map(|n| root().join("tests/corpus").join(n))
    .collect();
    for n in ["ko-mixed.pdf", "en-times.pdf", "ko-myungjo-image.pdf"] {
        files.push(root().join("tests/corpus/edit").join(n));
    }
    let dir = std::env::temp_dir().join(format!("tsp-fuzz-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (mut opened, mut total) = (0, 0);
    for (fi, path) in files.iter().enumerate() {
        let src = std::fs::read(path).unwrap();
        let pw = path
            .to_string_lossy()
            .contains("encrypted")
            .then_some("test1234");
        let mut rng = Rng(0x9E37_79B9_7F4A_7C15 ^ (fi as u64 + 1));
        for round in 0..rounds {
            let bytes = mutate(&src, &mut rng);
            total += 1;
            if std::env::var_os("TSP_FUZZ_TRACE").is_some() {
                eprintln!("case {fi}-{round}");
            }
            // 한 입력만 돌린다: TSP_FUZZ_ONLY=1-1615
            if std::env::var("TSP_FUZZ_ONLY").is_ok_and(|v| v != format!("{fi}-{round}")) {
                continue;
            }
            // 실패한 입력을 파일로 남겨 따로 재현한다: TSP_FUZZ_DUMP=1-1615
            if std::env::var("TSP_FUZZ_DUMP").is_ok_and(|v| v == format!("{fi}-{round}")) {
                let out = std::env::temp_dir().join(format!("tsp-fuzz-case-{fi}-{round}.pdf"));
                std::fs::write(&out, &bytes).unwrap();
                eprintln!("dumped {}", out.display());
                return;
            }
            let p = dir.join(format!("{fi}-{round}.pdf"));
            std::fs::write(&p, &bytes).unwrap();

            // PDFium 쪽
            if let Ok(info) = svc.open(&p, pw) {
                opened += 1;
                for page in 0..info.page_count.min(3) {
                    let _ = svc.render_png(info.id, page, 300);
                    let _ = svc.page_text(Priority::Control, info.id, page);
                    let _ = svc.page_objects(info.id, page);
                }
                let _ = svc.outline(info.id);
                svc.close(info.id);
            }

            // lopdf 쪽: 읽기, 주석 하나 넣어 저장, 콘텐츠 해석
            if let Ok(file) = tsp_annot::AnnotFile::load(bytes.clone(), pw) {
                let pages = file.identity_pages();
                let _ = file.build_with(
                    &pages,
                    file.annotations(),
                    Some(&tsp_annot::SaveInfo::default()),
                );
                let _ = file.export(
                    &pages,
                    file.annotations(),
                    &file.form_values(),
                    &Default::default(),
                );
                let _ = file.fields();
                // 워터마크·머리글/바닥글(지우기 포함)
                let started = std::time::Instant::now();
                let trace = |step: &str| {
                    if std::env::var_os("TSP_FUZZ_TRACE").is_some() {
                        eprintln!("  {step} at {:?}", started.elapsed());
                    }
                };
                trace("decor");
                let _ = file.existing_decor();
                trace("security");
                // 전체 다시 쓰기(가리기 뒤 저장·암호 변경)
                let _ = tsp_annot::security::apply(&bytes, pw, &tsp_annot::SecurityChange::Keep);
                let _ = tsp_annot::security::apply(&bytes, pw, &tsp_annot::SecurityChange::Remove);
                trace("compress");
                // 압축(이미지 다시 압축·중복 합치기)
                let _ = tsp_annot::compress::compress(&bytes, pw, tsp_annot::CompressLevel::High);
                let _ = file.build_full(
                    &pages,
                    file.annotations(),
                    &file.form_values(),
                    &fuzz_decor(),
                    None,
                );
                for slot in pages.iter().take(2) {
                    let _ = file.content_matches(slot, 0, 0);
                }
            }
            let _ = std::fs::remove_file(&p);
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
    eprintln!("손상 파일 {total}개 중 {opened}개는 PDFium이 열었다(패닉 없음)");
    assert!(total >= files.len() * rounds.min(1));
}

fn fuzz_decor() -> tsp_annot::Decor {
    use tsp_annot::{Decor, HeaderFooter, PageFilter, Rgb, Watermark};
    let black = Rgb {
        r: 0.0,
        g: 0.0,
        b: 0.0,
    };
    Decor {
        watermark: Some(Watermark {
            text: "DRAFT 초안".into(),
            image_path: None,
            image: None,
            size: 40.0,
            color: black,
            bold: false,
            opacity: 0.3,
            rotation: 45.0,
            scale: 0.5,
            tiled: true,
            behind: true,
            pages: PageFilter::All,
        }),
        header_footer: Some(HeaderFooter {
            slots: [
                String::new(),
                "{page}".into(),
                String::new(),
                String::new(),
                "{total}".into(),
                String::new(),
            ],
            size: 10.0,
            color: black,
            margin: 20.0,
            start: 1,
            date: String::new(),
            pages: PageFilter::Odd,
        }),
        strip_watermark: true,
        strip_header_footer: true,
    }
}
