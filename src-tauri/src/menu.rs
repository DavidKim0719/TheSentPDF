//! macOS 메뉴 막대: TheSentPDF·파일·편집·보기·도구·윈도우.
//!
//! - 앱 기능 항목은 누르면 `menu` 이벤트(항목 ID)를 프런트엔드로 보내고, 프런트엔드가 같은 동작을 한다.
//! - 단축키는 웹 페이지가 먼저 받는다(WKWebView). 앱이 처리한 키는 메뉴로 넘어가지 않으므로 두 번 실행되지 않고,
//!   글 입력칸에서 ⌘Z처럼 앱이 넘긴 키는 메뉴 항목이 받아 프런트엔드가 입력칸 쪽 동작으로 처리한다.
//! - 글자는 설정 언어를 따른다. 언어를 바꾸면 메뉴를 다시 만든다.

use tauri::menu::{Menu, MenuItemBuilder, PredefinedMenuItem, Submenu, SubmenuBuilder};
use tauri::{AppHandle, Emitter, Runtime};

use crate::settings::Language;

/// (ID, 한국어, 영어, 단축키)
type Item = (
    &'static str,
    &'static str,
    &'static str,
    Option<&'static str>,
);

const FILE: &[Item] = &[
    ("open", "열기…", "Open…", Some("CmdOrCtrl+O")),
    (
        "images_to_pdf",
        "이미지로 PDF 만들기…",
        "Create PDF from Images…",
        None,
    ),
    ("-", "", "", None),
    ("close", "닫기", "Close", Some("CmdOrCtrl+W")),
    ("save", "저장", "Save", Some("CmdOrCtrl+S")),
    (
        "save_as",
        "다른 이름으로 저장…",
        "Save As…",
        Some("CmdOrCtrl+Shift+S"),
    ),
    ("-", "", "", None),
    ("export_images", "이미지로 저장…", "Export as Images…", None),
    ("compress", "파일 크기 줄이기…", "Reduce File Size…", None),
    ("-", "", "", None),
    ("print", "인쇄…", "Print…", Some("CmdOrCtrl+P")),
];

const VIEW: &[Item] = &[
    ("zoom_in", "확대", "Zoom In", Some("CmdOrCtrl+=")),
    ("zoom_out", "축소", "Zoom Out", Some("CmdOrCtrl+-")),
    ("fit_width", "폭 맞춤", "Fit Width", Some("CmdOrCtrl+0")),
    ("fit_page", "쪽 맞춤", "Fit Page", Some("CmdOrCtrl+9")),
    ("-", "", "", None),
    ("sidebar", "사이드바", "Sidebar", Some("Alt+CmdOrCtrl+S")),
    (
        "organize",
        "페이지 관리",
        "Organize Pages",
        Some("Alt+CmdOrCtrl+P"),
    ),
    ("find", "찾기…", "Find…", Some("CmdOrCtrl+F")),
];

const TOOLS: &[Item] = &[
    (
        "watermark",
        "워터마크·머리글/바닥글…",
        "Watermark & Header/Footer…",
        None,
    ),
    ("security", "문서 보안…", "Document Security…", None),
    ("ocr", "글자 인식(OCR)…", "Recognize Text (OCR)…", None),
];

fn add_items<'a, R: Runtime>(
    app: &'a AppHandle<R>,
    mut b: SubmenuBuilder<'a, R, AppHandle<R>>,
    items: &[Item],
    lang: Language,
) -> tauri::Result<SubmenuBuilder<'a, R, AppHandle<R>>> {
    for &(id, ko, en, accel) in items {
        if id == "-" {
            b = b.separator();
            continue;
        }
        let label = if lang == Language::En { en } else { ko };
        let mut item = MenuItemBuilder::with_id(id, label);
        if let Some(a) = accel {
            item = item.accelerator(a);
        }
        b = b.item(&item.build(app)?);
    }
    Ok(b)
}

