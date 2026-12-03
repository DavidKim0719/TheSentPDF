//! 앱 설정: `~/Library/Application Support/com.thesentpdf.app/settings.json`.
//!
//! 읽을 수 없거나 값이 틀리면 기본값으로 바꾼다(설정 때문에 앱이 열리지 않는 일이 없게).

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};

use serde::{Deserialize, Serialize};
use tsp_core::AppError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum Language {
    #[default]
    Ko,
    En,
}

/// 새 문서를 열 때의 배율.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Zoom {
    #[default]
    FitWidth,
    FitPage,
    Scale {
        value: f32,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub zoom: Zoom,
    pub theme: Theme,
    pub language: Language,
    /// 자동 백업 주기(초). 0이면 끔.
    pub backup_interval_secs: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            zoom: Zoom::FitWidth,
            theme: Theme::System,
            language: Language::Ko,
            backup_interval_secs: 30,
        }
    }
}

pub const BACKUP_CHOICES: [u32; 6] = [0, 15, 30, 60, 120, 300];

impl Settings {
    /// 범위를 벗어난 값을 고친다.
    pub fn sanitized(mut self) -> Self {
        if let Zoom::Scale { value } = self.zoom
            && !(0.1..=8.0).contains(&value)
        {
            self.zoom = Zoom::FitWidth;
        }
        if !BACKUP_CHOICES.contains(&self.backup_interval_secs) {
            self.backup_interval_secs = 30;
        }
        self
    }
}

/// 설정 파일과 메모리 값. 백업 주기는 자동 백업 스레드가 잠금 없이 읽는다.
pub struct SettingsStore {
    path: Mutex<Option<PathBuf>>,
    current: Mutex<Settings>,
    pub backup_interval: AtomicU32,
}

impl Default for SettingsStore {
    fn default() -> Self {
        let s = Settings::default();
        SettingsStore {
            path: Mutex::new(None),
            backup_interval: AtomicU32::new(s.backup_interval_secs),
            current: Mutex::new(s),
        }
    }
}

impl SettingsStore {
    /// 파일에서 읽는다. 없거나 깨졌으면 기본값.
    pub fn load(&self, path: PathBuf) {
        let s = read(&path).unwrap_or_default().sanitized();
        self.backup_interval
            .store(s.backup_interval_secs, Ordering::Relaxed);
        *self.current.lock().expect("poisoned") = s;
        *self.path.lock().expect("poisoned") = Some(path);
    }

    pub fn get(&self) -> Settings {
        self.current.lock().expect("poisoned").clone()
    }

    pub fn set(&self, s: Settings) -> Result<Settings, AppError> {
        let s = s.sanitized();
        if let Some(path) = self.path.lock().expect("poisoned").as_ref() {
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir).map_err(|e| AppError::Io(e.to_string()))?;
            }
            let json =
                serde_json::to_vec_pretty(&s).map_err(|e| AppError::Engine(e.to_string()))?;
            crate::edit::write_atomic(path, &json).map_err(|e| AppError::Io(e.to_string()))?;
        }
        self.backup_interval
            .store(s.backup_interval_secs, Ordering::Relaxed);
        *self.current.lock().expect("poisoned") = s.clone();
        Ok(s)
    }
}

fn read(path: &Path) -> Option<Settings> {
    let bytes = std::fs::read(path).ok()?;
    match serde_json::from_slice(&bytes) {
        Ok(s) => Some(s),
        Err(e) => {
            tracing::warn!(error = %e, "설정 파일을 읽을 수 없어 기본값을 씀");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_and_fallbacks() {
        let dir = std::env::temp_dir().join(format!("tsp-settings-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("settings.json");

        let store = SettingsStore::default();
        store.load(path.clone());
        assert_eq!(store.get(), Settings::default(), "파일이 없으면 기본값");

        let s = Settings {
            zoom: Zoom::Scale { value: 1.5 },
            theme: Theme::Dark,
            language: Language::En,
            backup_interval_secs: 60,
        };
        store.set(s.clone()).unwrap();
        let again = SettingsStore::default();
        again.load(path.clone());
        assert_eq!(again.get(), s);
        assert_eq!(again.backup_interval.load(Ordering::Relaxed), 60);

        // 일부 키만 있거나 틀린 값
        std::fs::write(
            &path,
            br#"{"theme":"light","backupIntervalSecs":7,"zoom":{"kind":"scale","value":99}}"#,
        )
        .unwrap();
        again.load(path.clone());
        let got = again.get();
        assert_eq!(got.theme, Theme::Light);
        assert_eq!(got.backup_interval_secs, 30);
        assert_eq!(got.zoom, Zoom::FitWidth);
        assert_eq!(got.language, Language::Ko);

        // 깨진 파일
        std::fs::write(&path, b"{not json").unwrap();
        again.load(path);
        assert_eq!(again.get(), Settings::default());
    }
}
