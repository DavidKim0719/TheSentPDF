//! `~/Library/Logs/TheSentPDF/thesentpdf.log`에 로그를 남긴다. 개발 중이거나 `TSP_LOG_STDERR`가 있으면 표준 오류에 쓴다.

use std::fs::{self, OpenOptions};
use std::path::PathBuf;
use std::sync::Mutex;

use tracing_subscriber::EnvFilter;

fn log_dir() -> Option<PathBuf> {
    std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Logs/TheSentPDF"))
}

pub fn init() {
    let filter = EnvFilter::try_from_env("TSP_LOG").unwrap_or_else(|_| EnvFilter::new("info"));
    let file = log_dir().and_then(|dir| {
        fs::create_dir_all(&dir).ok()?;
        OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join("thesentpdf.log"))
            .ok()
    });

    let builder = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_ansi(false);
    let result = match file {
        // TSP_LOG_STDERR=1: 릴리스 번들 점검·측정 스크립트가 로그를 바로 읽는다.
        Some(f) if !cfg!(debug_assertions) && std::env::var_os("TSP_LOG_STDERR").is_none() => {
            builder.with_writer(Mutex::new(f)).try_init()
        }
        _ => builder.with_writer(std::io::stderr).try_init(),
    };
    let _ = result;
}