fn submenu<R: Runtime>(
    app: &AppHandle<R>,
    title: &str,
    items: &[Item],
    lang: Language,
) -> tauri::Result<Submenu<R>> {
    add_items(app, SubmenuBuilder::new(app, title), items, lang)?.build()
}

pub fn build<R: Runtime>(app: &AppHandle<R>, lang: Language) -> tauri::Result<Menu<R>> {
    let en = lang == Language::En;
    let t = |ko: &'static str, e: &'static str| if en { e } else { ko };

    let settings = MenuItemBuilder::with_id("settings", t("설정…", "Settings…"))
        .accelerator("CmdOrCtrl+,")
        .build(app)?;
    let app_menu = SubmenuBuilder::new(app, "TheSentPDF")
        .item(&PredefinedMenuItem::about(
            app,
            Some(t("TheSentPDF에 관하여", "About TheSentPDF")),
            None,
        )?)
        .separator()
        .item(&settings)
        .separator()
        .item(&PredefinedMenuItem::services(app, None)?)
        .separator()
        .item(&PredefinedMenuItem::hide(app, None)?)
        .item(&PredefinedMenuItem::hide_others(app, None)?)
        .item(&PredefinedMenuItem::show_all(app, None)?)
        .separator()
        .item(&PredefinedMenuItem::quit(app, None)?)
        .build()?;

    // 편집: 실행 취소는 앱 문서 기록(입력칸에서는 입력칸 기록), 잘라내기·복사·붙여넣기는 시스템 것
    let undo = MenuItemBuilder::with_id("undo", t("실행 취소", "Undo"))
        .accelerator("CmdOrCtrl+Z")
        .build(app)?;
    let redo = MenuItemBuilder::with_id("redo", t("다시 실행", "Redo"))
        .accelerator("CmdOrCtrl+Shift+Z")
        .build(app)?;
    let edit = SubmenuBuilder::new(app, t("편집", "Edit"))
        .item(&undo)
        .item(&redo)
        .separator()
        .item(&PredefinedMenuItem::cut(app, None)?)
        .item(&PredefinedMenuItem::copy(app, None)?)
        .item(&PredefinedMenuItem::paste(app, None)?)
        .item(&PredefinedMenuItem::select_all(app, None)?)
        .build()?;

    let view = add_items(app, SubmenuBuilder::new(app, t("보기", "View")), VIEW, lang)?
        .separator()
        .item(&PredefinedMenuItem::fullscreen(app, None)?)
        .build()?;

    let window = SubmenuBuilder::new(app, t("윈도우", "Window"))
        .item(&PredefinedMenuItem::minimize(app, None)?)
        .item(&PredefinedMenuItem::maximize(app, None)?)
        .build()?;

    Menu::with_items(
        app,
        &[
            &app_menu,
            &submenu(app, t("파일", "File"), FILE, lang)?,
            &edit,
            &view,
            &submenu(app, t("도구", "Tools"), TOOLS, lang)?,
            &window,
        ],
    )
}

/// 메뉴 항목을 누르면 프런트엔드에 알린다(시스템 항목은 시스템이 처리한다).
pub fn forward<R: Runtime>(app: &AppHandle<R>, id: &str) {
    let _ = app.emit("menu", id.to_owned());
}

/// 언어를 바꿨을 때 메뉴를 다시 만든다.
pub fn rebuild<R: Runtime>(app: &AppHandle<R>, lang: Language) {
    match build(app, lang) {
        Ok(m) => {
            let _ = app.set_menu(m);
        }
        Err(e) => tracing::warn!(error = %e, "메뉴를 다시 만들 수 없음"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_unique_and_labels_present() {
        let mut ids = std::collections::HashSet::new();
        for (id, ko, en, _) in FILE.iter().chain(VIEW).chain(TOOLS) {
            if *id == "-" {
                continue;
            }
            assert!(ids.insert(*id), "중복 ID {id}");
            assert!(!ko.is_empty() && !en.is_empty());
        }
        for must in ["open", "save", "save_as", "close", "print", "find"] {
            assert!(ids.contains(must), "{must}");
        }
    }
}
