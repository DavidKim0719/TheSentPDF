//! Tauri 앱 크레이트. 입력 검증과 호출 전달만 하고, PDF 로직은 crates/에 둔다.

mod commands;
mod edit;
mod logging;
mod menu;
mod print;
mod protocol;
mod search;
mod settings;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tauri::{Emitter, Manager, RunEvent, WindowEvent};
use tsp_render::{DEFAULT_CACHE_BYTES, RenderService};

/// 앱 전역 상태.
pub struct AppState {
    pub render: RenderService,
    /// 프런트엔드가 준비되기 전에 Finder에서 넘어온 파일들.
    pub pending_opens: Mutex<Vec<String>>,
    pub search_gen: Arc<search::SearchGen>,
    pub edits: Arc<edit::Edits>,
    /// 저장 여부를 이미 물었으므로 바로 끝낸다.
    pub quitting: AtomicBool,
    pub settings: Arc<settings::SettingsStore>,
}

/// libpdfium.dylib 위치: 번들의 Frameworks → 환경 변수 → 개발 중 vendor/pdfium.
fn pdfium_dir() -> PathBuf {
    if let Ok(exe) = std::env::current_exe()
        && let Some(macos) = exe.parent()
    {
        let frameworks = macos.join("../Frameworks");
        if frameworks.join("libpdfium.dylib").is_file() {
            return frameworks;
        }
    }
    if let Some(dir) = std::env::var_os("TSP_PDFIUM_DIR") {
        return PathBuf::from(dir);
    }
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../vendor/pdfium")
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    logging::init();

    let pdfium = pdfium_dir();
    let render = match RenderService::start(&pdfium, DEFAULT_CACHE_BYTES) {
        Ok(r) => {
            tracing::info!(dir = %pdfium.display(), "pdfium loaded");
            r
        }
        Err(e) => {
            tracing::error!(error = %e, "PDFium 시작 실패");
            eprintln!("{e}");
            std::process::exit(1);
        }
    };
    let protocol_render = render.clone();

    let app = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(AppState {
            render,
            pending_opens: Mutex::new(Vec::new()),
            search_gen: Arc::default(),
            edits: Arc::default(),
            quitting: AtomicBool::new(false),
            settings: Arc::default(),
        })
        .setup(|app| {
            let state = app.state::<AppState>();
            // ~/Library/Application Support/com.thesentpdf.app/settings.json
            if let Ok(dir) = app.path().app_config_dir() {
                state.settings.load(dir.join("settings.json"));
            }
            // ~/Library/Application Support/TheSentPDF/recovery
            if let Ok(dir) = app.path().data_dir() {
                state
                    .edits
                    .set_recovery_dir(dir.join("TheSentPDF/recovery"));
                let edits = Arc::clone(&state.edits);
                let settings = Arc::clone(&state.settings);
                std::thread::Builder::new()
                    .name("autosave".into())
                    .spawn(move || {
                        // 1초마다 깨어 설정한 주기가 지났는지 본다(설정을 바꾸면 바로 따른다).
                        let mut waited = 0u32;
                        loop {
                            std::thread::sleep(Duration::from_secs(1));
                            waited += 1;
                            let every = settings.backup_interval.load(Ordering::Relaxed);
                            if every > 0 && waited >= every {
                                waited = 0;
                                edits.backup_all();
                            }
                        }
                    })?;
            }
            Ok(())
        })
        // 메뉴 막대(설정 언어로). Builder에서 정해야 Tauri 기본 메뉴로 덮이지 않는다.
        .menu(|handle| {
            let state = handle.state::<AppState>();
            if let Ok(dir) = handle.path().app_config_dir() {
                state.settings.load(dir.join("settings.json"));
            }
            let built = menu::build(handle, state.settings.get().language);
            match &built {
                Ok(_) => tracing::info!("메뉴 막대를 만듦"),
                Err(e) => tracing::error!(error = %e, "메뉴 막대를 만들 수 없음"),
            }
            built
        })
        .on_menu_event(|app, event| menu::forward(app, event.id().0.as_str()))
        .on_window_event(|window, event| {
            // 저장하지 않은 변경이 있으면 프런트엔드에 물어보게 한다.
            if let WindowEvent::CloseRequested { api, .. } = event {
                let state = window.state::<AppState>();
                if !state.quitting.load(Ordering::SeqCst) && state.edits.any_dirty() {
                    api.prevent_close();
                    let _ = window.emit("confirm-quit", ());
                }
            }
        })
        .register_asynchronous_uri_scheme_protocol("pdfpage", move |_ctx, request, responder| {
            let render = protocol_render.clone();
            // 렌더·인코딩은 블로킹 작업이므로 전용 스레드 풀에서 처리한다.
            tauri::async_runtime::spawn_blocking(move || {
                responder.respond(protocol::handle(&render, &request));
            });
        })
        .invoke_handler(tauri::generate_handler![
            commands::open_document,
            commands::close_document,
            commands::page_text,
            commands::outline,
            commands::start_search,
            commands::cancel_search,
            commands::take_pending_opens,
            commands::annotations,
            commands::add_annotation,
            commands::update_annotation,
            commands::delete_annotation,
            commands::undo,
            commands::page_command,
            commands::page_content,
            commands::content_command,
            commands::form_fields,
            commands::decor_info,
            commands::export_page_image,
            commands::images_to_pdf,
            commands::compress_preview,
            commands::compress_save,
            commands::looks_scanned,
            commands::scanned_pages,
            commands::recognize_page,
            commands::apply_ocr,
            commands::print_document,
            commands::redact,
            commands::redact_many,
            commands::find_for_redaction,
            commands::security_info,
            commands::set_security,
            commands::set_watermark,
            commands::set_header_footer,
            commands::set_field,
            commands::extract_pages,
            commands::split_document,
            commands::save_document,
            commands::recovery_info,
            commands::restore_recovery,
            commands::discard_recovery,
            commands::quit_app,
            commands::get_settings,
            commands::set_settings,
        ])
        .build(tauri::generate_context!())
        .expect("Tauri 앱을 만들 수 없음");

    app.run(|handle, event| {
        // ⌘Q: 저장하지 않은 변경이 있으면 먼저 묻는다.
        if let RunEvent::ExitRequested { api, .. } = &event
            && let Some(state) = handle.try_state::<AppState>()
            && !state.quitting.load(Ordering::SeqCst)
            && state.edits.any_dirty()
        {
            api.prevent_exit();
            let _ = handle.emit("confirm-quit", ());
            return;
        }
        // macOS: Finder "다음으로 열기", Dock 아이콘에 드롭.
        if let RunEvent::Opened { urls } = event {
            let paths: Vec<String> = urls
                .iter()
                .filter_map(|u| u.to_file_path().ok())
                .map(|p| p.display().to_string())
                .collect();
            if paths.is_empty() {
                return;
            }
            tracing::info!(?paths, "opened from OS");
            if let Some(state) = handle.try_state::<AppState>() {
                state.pending_opens.lock().expect("poisoned").extend(paths);
            }
            let _ = handle.emit("open-files", ());
        }
    });
}
