//! 페이지 구성 저장: 순서·회전·삭제·빈 페이지·가져오기(병합)·내보내기. qpdf가 있으면 구조 검사도 한다.

use std::path::PathBuf;
use std::process::Command;
use std::time::Instant;

use lopdf::{Dictionary, Document, Object, ObjectId, StringFormat};
use tsp_annot::pages::{delete_pages, insert_pages, move_pages, rotate_pages, subset};
use tsp_annot::{AnnotFile, AnnotKind, Annotation, Layout, PageSlot, PageSource, Point, Rgb};

fn corpus(name: &str) -> Vec<u8> {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/corpus")
        .join(name);
    std::fs::read(p).unwrap()
}

fn qpdf_check(bytes: &[u8], password: Option<&str>) {
    let dir = std::env::temp_dir().join(format!("tsp-pages-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!(
        "{:x}-{}.pdf",
        bytes.len(),
        bytes.iter().take(4096).map(|b| *b as u64).sum::<u64>()
    ));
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

fn page_ids(bytes: &[u8], password: Option<&str>) -> (Document, Vec<ObjectId>) {
    let opts = match password {
        Some(p) => lopdf::LoadOptions::with_password(p),
        None => lopdf::LoadOptions::default(),
    };
    let doc = Document::load_mem_with_options(bytes, opts).unwrap();
    let ids = doc.get_pages().into_values().collect();
    (doc, ids)
}

fn note(id: &str, page: u32) -> Annotation {
    Annotation {
        id: id.into(),
        page,
        kind: AnnotKind::Note {
            at: Point::new(50.0, 700.0),
        },
        color: Rgb::YELLOW,
        opacity: 1.0,
        contents: id.into(),
        author: None,
    }
}

fn layout(file: &AnnotFile, annotations: Vec<Annotation>) -> Layout {
    Layout {
        pages: file.identity_pages(),
        annotations,
    }
}

#[test]
fn reorder_rotate_delete_and_insert_blank() {
    let original = corpus("pages-10.pdf");
    let file = AnnotFile::load(original.clone(), None).unwrap();
    let (_, orig_ids) = page_ids(&original, None);

    let l = layout(&file, vec![note("on3", 3), note("on8", 8)]);
    let l = move_pages(&l, &[3], 0); // 3,0,1,2,4,...
    let l = rotate_pages(&l, &[0], 90);
    let l = delete_pages(&l, &[9]).unwrap(); // 원래 9번 삭제
    let blank = PageSlot {
        source: PageSource::Blank {
            width: 300.0,
            height: 400.0,
        },
        rotate: 0,
        content: None,
        ocr: None,
    };
    let l = insert_pages(&l, 1, &[blank]);

    let out = file.build_with(&l.pages, &l.annotations, None).unwrap();
    assert_eq!(&out[..original.len()], &original[..], "증분 업데이트");
    qpdf_check(&out, None);

    let (doc, ids) = page_ids(&out, None);
    assert_eq!(ids.len(), 10);
    // 원래 페이지 객체는 번호가 그대로다.
    assert_eq!(ids[0], orig_ids[3]);
    assert_eq!(ids[2], orig_ids[0]);
    assert_eq!(ids[9], orig_ids[8]);
    assert!(!ids.contains(&orig_ids[9]));
    // 회전, 빈 페이지 크기
    let p0 = doc.get_dictionary(ids[0]).unwrap();
    assert_eq!(p0.get(b"Rotate").unwrap().as_i64().unwrap(), 90);
    let p1 = doc.get_dictionary(ids[1]).unwrap();
    let mb: Vec<f32> = p1
        .get(b"MediaBox")
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .map(|o| o.as_float().unwrap())
        .collect();
    assert_eq!(mb, vec![0.0, 0.0, 300.0, 400.0]);
    // 물려받는 속성이 페이지에 들어갔다
    assert!(p0.has(b"MediaBox") && p0.has(b"Resources"));

    // 주석은 페이지를 따라갔다
    let again = AnnotFile::load(out, None).unwrap();
    let mut got: Vec<(String, u32)> = again
        .annotations()
        .iter()
        .map(|a| (a.contents.clone(), a.page))
        .collect();
    got.sort();
    assert_eq!(got, vec![("on3".into(), 0), ("on8".into(), 9)]);
}

#[test]
fn annotations_on_deleted_pages_disappear_and_others_survive_reorder() {
    // 먼저 주석이 있는 파일을 만든다.
    let file = AnnotFile::load(corpus("pages-10.pdf"), None).unwrap();
    let saved = file
        .build(&[note("a", 1), note("b", 2), note("c", 5)], None)
        .unwrap();
    let file = AnnotFile::load(saved.clone(), None).unwrap();
    let l = layout(&file, file.annotations().to_vec());
    let l = delete_pages(&l, &[2]).unwrap();
    let l = move_pages(&l, &[0], 9); // 원래 0번을 맨 뒤로
    // 남은 주석 하나는 내용도 바꾼다
    let mut l = l;
    let a = l
        .annotations
        .iter_mut()
        .find(|a| a.contents == "a")
        .unwrap();
    a.contents = "a2".into();

    let out = file.build_with(&l.pages, &l.annotations, None).unwrap();
    qpdf_check(&out, None);
    let again = AnnotFile::load(out, None).unwrap();
    let mut got: Vec<(String, u32)> = again
        .annotations()
        .iter()
        .map(|a| (a.contents.clone(), a.page))
        .collect();
    got.sort();
    // 원래 1→0, 5→3(2 삭제, 0이 뒤로)
    assert_eq!(got, vec![("a2".into(), 0), ("c".into(), 3)]);
}

/// outline-10.pdf에 이름 있는 목적지로 가는 링크와 GoTo 링크를 붙인 파일.
fn with_links() -> Vec<u8> {
    let mut doc = Document::load_mem(&corpus("outline-10.pdf")).unwrap();
    let pages: Vec<ObjectId> = doc.get_pages().into_values().collect();
    // /Names /Dests 이름 트리: "chap7" → 7번째 페이지
    let dests = doc.add_object(Dictionary::from_iter(vec![(
        "Names",
        Object::Array(vec![
            Object::String(b"chap7".to_vec(), StringFormat::Literal),
            Object::Array(vec![
                Object::Reference(pages[6]),
                Object::Name(b"Fit".to_vec()),
            ]),
        ]),
    )]));
    let names = doc.add_object(Dictionary::from_iter(vec![(
        "Dests",
        Object::Reference(dests),
    )]));
    doc.catalog_mut()
        .unwrap()
        .set("Names", Object::Reference(names));
    let link = |dest: (&str, Object)| -> Dictionary {
        let mut d = Dictionary::new();
        d.set("Type", Object::Name(b"Annot".to_vec()));
        d.set("Subtype", Object::Name(b"Link".to_vec()));
        d.set(
            "Rect",
            Object::Array(vec![10.into(), 10.into(), 100.into(), 30.into()]),
        );
        d.set(dest.0, dest.1);
        d
    };
    let l1 = doc.add_object(link((
        "Dest",
        Object::String(b"chap7".to_vec(), StringFormat::Literal),
    )));
    let mut action = Dictionary::new();
    action.set("S", Object::Name(b"GoTo".to_vec()));
    action.set(
        "D",
        Object::Array(vec![
            Object::Reference(pages[2]),
            Object::Name(b"Fit".to_vec()),
        ]),
    );
    let l2 = doc.add_object(link(("A", Object::Dictionary(action))));
    doc.get_dictionary_mut(pages[0]).unwrap().set(
        "Annots",
        Object::Array(vec![Object::Reference(l1), Object::Reference(l2)]),
    );
    let mut out = Vec::new();
    doc.save_to(&mut out).unwrap();
    out
}

/// 객체에서 페이지 참조를 따라간다(배열의 첫 원소).
fn dest_page(doc: &Document, dest: &Object) -> Option<ObjectId> {
    let arr = match dest {
        Object::Reference(r) => doc.get_object(*r).ok()?.as_array().ok()?.clone(),
        Object::Array(a) => a.clone(),
        _ => return None,
    };
    arr.first()?.as_reference().ok()
}

#[test]
fn merge_keeps_outline_and_links() {
    let base = corpus("basic-ko-en.pdf");
    let mut file = AnnotFile::load(base.clone(), None).unwrap();
    let (fno, n) = file
        .import(&with_links(), None, Some("부록".into()))
        .unwrap();
    assert_eq!(n, 10);
    let l = layout(&file, vec![]);
    let new: Vec<PageSlot> = (0..n)
        .map(|index| PageSlot {
            source: PageSource::Imported { file: fno, index },
            rotate: 0,
            content: None,
            ocr: None,
        })
        .collect();
    let l = insert_pages(&l, 2, &new);
    let out = file.build_with(&l.pages, &l.annotations, None).unwrap();
    qpdf_check(&out, None);

    let (doc, ids) = page_ids(&out, None);
    assert_eq!(ids.len(), 12);
    let live: std::collections::HashSet<_> = ids.iter().copied().collect();

    // 목차: 맨 끝에 "부록", 그 아래 원래 목차, 목적지는 가져온 페이지
    let cat = doc.catalog().unwrap();
    let root = doc
        .get_dictionary(cat.get(b"Outlines").unwrap().as_reference().unwrap())
        .unwrap();
    let wrapper = doc
        .get_dictionary(root.get(b"Last").unwrap().as_reference().unwrap())
        .unwrap();
    assert_eq!(
        tsp_annot::pdf::decode_text(wrapper.get(b"Title").unwrap().as_str().unwrap()),
        "부록"
    );
    assert_eq!(dest_page(&doc, wrapper.get(b"Dest").unwrap()), Some(ids[2]));
    let mut item = wrapper.get(b"First").unwrap().as_reference().ok();
    let mut count = 0;
    while let Some(id) = item {
        let d = doc.get_dictionary(id).unwrap();
        if let Ok(dest) = d.get(b"Dest") {
            let p = dest_page(&doc, dest).expect("목적지 페이지");
            assert!(live.contains(&p), "목차가 살아 있는 페이지를 가리켜야 함");
        }
        count += 1;
        item = d.get(b"Next").and_then(|o| o.as_reference()).ok();
    }
    assert!(count > 0);

    // 링크: 이름 있는 목적지는 명시적 목적지로 바뀌어 가져온 7번째 페이지(전체 9번째)를 가리킨다.
    let annots = doc
        .get_dictionary(ids[2])
        .unwrap()
        .get(b"Annots")
        .unwrap()
        .as_array()
        .unwrap()
        .clone();
    let l1 = doc
        .get_dictionary(annots[0].as_reference().unwrap())
        .unwrap();
    assert_eq!(dest_page(&doc, l1.get(b"Dest").unwrap()), Some(ids[2 + 6]));
    let l2 = doc
        .get_dictionary(annots[1].as_reference().unwrap())
        .unwrap();
    let action = l2.get(b"A").unwrap().as_dict().unwrap();
    assert_eq!(dest_page(&doc, action.get(b"D").unwrap()), Some(ids[2 + 2]));
}

#[test]
fn partial_import_cuts_links_to_pages_left_behind() {
    let mut file = AnnotFile::load(corpus("basic-ko-en.pdf"), None).unwrap();
    let (fno, _) = file.import(&with_links(), None, None).unwrap();
    let l = layout(&file, vec![]);
    let l = insert_pages(
        &l,
        2,
        &[PageSlot {
            source: PageSource::Imported {
                file: fno,
                index: 0,
            },
            rotate: 0,
            content: None,
            ocr: None,
        }],
    );
    let out = file.build_with(&l.pages, &l.annotations, None).unwrap();
    qpdf_check(&out, None);
    let (doc, ids) = page_ids(&out, None);
    assert_eq!(ids.len(), 3);
    // 다른 페이지가 딸려 오지 않았다: 문서의 Page 객체는 원본 2 + 가져온 1
    let page_objs = doc
        .objects
        .iter()
        .filter(|(id, o)| {
            o.as_dict()
                .ok()
                .and_then(|d| d.get(b"Type").ok())
                .and_then(|t| t.as_name().ok())
                == Some(b"Page")
                && doc.get_dictionary(**id).is_ok()
        })
        .count();
    assert_eq!(page_objs, 3);
}

#[test]
fn export_subset_is_compact_and_unencrypted() {
    let original = corpus("encrypted-aes256.pdf");
    let file = AnnotFile::load(original, Some("test1234")).unwrap();
    let l = layout(&file, vec![note("x", 0)]);
    let s = subset(&l, &[0]);
    let out = file
        .export(
            &s.pages,
            &s.annotations,
            &Default::default(),
            &Default::default(),
        )
        .unwrap();
    qpdf_check(&out, None);
    let (doc, ids) = page_ids(&out, None);
    assert_eq!(ids.len(), 1);
    assert!(!doc.trailer.has(b"Encrypt"));
    let again = AnnotFile::load(out, None).unwrap();
    assert_eq!(again.annotations().len(), 1);

    // 긴 문서에서 몇 쪽만 뽑으면 작아진다.
    let long = corpus("long-500.pdf");
    let file = AnnotFile::load(long.clone(), None).unwrap();
    let s = subset(&layout(&file, vec![]), &[0, 1, 2]);
    let out = file
        .export(
            &s.pages,
            &s.annotations,
            &Default::default(),
            &Default::default(),
        )
        .unwrap();
    qpdf_check(&out, None);
    assert_eq!(page_ids(&out, None).1.len(), 3);
    assert!(
        out.len() < long.len() / 4,
        "{} vs {}",
        out.len(),
        long.len()
    );
}

#[test]
fn merge_three_files_1500_pages_under_5s() {
    let t = Instant::now();
    let mut file = AnnotFile::load(corpus("long-1000.pdf"), None).unwrap();
    let mut l = layout(&file, vec![]);
    for name in ["long-500.pdf", "outline-10.pdf"] {
        let (fno, n) = file.import(&corpus(name), None, Some(name.into())).unwrap();
        let new: Vec<PageSlot> = (0..n)
            .map(|index| PageSlot {
                source: PageSource::Imported { file: fno, index },
                rotate: 0,
                content: None,
                ocr: None,
            })
            .collect();
        let at = l.pages.len() as u32;
        l = insert_pages(&l, at, &new);
    }
    let out = file.build_with(&l.pages, &l.annotations, None).unwrap();
    let elapsed = t.elapsed();
    eprintln!("병합 1510쪽: {elapsed:?}, {} bytes", out.len());
    assert_eq!(page_ids(&out, None).1.len(), 1510);
    qpdf_check(&out, None);
    assert!(elapsed.as_secs_f32() < 5.0);
}

#[test]
fn encrypted_document_page_ops() {
    let original = corpus("encrypted-aes256.pdf");
    let file = AnnotFile::load(original.clone(), Some("test1234")).unwrap();
    let l = layout(&file, vec![]);
    let l = rotate_pages(&l, &[0], 180);
    let blank = PageSlot {
        source: PageSource::Blank {
            width: 595.0,
            height: 842.0,
        },
        rotate: 0,
        content: None,
        ocr: None,
    };
    let l = insert_pages(&l, 0, &[blank]);
    let out = file.build_with(&l.pages, &l.annotations, None).unwrap();
    assert_eq!(&out[..original.len()], &original[..]);
    qpdf_check(&out, Some("test1234"));
    let (_, ids) = page_ids(&out, Some("test1234"));
    assert_eq!(ids.len(), file.page_count() as usize + 1);
}
