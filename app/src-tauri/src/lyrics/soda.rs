// SodaMusic desktop-lyrics bridge for PixelLyrics.
// Adapted from HDZ123321/watch-heart-desktop (MIT). See THIRD_PARTY.md.

use axum::extract::{ConnectInfo, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::IntoResponse;
use axum::routing::get;
use axum::Router;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::net::SocketAddr;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::oneshot;
use winreg::enums::HKEY_CURRENT_USER;
use winreg::RegKey;

use super::asar;
use crate::config::{bridge_token_path, BRIDGE_HOST, BRIDGE_MARKER, BRIDGE_PORT};

const INJECT_SCRIPT_NAME: &str = "pixellyrics-lyrics.js";
const TOKEN_PLACEHOLDER: &str = "__PIXELLYRICS_BRIDGE_TOKEN__";
const STALE_AFTER_MS: u64 = 2600;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const INJECT_SCRIPT_TEMPLATE: &str = include_str!("../../assets/soda-lyrics-inject.js");

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RawSodaPayload {
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub translation: Option<String>,
    #[serde(default)]
    pub hint: Option<String>,
    #[serde(default)]
    pub line_index: Option<i64>,
    #[serde(default)]
    pub line_count: Option<i64>,
    #[serde(default)]
    pub desktop_lyrics_hidden: Option<bool>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SodaPayload {
    pub text: String,
    pub translation: String,
    pub hint: String,
    pub line_index: Option<i64>,
    pub line_count: Option<i64>,
    pub desktop_lyrics_hidden: bool,
}

#[derive(Debug, Clone)]
pub struct PrepareResult {
    pub executable: Option<PathBuf>,
    pub patched: bool,
    pub running: bool,
}

pub type SodaStatusCallback = Arc<dyn Fn(String) + Send + Sync>;
pub type SodaPayloadCallback = Arc<dyn Fn(SodaPayload) + Send + Sync>;

pub struct SodaLyricsDirectService {
    user_data_path: PathBuf,
    token_path: PathBuf,
    bridge_token: String,
    enabled: AtomicBool,
    auto_hide_desktop_lyrics: AtomicBool,
    last_received_at: AtomicU64,
    last_status: Mutex<String>,
    shutdown_tx: Mutex<Option<oneshot::Sender<()>>>,
    on_status: SodaStatusCallback,
    on_payload: SodaPayloadCallback,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn is_valid_token(s: &str) -> bool {
    s.len() == 24
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn load_or_create_token(token_path: &Path) -> String {
    if let Ok(saved) = fs::read_to_string(token_path) {
        let trimmed = saved.trim();
        if is_valid_token(trimmed) {
            return trimmed.to_string();
        }
    }
    if let Some(parent) = token_path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let mut bytes = [0u8; 18];
    rand::thread_rng().fill_bytes(&mut bytes);
    let token = URL_SAFE_NO_PAD.encode(bytes);
    let _ = fs::write(token_path, &token);
    token
}

impl SodaLyricsDirectService {
    pub fn new(
        user_data_path: PathBuf,
        on_status: SodaStatusCallback,
        on_payload: SodaPayloadCallback,
    ) -> Arc<Self> {
        let token_path = bridge_token_path(&user_data_path);
        let bridge_token = load_or_create_token(&token_path);
        Arc::new(Self {
            user_data_path,
            token_path,
            bridge_token,
            enabled: AtomicBool::new(false),
            auto_hide_desktop_lyrics: AtomicBool::new(false),
            last_received_at: AtomicU64::new(0),
            last_status: Mutex::new(String::new()),
            shutdown_tx: Mutex::new(None),
            on_status,
            on_payload,
        })
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled.load(Ordering::SeqCst)
    }

    pub fn token_path(&self) -> &Path {
        &self.token_path
    }

    pub fn set_status(&self, status: impl Into<String>) {
        let s: String = status.into().chars().take(120).collect();
        let mut guard = self.last_status.lock().unwrap();
        if *guard == s {
            return;
        }
        *guard = s.clone();
        drop(guard);
        (self.on_status)(s);
    }

    pub fn set_auto_hide_desktop_lyrics(&self, enabled: bool) {
        self.auto_hide_desktop_lyrics.store(enabled, Ordering::SeqCst);
        if self.is_enabled() && self.last_received_at.load(Ordering::SeqCst) > 0 {
            self.set_status(if enabled {
                "播放器直读中 · 汽水桌面歌词隐藏已启用"
            } else {
                "播放器直读中"
            });
        }
    }

    pub fn start(self: &Arc<Self>) {
        if self.enabled.swap(true, Ordering::SeqCst) {
            return;
        }
        let (tx, rx) = oneshot::channel::<()>();
        *self.shutdown_tx.lock().unwrap() = Some(tx);

        let svc = Arc::clone(self);
        tokio::spawn(async move {
            let app = Router::new()
                .route("/soda-control", get(handle_control))
                .route("/soda-lyric", get(handle_lyric_get).post(handle_lyric_post))
                .with_state(Arc::clone(&svc));

            let addr: SocketAddr = format!("{BRIDGE_HOST}:{BRIDGE_PORT}").parse().unwrap();
            match tokio::net::TcpListener::bind(addr).await {
                Ok(listener) => {
                    svc.set_status(format!("歌词桥已监听 {BRIDGE_HOST}:{BRIDGE_PORT}"));
                    let _ = axum::serve(
                        listener,
                        app.into_make_service_with_connect_info::<SocketAddr>(),
                    )
                    .with_graceful_shutdown(async move {
                        let _ = rx.await;
                    })
                    .await;
                }
                Err(e) => {
                    if e.kind() == std::io::ErrorKind::AddrInUse {
                        svc.set_status(format!("本地歌词端口 {BRIDGE_PORT} 被占用"));
                    } else {
                        svc.set_status(format!("本地歌词服务错误：{e}"));
                    }
                }
            }
        });

        let svc_stale = Arc::clone(self);
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(1));
            loop {
                interval.tick().await;
                if !svc_stale.is_enabled() {
                    break;
                }
                let last = svc_stale.last_received_at.load(Ordering::SeqCst);
                if last > 0 && now_ms().saturating_sub(last) > STALE_AFTER_MS {
                    svc_stale.last_received_at.store(0, Ordering::SeqCst);
                    svc_stale.set_status("播放器直读已断开（超时未收到歌词数据）");
                }
            }
        });
    }

    pub fn stop(&self) {
        self.enabled.store(false, Ordering::SeqCst);
        self.last_received_at.store(0, Ordering::SeqCst);
        if let Some(tx) = self.shutdown_tx.lock().unwrap().take() {
            let _ = tx.send(());
        }
    }

    fn accept_payload(&self, raw: RawSodaPayload) {
        self.last_received_at.store(now_ms(), Ordering::SeqCst);
        let payload = SodaPayload {
            text: raw.text.unwrap_or_default().trim().to_string(),
            translation: raw.translation.unwrap_or_default().trim().to_string(),
            hint: raw.hint.unwrap_or_default().trim().to_string(),
            line_index: raw.line_index,
            line_count: raw.line_count,
            desktop_lyrics_hidden: raw.desktop_lyrics_hidden.unwrap_or(false),
        };

        (self.on_payload)(payload.clone());

        if !payload.text.is_empty() {
            let hide = self.auto_hide_desktop_lyrics.load(Ordering::SeqCst);
            self.set_status(if hide && payload.desktop_lyrics_hidden {
                "播放器直读中 · 汽水桌面歌词隐藏已启用"
            } else {
                "播放器直读中"
            });
        } else if !payload.hint.is_empty() {
            let short_hint: String = payload.hint.chars().take(60).collect();
            self.set_status(format!("汽水音乐：{short_hint}"));
        } else {
            self.set_status("已连接汽水音乐，等待当前歌词");
        }
    }

    pub fn prepare_player(&self, allow_install: bool) -> Result<PrepareResult, String> {
        self.set_status("正在检查汽水音乐直读组件…");
        let Some(executable) = find_soda_music_executable() else {
            self.set_status("未找到汽水音乐安装目录");
            return Ok(PrepareResult {
                executable: None,
                patched: false,
                running: false,
            });
        };

        let patched = self.is_bridge_installed(&executable);
        let running = is_soda_music_running();

        if !patched {
            if !allow_install {
                self.set_status(if running {
                    "直读组件未安装；请退出汽水音乐后重连安装"
                } else {
                    "直读组件未安装，需先安装/重连"
                });
                return Ok(PrepareResult {
                    executable: Some(executable),
                    patched: false,
                    running,
                });
            }
            if running {
                self.set_status("请完全退出汽水音乐，再安装/重连");
                return Ok(PrepareResult {
                    executable: Some(executable),
                    patched: false,
                    running: true,
                });
            }
            self.install_bridge(&executable)?;
            if !self.is_bridge_installed(&executable) {
                return Err("Bridge install verification failed after asar replace".into());
            }
            self.set_status("直读组件安装完成，请自行打开汽水音乐并开启桌面歌词");
        }

        let still_running = is_soda_music_running();
        if !still_running {
            self.set_status("汽水音乐未运行，请打开汽水并开启桌面歌词");
            return Ok(PrepareResult {
                executable: Some(executable),
                patched: true,
                running: false,
            });
        }

        self.set_status("等待汽水音乐“桌面歌词”…");
        Ok(PrepareResult {
            executable: Some(executable),
            patched: true,
            running: true,
        })
    }

    fn resolve_packages_asar(executable: &Path) -> Option<PathBuf> {
        let install_root = executable.parent()?.parent()?;
        let packages_dir = install_root.join("Packages");
        let config_path = packages_dir.join("config.json");
        let raw = fs::read_to_string(config_path).ok()?;
        let val: serde_json::Value = serde_json::from_str(&raw).ok()?;
        let latest = val.get("latestVersion")?.as_str()?.trim();
        if latest.is_empty() {
            return None;
        }
        let packaged = packages_dir.join(latest).join("desktopLyrics.asar");
        packaged.exists().then_some(packaged)
    }

    fn desktop_lyrics_asar_candidates(executable: &Path) -> Vec<PathBuf> {
        let mut out = Vec::new();
        if let Some(p) = Self::resolve_packages_asar(executable) {
            out.push(p);
        }
        if let Some(dir) = executable.parent() {
            let fallback = dir.join("resources").join("desktopLyrics.asar");
            if !out.contains(&fallback) {
                out.push(fallback);
            }
        }
        out
    }

    pub fn is_bridge_installed(&self, executable: &Path) -> bool {
        let Some(primary) = Self::desktop_lyrics_asar_candidates(executable).into_iter().next() else {
            return false;
        };
        self.is_bridge_installed_for_archive(&primary)
    }

    fn is_bridge_installed_for_archive(&self, archive: &Path) -> bool {
        if !archive.exists() {
            return false;
        }
        let Ok(html_bytes) = asar::extract_file(archive, "desktopLyrics.html") else {
            return false;
        };
        let Ok(html) = String::from_utf8(html_bytes) else {
            return false;
        };
        if !html.contains(BRIDGE_MARKER) || !html.contains(&format!("./{INJECT_SCRIPT_NAME}")) {
            return false;
        }
        let Ok(script_bytes) = asar::extract_file(archive, INJECT_SCRIPT_NAME) else {
            return false;
        };
        String::from_utf8(script_bytes)
            .map(|s| s.contains(&self.bridge_token))
            .unwrap_or(false)
    }

    fn install_bridge(&self, executable: &Path) -> Result<(), String> {
        for archive in Self::desktop_lyrics_asar_candidates(executable) {
            if archive.exists() {
                self.install_bridge_into_archive(&archive)?;
            }
        }
        Ok(())
    }

    fn install_bridge_into_archive(&self, archive: &Path) -> Result<(), String> {
        if self.is_bridge_installed_for_archive(archive) {
            return Ok(());
        }
        let html_bytes = asar::extract_file(archive, "desktopLyrics.html")?;
        let html = String::from_utf8(html_bytes)
            .map_err(|e| format!("desktopLyrics.html is not UTF-8: {e}"))?;
        if !html.contains("</body>") {
            return Err(format!("Unsupported SodaMusic desktopLyrics.html in {}", archive.display()));
        }

        let temp_dir = std::env::temp_dir().join(format!(
            "pixellyrics-soda-lyrics-{}-{}",
            std::process::id(),
            now_ms()
        ));
        let temp_asar = archive.with_file_name(format!(
            "{}.pixellyrics-{}.tmp",
            archive.file_name().unwrap_or_default().to_string_lossy(),
            std::process::id()
        ));
        let old_asar = archive.with_file_name(format!(
            "{}.pixellyrics-old",
            archive.file_name().unwrap_or_default().to_string_lossy()
        ));
        let backup_asar = archive.with_file_name(format!(
            "{}.pixellyrics-backup",
            archive.file_name().unwrap_or_default().to_string_lossy()
        ));

        let res = (|| -> Result<(), String> {
            asar::extract_all(archive, &temp_dir)?;

            // Strip any prior PixelLyrics / WatchHeart injection lines.
            let cleaned: Vec<&str> = html
                .lines()
                .filter(|line| {
                    !line.contains("pixellyrics-lyrics.js")
                        && !line.contains("watch-heart-lyrics.js")
                        && !line.contains("PIXELLYRICS_SODA_LYRICS_BRIDGE_V")
                        && !line.contains("WATCH_HEART_SODA_LYRICS_BRIDGE_V")
                })
                .collect();
            let clean_html = cleaned.join("\n");
            let injected_html = clean_html.replacen(
                "</body>",
                &format!(
                    "    <script type=\"module\" src=\"./{INJECT_SCRIPT_NAME}\"></script>\n    <!-- {BRIDGE_MARKER} -->\n  </body>"
                ),
                1,
            );
            let bridge_script = INJECT_SCRIPT_TEMPLATE.replace(TOKEN_PLACEHOLDER, &self.bridge_token);

            fs::write(temp_dir.join("desktopLyrics.html"), injected_html)
                .map_err(|e| format!("write desktopLyrics.html: {e}"))?;
            fs::write(temp_dir.join(INJECT_SCRIPT_NAME), bridge_script)
                .map_err(|e| format!("write {INJECT_SCRIPT_NAME}: {e}"))?;

            asar::create_package(&temp_dir, &temp_asar)?;

            let verify_bytes = asar::extract_file(&temp_asar, "desktopLyrics.html")?;
            let verify_html = String::from_utf8_lossy(&verify_bytes);
            if !verify_html.contains(BRIDGE_MARKER) {
                return Err("SodaMusic lyrics bridge verification failed".into());
            }

            if !backup_asar.exists() {
                let _ = fs::copy(archive, &backup_asar);
            }
            if old_asar.exists() {
                let _ = fs::remove_file(&old_asar);
            }
            fs::rename(archive, &old_asar)
                .map_err(|e| format!("move original asar: {e}"))?;
            if let Err(e) = fs::rename(&temp_asar, archive) {
                let _ = fs::rename(&old_asar, archive);
                return Err(format!("replace asar: {e}"));
            }
            let _ = fs::remove_file(&old_asar);
            Ok(())
        })();

        let _ = fs::remove_file(&temp_asar);
        let _ = fs::remove_dir_all(&temp_dir);
        res
    }

    pub fn user_data_path(&self) -> &Path {
        &self.user_data_path
    }
}

async fn handle_control(
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    State(svc): State<Arc<SodaLyricsDirectService>>,
    Query(params): Query<HashMap<String, String>>,
) -> impl IntoResponse {
    if !addr.ip().is_loopback() {
        return (StatusCode::FORBIDDEN, HeaderMap::new(), String::new());
    }
    if params.get("token").map(|s| s.as_str()) != Some(svc.bridge_token.as_str()) {
        return (StatusCode::FORBIDDEN, HeaderMap::new(), String::new());
    }
    let mut headers = HeaderMap::new();
    headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_static("*"));
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    if !svc.is_enabled() {
        return (StatusCode::FORBIDDEN, headers, String::new());
    }
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json; charset=utf-8"),
    );
    let body = serde_json::json!({
        "hideDesktopLyrics": svc.auto_hide_desktop_lyrics.load(Ordering::SeqCst)
    })
    .to_string();
    (StatusCode::OK, headers, body)
}

