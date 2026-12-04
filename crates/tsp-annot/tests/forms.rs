//! 양식 필드 읽기·값 바꾸기·저장 왕복 (tests/corpus/form-basic.pdf, scripts/make-corpus-form.py).

use std::path::PathBuf;

use tsp_annot::{AnnotFile, Field, FieldKind, FormValue, FormValues};

fn load(bytes: Vec<u8>) -> AnnotFile {
    AnnotFile::load(bytes, None).unwrap()
}

fn corpus() -> Vec<u8> {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/corpus/form-basic.pdf");
    std::fs::read(p).unwrap()
}

fn by_name<'a>(fields: &'a [Field], name: &str) -> &'a Field {
    fields
        .iter()
        .find(|f| f.name == name)
        .unwrap_or_else(|| panic!("필드 {name} 없음"))
}

fn text(s: &str) -> FormValue {
    FormValue::Text(s.into())
}

#[test]
fn reads_all_field_kinds() {
    let file = load(corpus());
    let f = file.fields();
    let names: Vec<&str> = f.iter().map(|x| x.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "name",
            "memo",
            "id",
            "addr.city",
            "addr.zip",
            "agree",
            "plan",
            "country",
            "page2",
            "color"
        ]
    );

    let name = by_name(f, "name");
    assert_eq!(name.value, text("Kim"));
    assert_eq!(name.style.size, 12.0);
    assert_eq!(name.widgets[0].page, 0);

    let memo = by_name(f, "memo");
    assert!(matches!(
        memo.kind,
        FieldKind::Text {
            multiline: true,
            ..
        }
    ));
    assert_eq!(memo.style.color.b, 1.0);

    assert!(by_name(f, "id").read_only);

    let zip = by_name(f, "addr.zip");
    assert!(matches!(
        zip.kind,
        FieldKind::Text {
            max_len: Some(5),
            ..
        }
    ));
    assert_eq!(zip.style.align, 1);
    assert_eq!(zip.style.size, 11.0, "부모의 /DA를 물려받음");

    let agree = by_name(f, "agree");
    assert_eq!(agree.kind, FieldKind::Checkbox);
    assert_eq!(agree.value, FormValue::State("Off".into()));
    assert_eq!(agree.widgets[0].on.as_deref(), Some("Yes"));

    let plan = by_name(f, "plan");
    assert_eq!(plan.kind, FieldKind::Radio);
    assert_eq!(plan.value, FormValue::State("pro".into()));
    let ons: Vec<_> = plan.widgets.iter().map(|w| w.on.clone().unwrap()).collect();
    assert_eq!(ons, ["basic", "pro"]);

    let country = by_name(f, "country");
    assert!(matches!(country.kind, FieldKind::Combo { editable: false }));
    assert_eq!(country.value, FormValue::Choice(vec!["KR".into()]));
    assert_eq!(country.options[1].label, "United States");

    let color = by_name(f, "color");
    assert!(matches!(color.kind, FieldKind::List { multi: false }));
    assert_eq!(color.options.len(), 3);

    assert_eq!(by_name(f, "page2").widgets[0].page, 1);
}

