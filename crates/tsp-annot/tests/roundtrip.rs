//! 저장 → 다시 읽기 왕복. qpdf가 있으면 구조 검사(`qpdf --check`)도 한다.

use std::path::PathBuf;
use std::process::Command;

use tsp_annot::{AnnotFile, AnnotKind, Annotation, History, Op, Point, Quad, Rect, Rgb, SaveInfo};

fn corpus(name: &str) -> Vec<u8> {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/corpus")
        .join(name);
    std::fs::read(p).unwrap()
}

fn qpdf_check(bytes: &[u8], password: Option<&str>) {
    let dir = std::env::temp_dir().join(format!("tsp-annot-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("{:x}.pdf", bytes.len()));
    std::fs::write(&path, bytes).unwrap();
    let mut cmd = Command::new("qpdf");
    if let Some(pw) = password {
        cmd.arg(format!("--password={pw}"));
    }
    match cmd.arg("--check").arg(&path).output() {
        Ok(out) => assert!(
            out.status.success(),
            "qpdf --check 실패:\n{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        ),
        Err(_) => eprintln!("qpdf 없음: 구조 검사 생략"),
    }
    std::fs::remove_file(&path).ok();
}

fn annot(id: &str, page: u32, kind: AnnotKind, color: Rgb) -> Annotation {
    Annotation {
        id: id.into(),
        page,
        kind,
        color,
        opacity: 1.0,
        contents: String::new(),
        author: Some("테스터".into()),
    }
}

/// 8종 주석(값은 소수 셋째 자리에서 정확히 표현되는 수만 쓴다).
fn all_kinds() -> Vec<Annotation> {
    let line = Rect::new(72.0, 700.0, 300.0, 714.0);
    let blue = Rgb {
        r: 0.0,
        g: 0.25,
        b: 1.0,
    };
    let mut v = vec![
        annot(
            "hl",
            0,
            AnnotKind::Highlight {
                quads: vec![Quad::from_pdf_rect(&line)],
            },
            Rgb::YELLOW,
        ),
        annot(
            "ul",
            0,
            AnnotKind::Underline {
                quads: vec![Quad::from_pdf_rect(&Rect::new(72.0, 680.0, 200.0, 694.0))],
            },
            blue,
        ),
        annot(
            "so",
            0,
            AnnotKind::StrikeOut {
                quads: vec![Quad::from_pdf_rect(&Rect::new(72.0, 660.0, 200.0, 674.0))],
            },
            Rgb::RED,
        ),
        annot(
            "ink",
            1,
            AnnotKind::Ink {
                strokes: vec![
                    vec![
                        Point::new(100.0, 400.0),
                        Point::new(150.0, 450.0),
                        Point::new(200.0, 400.0),
                    ],
                    vec![Point::new(250.0, 400.0)],
                ],
                width: 2.5,
            },
            Rgb::RED,
        ),
        annot(
            "sq",
            1,
            AnnotKind::Square {
                rect: Rect::new(100.0, 200.0, 250.0, 300.0),
                width: 2.0,
                fill: None,
            },
            blue,
        ),
        annot(
            "ci",
            1,
            AnnotKind::Circle {
                rect: Rect::new(300.0, 200.0, 400.0, 300.0),
                width: 1.0,
                fill: Some(Rgb::YELLOW),
            },
            Rgb::BLACK,
        ),
        annot(
            "ft",
            1,
            AnnotKind::FreeText {
                rect: Rect::new(100.0, 600.0, 400.0, 660.0),
                font_size: 14.0,
            },
            blue,
        ),
        annot(
            "nt",
            0,
            AnnotKind::Note {
                at: Point::new(500.0, 750.0),
            },
            Rgb::YELLOW,
        ),
    ];
    v[6].contents = "텍스트 상자: 한글과 English".into();
    v[7].contents = "메모 내용".into();
    v[0].contents = "하이라이트 메모".into();
    v[3].opacity = 0.5;
    v
}

#[test]
fn writes_all_kinds_and_reads_them_back() {
    let original = corpus("basic-ko-en.pdf");
    let file = AnnotFile::load(original.clone(), None).unwrap();
    assert!(file.annotations().is_empty());

    let wanted = all_kinds();
    let out = file.build(&wanted, Some(&SaveInfo::default())).unwrap();

    // 증분 업데이트: 원본 바이트가 그대로 앞에 있다.
    assert!(out.len() > original.len());
    assert_eq!(&out[..original.len()], &original[..]);
    qpdf_check(&out, None);

    let again = AnnotFile::load(out.clone(), None).unwrap();
    let mut got = again.annotations().to_vec();
    got.sort_by(|a, b| a.id.cmp(&b.id));
    let mut want = wanted.clone();
    want.sort_by(|a, b| a.id.cmp(&b.id));
    assert_eq!(got.len(), 8);
    for (g, w) in got.iter().zip(&want) {
        // 메모의 /Rect는 아이콘 크기로 다시 계산되므로 위치만 비교한다.
        assert_eq!(g, w, "{}", w.id);
    }

    // 모든 주석에 외관 스트림이 있다.
    let text = String::from_utf8_lossy(&out[original.len()..]);
    assert_eq!(text.matches("/Subtype/Form").count(), 8, "{text}");
    assert!(text.contains("/Producer(TheSentPDF)"));
    // 자유 텍스트의 글은 내장 서브셋 글꼴(Identity-H, 글꼴 파일 포함)로 쓴다.
    assert!(
        !text.contains("/UniKS-UCS2-H"),
        "비내장 한국어 글꼴을 쓰지 않음"
    );
    assert!(
        text.contains("/Identity-H") && text.contains("/FontFile"),
        "{text}"
    );
}

#[test]
fn edits_and_deletes_existing_annotations_without_touching_others() {
    let file = AnnotFile::load(corpus("basic-ko-en.pdf"), None).unwrap();
    let saved = file.build(&all_kinds(), None).unwrap();
    let file = AnnotFile::load(saved.clone(), None).unwrap();

    let mut h = History::new(file.annotations().to_vec());
    let before = h.get("sq").unwrap().clone();
    let mut after = before.clone();
    after.color = Rgb::RED;
    assert!(h.apply(Op::Update { before, after }));
    let ink = h.get("ink").unwrap().clone();
    assert!(h.apply(Op::Remove(ink)));
    assert!(h.is_dirty());

    let out = file.build(h.items(), None).unwrap();
    assert_eq!(&out[..saved.len()], &saved[..]);
    qpdf_check(&out, None);

    let again = AnnotFile::load(out, None).unwrap();
    assert_eq!(again.annotations().len(), 7);
    assert!(again.annotations().iter().all(|a| a.id != "ink"));
    assert_eq!(
        again
            .annotations()
            .iter()
            .find(|a| a.id == "sq")
            .unwrap()
            .color,
        Rgb::RED
    );
}

#[test]
fn unchanged_document_is_returned_as_is() {
    let original = corpus("pages-10.pdf");
    let file = AnnotFile::load(original.clone(), None).unwrap();
    assert_eq!(file.build(&[], None).unwrap(), original);
}

#[test]
fn encrypted_document_roundtrip() {
    let original = corpus("encrypted-aes256.pdf");
    let file = AnnotFile::load(original.clone(), Some("test1234")).unwrap();
    let a = all_kinds().into_iter().take(1).collect::<Vec<_>>();
    let out = file.build(&a, None).unwrap();
    assert_eq!(&out[..original.len()], &original[..]);
    qpdf_check(&out, Some("test1234"));
    let again = AnnotFile::load(out, Some("test1234")).unwrap();
    assert_eq!(again.annotations().len(), 1);
    assert_eq!(again.annotations()[0].contents, "하이라이트 메모");
}

#[test]
fn rejects_annotations_on_missing_pages() {
    let file = AnnotFile::load(corpus("basic-ko-en.pdf"), None).unwrap();
    let mut a = all_kinds();
    a[0].page = 9;
    assert!(file.build(&a, None).is_err());
}
