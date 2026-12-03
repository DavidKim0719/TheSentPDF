//! 양식 값을 바꿔 저장한 파일을 PDFium이 새 값으로 그리는지 확인한다.

use std::path::PathBuf;
use std::sync::OnceLock;

use tsp_annot::{AnnotFile, FormValue, Rect};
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

const W: u32 = 1224; // 612pt × 2

/// PDF 사각형 안의 어두운 픽셀 수(2배 렌더 기준).
fn dark(img: &image::RgbaImage, r: &Rect) -> usize {
    let (x0, x1) = ((r.x0 * 2.0) as u32 + 2, (r.x1 * 2.0) as u32 - 2);
    let (y0, y1) = (
        ((792.0 - r.y1) * 2.0) as u32 + 2,
        ((792.0 - r.y0) * 2.0) as u32 - 2,
    );
    let mut n = 0;
    for y in y0..y1 {
        for x in x0..x1 {
            let p = img.get_pixel(x, y).0;
            if (p[0] as u32 + p[1] as u32 + p[2] as u32) < 300 {
                n += 1;
            }
        }
    }
    n
}

fn render(bytes: &[u8], name: &str) -> image::RgbaImage {
    let dir = std::env::temp_dir().join(format!("tsp-form-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("{name}.pdf"));
    std::fs::write(&path, bytes).unwrap();
    let svc = service();
    let info = svc.open(&path, None).unwrap();
    let png = svc.render_png(info.id, 0, W).unwrap();
    svc.close(info.id);
    if std::env::var_os("TSP_KEEP_PNG").is_some() {
        std::fs::write(dir.join(format!("{name}.png")), png.png.as_slice()).unwrap();
        eprintln!("{}", dir.join(format!("{name}.png")).display());
    }
    image::load_from_memory(&png.png).unwrap().to_rgba8()
}

#[test]
fn filled_values_are_drawn() {
    let src = std::fs::read(root().join("tests/corpus/form-basic.pdf")).unwrap();
    let file = AnnotFile::load(src.clone(), None).unwrap();
    let fields = file.fields().to_vec();
    let f = |n: &str| fields.iter().find(|x| x.name == n).unwrap();
    let rect = |n: &str, i: usize| f(n).widgets[i].rect;

    let before = render(&src, "before");
    let mut form = file.form_values();
    form.insert(
        f("addr.city").id.clone(),
        FormValue::Text("서울 Seoul".into()),
    );
    form.insert(
        f("memo").id.clone(),
        FormValue::Text("line one\nline two".into()),
    );
    form.insert(f("agree").id.clone(), FormValue::State("Yes".into()));
    form.insert(f("plan").id.clone(), FormValue::State("basic".into()));
    form.insert(
        f("country").id.clone(),
        FormValue::Choice(vec!["JP".into()]),
    );
    form.insert(f("name").id.clone(), FormValue::Text(String::new()));
    let out = file
        .build_full(
            &file.identity_pages(),
            file.annotations(),
            &form,
            &Default::default(),
            None,
        )
        .unwrap();
    let after = render(&out, "after");

    // 빈 칸이던 곳에 글자가 생김
    assert_eq!(dark(&before, &rect("addr.city", 0)), 0);
    assert!(dark(&after, &rect("addr.city", 0)) > 100, "도시 글자");
    assert!(dark(&after, &rect("memo", 0)) > 100, "메모 글자");
    // 체크박스 켜짐
    assert_eq!(dark(&before, &rect("agree", 0)), 0);
    assert!(dark(&after, &rect("agree", 0)) > 20, "체크 표시");
    // 라디오: basic 켜짐, pro 꺼짐
    assert!(dark(&before, &rect("plan", 1)) > 20);
    assert!(dark(&after, &rect("plan", 0)) > 20);
    assert_eq!(dark(&after, &rect("plan", 1)), 0);
    // 이름을 지우면 글자가 사라짐
    assert!(dark(&before, &rect("name", 0)) > 50);
    assert_eq!(dark(&after, &rect("name", 0)), 0);
    // 콤보: 값이 바뀌어 그려짐(KR → Japan)
    assert!(dark(&after, &rect("country", 0)) > 50);
}