#[test]
fn set_values_save_and_reopen() {
    let file = load(corpus());
    let f = file.fields().to_vec();
    let mut form: FormValues = file.form_values();
    let id = |n: &str| by_name(&f, n).id.clone();
    form.insert(id("name"), text("홍길동 (Hong)"));
    form.insert(
        id("memo"),
        text("첫 줄\nsecond line that is long enough to wrap inside the box"),
    );
    form.insert(id("addr.city"), text("Seoul"));
    form.insert(id("addr.zip"), text("04524"));
    form.insert(id("agree"), FormValue::State("Yes".into()));
    form.insert(id("plan"), FormValue::State("basic".into()));
    form.insert(id("country"), FormValue::Choice(vec!["JP".into()]));
    form.insert(id("color"), FormValue::Choice(vec!["Green".into()]));
    // 받아들일 수 없는 값은 쓰지 않는다
    form.insert(id("page2"), FormValue::State("Yes".into()));

    let out = file
        .build_full(
            &file.identity_pages(),
            file.annotations(),
            &form,
            &Default::default(),
            None,
        )
        .unwrap();
    assert!(
        out.starts_with(&corpus()),
        "증분 업데이트: 원본 바이트 유지"
    );

    let again = load(out.clone());
    let g = again.fields();
    assert_eq!(by_name(g, "name").value, text("홍길동 (Hong)"));
    assert_eq!(by_name(g, "addr.zip").value, text("04524"));
    assert_eq!(by_name(g, "agree").value, FormValue::State("Yes".into()));
    assert_eq!(by_name(g, "plan").value, FormValue::State("basic".into()));
    assert_eq!(
        by_name(g, "country").value,
        FormValue::Choice(vec!["JP".into()])
    );
    assert_eq!(
        by_name(g, "color").value,
        FormValue::Choice(vec!["Green".into()])
    );
    assert_eq!(by_name(g, "page2").value, text(""));
    assert_eq!(
        by_name(g, "id").id,
        by_name(&f, "id").id,
        "객체 번호 기반 ID는 저장 뒤에도 같다"
    );

    // 라디오: 고른 위젯만 켜짐
    let doc = lopdf::Document::load_mem(&out).unwrap();
    let plan = by_name(g, "plan");
    let states: Vec<Vec<u8>> = plan
        .widgets
        .iter()
        .map(|w| {
            doc.get_dictionary(w.obj)
                .unwrap()
                .get(b"AS")
                .unwrap()
                .as_name()
                .unwrap()
                .to_vec()
        })
        .collect();
    assert_eq!(states, [b"basic".to_vec(), b"Off".to_vec()]);

    // 텍스트 필드에는 새 외관이 있다
    let name_w = doc
        .get_dictionary(by_name(g, "name").widgets[0].obj)
        .unwrap();
    let ap = name_w.get(b"AP").unwrap().as_dict().unwrap();
    let n = doc
        .get_object(ap.get(b"N").unwrap().as_reference().unwrap())
        .unwrap();
    let stream = n.as_stream().unwrap();
    let content = String::from_utf8_lossy(&stream.content).into_owned();
    assert!(
        content.contains("/TspT0") && content.contains("TJ"),
        "한국어는 내장 글꼴: {content}"
    );
    // 외관의 글꼴은 서브셋이 내장된 Type0 글꼴이다
    let res = stream.dict.get(b"Resources").unwrap().as_dict().unwrap();
    let font_ref = res
        .get(b"Font")
        .unwrap()
        .as_dict()
        .unwrap()
        .get(b"TspT0")
        .unwrap()
        .as_reference()
        .unwrap();
    let font = doc.get_dictionary(font_ref).unwrap();
    assert_eq!(font.get(b"Subtype").unwrap().as_name().unwrap(), b"Type0");
    assert!(font.has(b"ToUnicode"));
    let desc = doc
        .get_dictionary(
            font.get(b"DescendantFonts").unwrap().as_array().unwrap()[0]
                .as_reference()
                .unwrap(),
        )
        .unwrap();
    let fd = doc
        .get_dictionary(desc.get(b"FontDescriptor").unwrap().as_reference().unwrap())
        .unwrap();
    assert!(
        fd.has(b"FontFile2") || fd.has(b"FontFile3"),
        "글꼴 파일이 들어 있음"
    );
    let city_w = doc
        .get_dictionary(by_name(g, "addr.city").widgets[0].obj)
        .unwrap();
    let ap = city_w.get(b"AP").unwrap().as_dict().unwrap();
    let n = doc
        .get_object(ap.get(b"N").unwrap().as_reference().unwrap())
        .unwrap();
    let content = String::from_utf8_lossy(&n.as_stream().unwrap().content).into_owned();
    assert!(
        content.contains("/Helv 11 Tf") && content.contains("(Seoul) Tj"),
        "{content}"
    );

    // 바뀐 것이 없으면 원본 그대로
    let same = file
        .build_full(
            &file.identity_pages(),
            file.annotations(),
            &file.form_values(),
            &Default::default(),
            None,
        )
        .unwrap();
    assert_eq!(same, corpus());
}

