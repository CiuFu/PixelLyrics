use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

pub const BRIDGE_HOST: &str = "127.0.0.1";
pub const BRIDGE_PORT: u16 = 19228;
pub const BRIDGE_MARKER: &str = "PIXELLYRICS_SODA_LYRICS_BRIDGE_V1";
pub const BRIDGE_TOKEN_FILE: &str = "pixellyrics-bridge-token";
pub const SETTINGS_FILE: &str = "hide-desktop-lyrics.json";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
    #[serde(default = "default_hide_desktop_lyrics")]
    pub hide_desktop_lyrics: bool,
    #[serde(default = "default_close_behavior")]
    pub close_behavior: String,
}

fn default_hide_desktop_lyrics() -> bool {
    true
}

fn default_close_behavior() -> String {
    "ask".to_string()
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            hide_desktop_lyrics: true,
            close_behavior: "ask".to_string(),
        }
    }
}

/// Keep unified `%APPDATA%/pixellyrics` path so existing tokens, injected
/// SodaMusic asar bridges, and user preferences carry over from Electron.
pub fn resolve_user_data_path() -> PathBuf {
    if let Ok(appdata) = std::env::var("APPDATA") {
        if !appdata.trim().is_empty() {
            return PathBuf::from(appdata).join("pixellyrics");
        }
    }
    if let Ok(profile) = std::env::var("USERPROFILE") {
        if !profile.trim().is_empty() {
            return PathBuf::from(profile)
                .join("AppData")
                .join("Roaming")
                .join("pixellyrics");
        }
    }
    PathBuf::from(".pixellyrics-data")
}

pub fn bridge_token_path(user_data_path: &Path) -> PathBuf {
    user_data_path.join(BRIDGE_TOKEN_FILE)
}

pub fn settings_path(user_data_path: &Path) -> PathBuf {
    user_data_path.join(SETTINGS_FILE)
}

pub fn load_settings(user_data_path: &Path) -> AppSettings {
    let path = settings_path(user_data_path);
    let Ok(raw) = fs::read_to_string(&path) else {
        return AppSettings::default();
    };
    let mut parsed = serde_json::from_str::<AppSettings>(&raw).unwrap_or_default();
    if !matches!(parsed.close_behavior.as_str(), "ask" | "quit" | "minimize") {
        parsed.close_behavior = "ask".to_string();
    }
    parsed
}

pub fn save_settings(user_data_path: &Path, settings: &AppSettings) -> Result<(), String> {
    fs::create_dir_all(user_data_path).map_err(|e| format!("create userData dir: {e}"))?;
    let json = serde_json::to_string_pretty(settings).map_err(|e| e.to_string())?;
    fs::write(settings_path(user_data_path), json).map_err(|e| format!("write settings: {e}"))
}