async fn handle_lyric_get(
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    State(svc): State<Arc<SodaLyricsDirectService>>,
    Query(params): Query<HashMap<String, String>>,
) -> StatusCode {
    if !addr.ip().is_loopback() || !svc.is_enabled() {
        return StatusCode::FORBIDDEN;
    }
    if params.get("token").map(|s| s.as_str()) != Some(svc.bridge_token.as_str()) {
        return StatusCode::FORBIDDEN;
    }
    let Some(data) = params.get("data") else {
        return StatusCode::BAD_REQUEST;
    };
    if data.len() > 4096 {
        return StatusCode::BAD_REQUEST;
    }
    match serde_json::from_str::<RawSodaPayload>(data) {
        Ok(raw) => {
            svc.accept_payload(raw);
            StatusCode::NO_CONTENT
        }
        Err(_) => StatusCode::BAD_REQUEST,
    }
}

async fn handle_lyric_post(
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    State(svc): State<Arc<SodaLyricsDirectService>>,
    Query(params): Query<HashMap<String, String>>,
    body: String,
) -> StatusCode {
    if !addr.ip().is_loopback() || !svc.is_enabled() {
        return StatusCode::FORBIDDEN;
    }
    if params.get("token").map(|s| s.as_str()) != Some(svc.bridge_token.as_str()) {
        return StatusCode::FORBIDDEN;
    }
    if body.len() > 4096 {
        return StatusCode::BAD_REQUEST;
    }
    match serde_json::from_str::<RawSodaPayload>(&body) {
        Ok(raw) => {
            svc.accept_payload(raw);
            StatusCode::NO_CONTENT
        }
        Err(_) => StatusCode::BAD_REQUEST,
    }
}