/// macOS 미리보기(Quartz)가 저장한 양식처럼: `/Fields`가 페이지의 위젯이 아닌 **똑같은 사본**
/// (어느 페이지에도 없는 객체)을 가리킨다. 페이지 위젯을 필드로 읽고, 값은 사본에도 맞춰 쓴다.
fn quartz_duplicated() -> (Vec<u8>, Vec<(String, lopdf::ObjectId)>) {
    use lopdf::{Document, Object};
    let mut doc = Document::load_mem(&corpus()).unwrap();
    let acro = doc
        .catalog()
        .unwrap()
        .get(b"AcroForm")
        .unwrap()
        .as_reference()
        .unwrap();
    let fields = doc
        .get_dictionary(acro)
        .unwrap()
        .get(b"Fields")
        .unwrap()
        .as_array()
        .unwrap()
        .clone();
    let mut copies = Vec::new();
    let mut new_fields = Vec::new();
    for f in fields {
        let id = f.as_reference().unwrap();
        let d = doc.get_dictionary(id).unwrap().clone();
        let standalone = d.has(b"Rect") && !d.has(b"Kids");
        if standalone {
            let name = String::from_utf8_lossy(d.get(b"T").unwrap().as_str().unwrap()).into_owned();
            let mut copy = d;
            copy.remove(b"P");
            let cid = doc.add_object(copy);
            copies.push((name, cid));
            new_fields.push(Object::Reference(cid));
        } else {
            new_fields.push(Object::Reference(id));
        }
    }
    doc.get_dictionary_mut(acro)
        .unwrap()
        .set("Fields", Object::Array(new_fields));
    let mut out = Vec::new();
    doc.save_to(&mut out).unwrap();
    (out, copies)
}

#[test]
fn quartz_duplicated_fields_are_editable() {
    let (bytes, copies) = quartz_duplicated();
    assert!(
        copies.iter().any(|(n, _)| n == "name"),
        "사본이 만들어져야 한다"
    );
    let file = load(bytes);
    let f = file.fields().to_vec();
    let mut names: Vec<&str> = f.iter().map(|x| x.name.as_str()).collect();
    names.sort();
    let mut want = vec![
        "name",
        "memo",
        "id",
        "addr.city",
        "addr.zip",
        "agree",
        "plan",
        "country",
        "page2",
        "color",
    ];
    want.sort();
    assert_eq!(names, want, "모든 필드를 한 번씩 읽는다");

    let name = by_name(&f, "name");
    assert_eq!(name.value, text("Kim"));
    let copy_of_name = copies.iter().find(|(n, _)| n == "name").unwrap().1;
    assert_ne!(
        name.widgets[0].obj, copy_of_name,
        "페이지에 있는 위젯을 쓴다"
    );

    let mut form = file.form_values();
    form.insert(name.id.clone(), text("김덕호"));
    let out = file
        .build_full(
            &file.identity_pages(),
            file.annotations(),
            &form,
            &Default::default(),
            None,
        )
        .unwrap();
    let again = load(out.clone());
    assert_eq!(by_name(again.fields(), "name").value, text("김덕호"));
    // `/Fields`의 사본도 같은 값(필드 목록으로 값을 읽는 뷰어용)
    let doc = lopdf::Document::load_mem(&out).unwrap();
    let v = doc
        .get_dictionary(copy_of_name)
        .unwrap()
        .get(b"V")
        .unwrap()
        .as_str()
        .unwrap()
        .to_vec();
    assert_eq!(v, tsp_annot_text_bytes("김덕호"));
}

fn tsp_annot_text_bytes(s: &str) -> Vec<u8> {
    let mut v = vec![0xFE, 0xFF];
    for u in s.encode_utf16() {
        v.extend_from_slice(&u.to_be_bytes());
    }
    v
}