pub fn is_soda_music_running() -> bool {
    let output = Command::new("tasklist.exe")
        .args(["/FI", "IMAGENAME eq SodaMusic.exe", "/FO", "CSV", "/NH"])
        .creation_flags(CREATE_NO_WINDOW)
        .output();
    match output {
        Ok(out) => String::from_utf8_lossy(&out.stdout)
            .to_ascii_lowercase()
            .contains("sodamusic.exe"),
        Err(_) => false,
    }
}

pub fn find_soda_music_executable() -> Option<PathBuf> {
    let mut roots: Vec<PathBuf> = Vec::new();

    if let Ok(hkcu) = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey("Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall")
    {
        for name in hkcu.enum_keys().flatten() {
            if let Ok(sub) = hkcu.open_subkey(&name) {
                let display_name: String = sub.get_value("DisplayName").unwrap_or_default();
                let icon: String = sub.get_value("DisplayIcon").unwrap_or_default();
                if name.to_ascii_lowercase().contains("sodamusic")
                    || display_name.to_ascii_lowercase().contains("sodamusic")
                    || icon.to_ascii_lowercase().contains("sodamusic")
                {
                    let cleaned = icon.trim().trim_matches('"');
                    if let Some(parent) = Path::new(cleaned).parent() {
                        roots.push(parent.to_path_buf());
                    }
                }
            }
        }
    }

    if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
        roots.push(PathBuf::from(&local_app_data).join("SodaMusic"));
        roots.push(PathBuf::from(&local_app_data).join("Programs").join("SodaMusic"));
    }

    for root in roots {
        let direct = root.join("SodaMusic.exe");
        if direct.exists() {
            return Some(direct);
        }
        if let Ok(raw) = fs::read_to_string(root.join("launcher_config.json")) {
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) {
                if let Some(cur) = val.get("cur_path").and_then(|v| v.as_str()) {
                    let candidate = root.join(cur).join("SodaMusic.exe");
                    if candidate.exists() {
                        return Some(candidate);
                    }
                }
            }
        }
        if let Ok(entries) = fs::read_dir(&root) {
            let mut dirs: Vec<PathBuf> = entries
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.is_dir())
                .collect();
            dirs.sort();
            dirs.reverse();
            for dir in dirs {
                let candidate = dir.join("SodaMusic.exe");
                if candidate.exists() {
                    return Some(candidate);
                }
            }
        }
    }
    None
}
