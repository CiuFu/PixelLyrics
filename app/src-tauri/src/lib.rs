pub mod config;
pub mod halo;
pub mod lifecycle;
pub mod lyrics;
pub mod media;
pub mod pipeline;

use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, State, WindowEvent};

use crate::config::{
    load_settings, resolve_user_data_path, save_settings, AppSettings, BRIDGE_HOST, BRIDGE_PORT,
};
use crate::halo::device::{HaloClient, HaloConnState, HaloDeviceInfo, HaloTransport};
use crate::halo::display::{DisplayStrategy, DEFAULT_WINDOW_HOLD_MS};
use crate::halo::ownership::{HaloOwnership, OwnershipStatus};
use crate::lifecycle::AppLifecycle;
use crate::lyrics::soda::{is_soda_music_running, SodaLyricsDirectService};
use crate::media::session::{MediaSessionMonitor, TrackInfo};
use crate::media::song_state::SongStateManager;
use crate::pipeline::{LyricPipeline, PipelineEvent, PipelineStatus};

const INSTRUMENTAL_TEXT: &str = "纯音乐，请欣赏";
const HINT_SODA_RUNNING: &str = "检测到汽水已运行，请在汽水中打开桌面歌词";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BridgeInfo {
    pub host: String,
    pub port: u16,
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StatusSnapshot {
    pub soda_status: String,
    pub halo_status: String,
    pub current_track: Option<TrackInfo>,
    pub current_lyric: String,
    pub instrumental: bool,
    pub lyric_hint: String,
    pub display_status: String,
    pub display_status_label: String,
    pub last_event: Option<PipelineEvent>,
    pub bridge: BridgeInfo,
    pub pipeline: PipelineStatus,
    pub media_available: bool,
    pub hide_desktop_lyrics: bool,
    pub close_behavior: String,
    pub soda_running: Option<bool>,
    pub soda_running_hint: String,
    pub app_state: String,
    pub lyrics_paused: bool,
    pub window_visible: bool,
    pub halo_ownership: OwnershipStatus,
    pub error: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ConfirmClosePayload {
    reason: &'static str,
    title: &'static str,
    message: &'static str,
    detail: &'static str,
    confirm_text: &'static str,
    cancel_text: &'static str,
    minimize_text: &'static str,
}

struct RuntimeData {
    soda_status: String,
    halo_status: String,
    halo_device: Option<HaloDeviceInfo>,
    current_lyric: String,
    instrumental: bool,
    display_status: String,
    display_lyric_hint: String,
    last_event: Option<PipelineEvent>,
    media_available: bool,
    settings: AppSettings,
    soda_running: Option<bool>,
    soda_running_hint: String,
    error: String,
    lifecycle: AppLifecycle,
    close_dialog_open: bool,
}

pub struct AppRuntime {
    app_handle: AppHandle,
    user_data_path: PathBuf,
    data: Mutex<RuntimeData>,
    shutting_down: AtomicBool,
    halo_client: Arc<HaloClient>,
    display: Arc<DisplayStrategy>,
    halo_ownership: Arc<HaloOwnership>,
    pipeline: Arc<LyricPipeline>,
    song_state: Arc<SongStateManager>,
    soda_service: Mutex<Option<Arc<SodaLyricsDirectService>>>,
    media_monitor: Mutex<Option<MediaSessionMonitor>>,
    pause_menu_item: Mutex<Option<MenuItem<tauri::Wry>>>,
}

fn status_label(event_type: Option<&str>, status: &str) -> String {
    if event_type == Some("lyric-updated") || status == "playing" {
        return "播放".into();
    }
    if matches!(
        event_type,
        Some("track-info") | Some("placeholder")
    ) || matches!(status, "track-info" | "placeholder")
    {
        return "切歌曲目".into();
    }
    if event_type == Some("track-changed") || status == "track-changed" {
        return "切歌".into();
    }
    if !status.is_empty() {
        return status.into();
    }
    event_type.unwrap_or("就绪").into()
}

fn halo_status_from_state(state: HaloConnState) -> &'static str {
    match state {
        HaloConnState::Connected => "✓ 已连接",
        HaloConnState::Reconnecting => "⚠ 未连接 正在重连...",
        HaloConnState::Waiting | HaloConnState::Disconnected => "⚠ 等待设备",
    }
}

impl AppRuntime {
    fn snapshot(&self) -> StatusSnapshot {
        let d = self.data.lock().unwrap();
        let track = self.song_state.current_track();
        let pipeline_status = self.pipeline.status();
        let bridge_enabled = self
            .soda_service
            .lock()
            .unwrap()
            .as_ref()
            .map(|s| s.is_enabled())
            .unwrap_or(false);
        let window_visible = self
            .app_handle
            .get_webview_window("main")
            .and_then(|w| w.is_visible().ok())
            .unwrap_or(false);

        let lyric_hint = if !d.current_lyric.is_empty() {
            String::new()
        } else if !d.display_lyric_hint.is_empty() {
            d.display_lyric_hint.clone()
        } else if d.last_event.is_some() {
            "等待歌词".into()
        } else {
            String::new()
        };

        StatusSnapshot {
            soda_status: d.soda_status.clone(),
            halo_status: d.halo_status.clone(),
            current_track: track,
            current_lyric: d.current_lyric.clone(),
            instrumental: d.instrumental,
            lyric_hint,
            display_status: d.display_status.clone(),
            display_status_label: status_label(
                d.last_event.as_ref().map(|e| e.event_type.as_str()),
                &d.display_status,
            ),
            last_event: d.last_event.clone(),
            bridge: BridgeInfo {
                host: BRIDGE_HOST.into(),
                port: BRIDGE_PORT,
                enabled: bridge_enabled,
            },
            pipeline: pipeline_status,
            media_available: d.media_available,
            hide_desktop_lyrics: d.settings.hide_desktop_lyrics,
            close_behavior: d.settings.close_behavior.clone(),
            soda_running: d.soda_running,
            soda_running_hint: d.soda_running_hint.clone(),
            app_state: d.lifecycle.state().as_str().into(),
            lyrics_paused: d.lifecycle.is_lyrics_paused(),
            window_visible,
            halo_ownership: self.halo_ownership.status(),
            error: d.error.clone(),
        }
    }

    fn push_status(&self) {
        let snap = self.snapshot();
        let _ = self.app_handle.emit("status-update", snap);
    }

    fn show_main_window(&self) {
        if let Some(win) = self.app_handle.get_webview_window("main") {
            let _ = win.unminimize();
            let _ = win.show();
            let _ = win.set_focus();
        }
        self.data.lock().unwrap().lifecycle.show_window();
        self.push_status();
    }

    fn hide_main_window(&self) {
        if let Some(win) = self.app_handle.get_webview_window("main") {
            let _ = win.hide();
        }
        self.data.lock().unwrap().lifecycle.hide_window();
        self.push_status();
    }

    fn reconnect_halo_now(&self) {
        println!("[halo] manual reconnect requested");
        self.halo_client.stop_reconnect();
        match self.halo_client.connect() {
            Ok(info) => {
                let mut d = self.data.lock().unwrap();
                d.halo_status = halo_status_from_state(HaloConnState::Connected).into();
                d.halo_device = Some(info);
                d.error.clear();
            }
            Err(e) => {
                {
                    let mut d = self.data.lock().unwrap();
                    d.halo_status = halo_status_from_state(HaloConnState::Waiting).into();
                    d.halo_device = None;
                    d.error = e;
                }
                self.halo_client.start_reconnect();
            }
        }
        self.push_status();
    }

    fn toggle_lyrics_paused(&self) {
        let next = {
            let mut d = self.data.lock().unwrap();
            let cur = d.lifecycle.is_lyrics_paused();
            d.lifecycle.set_lyrics_paused(!cur)
        };
        if let Some(item) = self.pause_menu_item.lock().unwrap().as_ref() {
            let _ = item.set_text(if next {
                "恢复歌词同步"
            } else {
                "暂停歌词同步"
            });
        }
        self.push_status();
    }

    fn perform_quit(&self, reason: &str) {
        if self.shutting_down.swap(true, Ordering::SeqCst) {
            return;
        }
        println!("[main] quit requested ({reason})");
        self.data.lock().unwrap().lifecycle.begin_release();
        self.push_status();

        // Stop active ticker first so no late HID frame overwrites the restored scene.
        self.display.reset("app-quit");
        let _ = self.halo_ownership.release(reason);

        if let Some(soda) = self.soda_service.lock().unwrap().as_ref() {
            soda.stop();
        }
        if let Some(monitor) = self.media_monitor.lock().unwrap().as_ref() {
            monitor.stop();
        }
        self.data.lock().unwrap().lifecycle.mark_exited();
        self.app_handle.exit(0);
    }

    fn handle_window_close_request(&self) {
        if self.shutting_down.load(Ordering::SeqCst) {
            return;
        }
        let close_behavior = {
            let mut d = self.data.lock().unwrap();
            if d.close_dialog_open {
                return;
            }
            let behavior = d.settings.close_behavior.clone();
            if behavior == "ask" {
                d.close_dialog_open = true;
            }
            behavior
        };

        match close_behavior.as_str() {
            "quit" => self.perform_quit("window-close-setting"),
            "minimize" => self.hide_main_window(),
            _ => {
                if let Some(win) = self.app_handle.get_webview_window("main") {
                    let _ = win.show();
                    let _ = win.set_focus();
                }
                let _ = self.app_handle.emit(
                    "confirm-close",
                    ConfirmClosePayload {
                        reason: "window-close",
                        title: "关闭 PixelLyrics",
                        message: "请选择关闭方式",
                        detail: "退出会停止歌词同步并恢复 Halo 接管前的显示；最小化后会继续在后台同步。",
                        confirm_text: "退出并还原",
                        cancel_text: "取消",
                        minimize_text: "最小化到托盘",
                    },
                );
            }
        }
    }
}

#[tauri::command]
fn get_status(state: State<'_, Arc<AppRuntime>>) -> StatusSnapshot {
    state.snapshot()
}

#[tauri::command]
fn get_hide_desktop_lyrics(state: State<'_, Arc<AppRuntime>>) -> bool {
    state.data.lock().unwrap().settings.hide_desktop_lyrics
}

#[derive(Deserialize)]
struct SetHideArgs {
    enabled: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct HideResult {
    hide_desktop_lyrics: bool,
}

#[tauri::command]
fn set_hide_desktop_lyrics(state: State<'_, Arc<AppRuntime>>, args: SetHideArgs) -> HideResult {
    let settings = {
        let mut d = state.data.lock().unwrap();
        d.settings.hide_desktop_lyrics = args.enabled;
        d.settings.clone()
    };
    if let Some(soda) = state.soda_service.lock().unwrap().as_ref() {
        soda.set_auto_hide_desktop_lyrics(args.enabled);
    }
    let _ = save_settings(&state.user_data_path, &settings);
    state.push_status();
    HideResult {
        hide_desktop_lyrics: args.enabled,
    }
}

#[derive(Deserialize)]
struct SetCloseBehaviorArgs {
    behavior: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CloseBehaviorResult {
    close_behavior: String,
}

#[tauri::command]
fn set_close_behavior(
    state: State<'_, Arc<AppRuntime>>,
    args: SetCloseBehaviorArgs,
) -> CloseBehaviorResult {
    let next = {
        let mut d = state.data.lock().unwrap();
        if matches!(args.behavior.as_str(), "ask" | "quit" | "minimize") {
            d.settings.close_behavior = args.behavior;
            let _ = save_settings(&state.user_data_path, &d.settings);
        }
        d.settings.close_behavior.clone()
    };
    state.push_status();
    CloseBehaviorResult {
        close_behavior: next,
    }
}

#[derive(Deserialize)]
struct ConfirmCloseArgs {
    action: String,
    #[serde(default)]
    remember: bool,
}

#[derive(Serialize)]
struct ConfirmCloseResult {
    quit: bool,
    hidden: bool,
}

#[tauri::command]
fn confirm_close_result(
    state: State<'_, Arc<AppRuntime>>,
    args: ConfirmCloseArgs,
) -> ConfirmCloseResult {
    {
        let mut d = state.data.lock().unwrap();
        d.close_dialog_open = false;
        if args.remember && matches!(args.action.as_str(), "quit" | "minimize") {
            d.settings.close_behavior = args.action.clone();
            let _ = save_settings(&state.user_data_path, &d.settings);
        }
    }
    state.push_status();

    match args.action.as_str() {
        "quit" => {
            let rt = Arc::clone(state.inner());
            std::thread::spawn(move || rt.perform_quit("window-close"));
            ConfirmCloseResult {
                quit: true,
                hidden: false,
            }
        }
        "minimize" => {
            state.hide_main_window();
            ConfirmCloseResult {
                quit: false,
                hidden: true,
            }
        }
        _ => ConfirmCloseResult {
            quit: false,
            hidden: false,
        },
    }
}

#[tauri::command]
fn reconnect_halo(state: State<'_, Arc<AppRuntime>>) {
    state.reconnect_halo_now();
}

#[tauri::command]
fn quit_app(state: State<'_, Arc<AppRuntime>>) {
    let rt = Arc::clone(state.inner());
    std::thread::spawn(move || rt.perform_quit("ui-quit"));
}

fn setup_services(app: &AppHandle) -> Arc<AppRuntime> {
    let user_data_path = resolve_user_data_path();
    let _ = std::fs::create_dir_all(&user_data_path);
    let settings = load_settings(&user_data_path);

    let rt_slot: Arc<Mutex<Option<Arc<AppRuntime>>>> = Arc::new(Mutex::new(None));

    // HaloClient callbacks
    let rt_status_cb = Arc::clone(&rt_slot);
    let rt_reconnect_cb = Arc::clone(&rt_slot);
    let halo_client = HaloClient::new(
        Some(Arc::new(move |conn_state, _msg, device| {
            if let Some(rt) = rt_status_cb.lock().unwrap().as_ref() {
                {
                    let mut d = rt.data.lock().unwrap();
                    d.halo_status = halo_status_from_state(conn_state).into();
                    d.halo_device = device;
                }
                rt.push_status();
            }
        })),
        Some(Arc::new(move |device| {
            if let Some(rt) = rt_reconnect_cb.lock().unwrap().as_ref().cloned() {
                let restore = {
                    let mut d = rt.data.lock().unwrap();
                    d.halo_status = halo_status_from_state(HaloConnState::Connected).into();
                    d.halo_device = device;
                    if !d.current_lyric.is_empty() {
                        Some(d.current_lyric.clone())
                    } else if d.instrumental {
                        Some(INSTRUMENTAL_TEXT.to_string())
                    } else {
                        None
                    }
                };
                rt.push_status();
                if let Some(text) = restore {
                    let display = Arc::clone(&rt.display);
                    tauri::async_runtime::spawn(async move {
                        let _ = display.send_text(&text, false).await;
                    });
                }
            }
        })),
    );

    let transport: Arc<dyn HaloTransport> = Arc::new(Arc::clone(&halo_client));
    let halo_ownership = HaloOwnership::new(Arc::clone(&transport));

    let ownership_for_ticker = Arc::clone(&halo_ownership);
    let display = DisplayStrategy::new(
        Arc::clone(&transport),
        DEFAULT_WINDOW_HOLD_MS,
        Some(Arc::new(move |ev| {
            if !ev.text.is_empty() {
                ownership_for_ticker.note_display(&ev.text, Some(&ev.mode));
            }
        })),
    );

    let rt_pipeline_cb = Arc::clone(&rt_slot);
    let pipeline = LyricPipeline::new(
        Arc::clone(&display),
        Arc::new(move |event| {
            if let Some(rt) = rt_pipeline_cb.lock().unwrap().as_ref() {
                {
                    let mut d = rt.data.lock().unwrap();
                    d.last_event = Some(event.clone());
                    if matches!(
                        event.event_type.as_str(),
                        "lyric-updated" | "track-info" | "track-changed"
                    ) {
                        d.instrumental = false;
                    }
                    d.display_status = if !event.status.is_empty() {
                        event.status.clone()
                    } else {
                        event.event_type.clone()
                    };
                    if event.event_type == "lyric-updated" {
                        d.current_lyric = event.text.clone();
                        d.error.clear();
                    } else if matches!(
                        event.event_type.as_str(),
                        "track-info" | "placeholder" | "track-changed"
                    ) {
                        d.current_lyric.clear();
                        d.display_lyric_hint = "等待歌词".into();
                    }
                }
                let _ = rt.app_handle.emit("lyric-event", event);
                rt.push_status();
            }
        }),
    );

    let song_state = SongStateManager::new(Arc::clone(&pipeline), Arc::clone(&display));

    let runtime = Arc::new(AppRuntime {
        app_handle: app.clone(),
        user_data_path: user_data_path.clone(),
        data: Mutex::new(RuntimeData {
            soda_status: "未启动".into(),
            halo_status: "未连接".into(),
            halo_device: None,
            current_lyric: String::new(),
            instrumental: false,
            display_status: "idle".into(),
            display_lyric_hint: String::new(),
            last_event: None,
            media_available: false,
            settings: settings.clone(),
            soda_running: None,
            soda_running_hint: String::new(),
            error: String::new(),
            lifecycle: AppLifecycle::new(),
            close_dialog_open: false,
        }),
        shutting_down: AtomicBool::new(false),
        halo_client: Arc::clone(&halo_client),
        display: Arc::clone(&display),
        halo_ownership: Arc::clone(&halo_ownership),
        pipeline: Arc::clone(&pipeline),
        song_state: Arc::clone(&song_state),
        soda_service: Mutex::new(None),
        media_monitor: Mutex::new(None),
        pause_menu_item: Mutex::new(None),
    });

    *rt_slot.lock().unwrap() = Some(Arc::clone(&runtime));

    // Initial Halo connect + capture pre-lyrics mode before starting lyrics bridge.
    match halo_client.connect() {
        Ok(info) => {
            {
                let mut d = runtime.data.lock().unwrap();
                d.halo_status = halo_status_from_state(HaloConnState::Connected).into();
                d.halo_device = Some(info);
            }
            let _ = halo_ownership.capture_before_lyrics();
        }
        Err(e) => {
            {
                let mut d = runtime.data.lock().unwrap();
                d.halo_status = halo_status_from_state(HaloConnState::Waiting).into();
                d.error = e;
            }
            let hc = Arc::clone(&halo_client);
            tauri::async_runtime::spawn(async move {
                hc.start_reconnect();
            });
        }
    }

    // Start Windows MediaSession monitor
    let rt_media = Arc::clone(&runtime);
    let rt_media_err = Arc::clone(&runtime);
    let monitor = MediaSessionMonitor::start(
        1000,
        Arc::new(move |track, _changed| {
            let rt = Arc::clone(&rt_media);
            rt.data.lock().unwrap().media_available = true;
            tauri::async_runtime::spawn(async move {
                let changed = rt.song_state.handle_media_update(track).await;
                if changed {
                    rt.push_status();
                }
            });
        }),
        Arc::new(move |err| {
            {
                let mut d = rt_media_err.data.lock().unwrap();
                d.media_available = false;
                d.error = format!("媒体会话：{err}");
            }
            rt_media_err.push_status();
        }),
    );
    *runtime.media_monitor.lock().unwrap() = Some(monitor);

    // Start SodaMusic HTTP bridge + check/patch asar (never auto-launch SodaMusic)
    let rt_soda_status = Arc::clone(&runtime);
    let rt_soda_payload = Arc::clone(&runtime);
    let soda = SodaLyricsDirectService::new(
        user_data_path,
        Arc::new(move |status| {
            {
                let mut d = rt_soda_status.data.lock().unwrap();
                d.soda_status = status.clone();
                if status.contains("纯音乐") {
                    d.instrumental = true;
                } else if d.instrumental {
                    d.instrumental = false;
                    d.display_lyric_hint.clear();
                }
            }
            rt_soda_status.push_status();
        }),
        Arc::new(move |payload| {
            let rt = Arc::clone(&rt_soda_payload);
            if rt.data.lock().unwrap().lifecycle.is_lyrics_paused() {
                return;
            }
            if payload.text.is_empty() && payload.hint.contains("纯音乐") {
                {
                    let mut d = rt.data.lock().unwrap();
                    d.instrumental = true;
                    d.current_lyric.clear();
                    d.display_lyric_hint = INSTRUMENTAL_TEXT.into();
                }
                rt.push_status();
                let display = Arc::clone(&rt.display);
                tauri::async_runtime::spawn(async move {
                    let _ = display.send_text(INSTRUMENTAL_TEXT, false).await;
                });
                return;
            }
            if !payload.text.is_empty() {
                {
                    let mut d = rt.data.lock().unwrap();
                    d.instrumental = false;
                    d.display_lyric_hint.clear();
                }
                rt.halo_ownership
                    .note_display(&payload.text, Some("cyclic-or-center"));
            }
            let song_state = Arc::clone(&rt.song_state);
            tauri::async_runtime::spawn(async move {
                song_state.handle_lyric(&payload).await;
            });
        }),
    );
    soda.set_auto_hide_desktop_lyrics(settings.hide_desktop_lyrics);
    *runtime.soda_service.lock().unwrap() = Some(Arc::clone(&soda));

    let soda_start = Arc::clone(&soda);
    tauri::async_runtime::spawn(async move {
        soda_start.start();
        let soda_prep = Arc::clone(&soda_start);
        let _ = tokio::task::spawn_blocking(move || {
            if let Err(e) = soda_prep.prepare_player(true) {
                println!("[soda] prepare_player error: {e}");
            }
        })
        .await;
    });

    // Poll SodaMusic process every 3s
    let rt_poll = Arc::clone(&runtime);
    tauri::async_runtime::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(3));
        loop {
            interval.tick().await;
            if rt_poll.shutting_down.load(Ordering::SeqCst) {
                break;
            }
            let running = tokio::task::spawn_blocking(is_soda_music_running)
                .await
                .unwrap_or(false);
            let changed = {
                let mut d = rt_poll.data.lock().unwrap();
                let prev = d.soda_running;
                d.soda_running = Some(running);
                d.soda_running_hint = if running {
                    HINT_SODA_RUNNING.into()
                } else {
                    String::new()
                };
                prev != Some(running)
            };
            if changed {
                rt_poll.push_status();
            }
        }
    });

    runtime
}

fn setup_tray(app: &AppHandle, runtime: &Arc<AppRuntime>) -> tauri::Result<()> {
    let show_item = MenuItem::with_id(app, "show", "打开主窗口", true, None::<&str>)?;
    let reconnect_item = MenuItem::with_id(app, "reconnect", "重新连接花在", true, None::<&str>)?;
    let pause_item = MenuItem::with_id(app, "toggle-pause", "暂停歌词同步", true, None::<&str>)?;
    let sep = PredefinedMenuItem::separator(app)?;
    let quit_item = MenuItem::with_id(app, "quit", "退出并释放花在", true, None::<&str>)?;

    *runtime.pause_menu_item.lock().unwrap() = Some(pause_item.clone());

    let menu = Menu::with_items(
        app,
        &[&show_item, &reconnect_item, &pause_item, &sep, &quit_item],
    )?;

    let rt_menu = Arc::clone(runtime);
    let rt_click = Arc::clone(runtime);

    let mut builder = TrayIconBuilder::new()
        .menu(&menu)
        .tooltip("PixelLyrics")
        .show_menu_on_left_click(false)
        .on_menu_event(move |_app, event| match event.id.as_ref() {
            "show" => rt_menu.show_main_window(),
            "reconnect" => rt_menu.reconnect_halo_now(),
            "toggle-pause" => rt_menu.toggle_lyrics_paused(),
            "quit" => {
                let rt = Arc::clone(&rt_menu);
                std::thread::spawn(move || rt.perform_quit("tray-quit"));
            }
            _ => {}
        })
        .on_tray_icon_event(move |_tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                rt_click.show_main_window();
            }
        });

    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    let _ = builder.build(app)?;
    Ok(())
}

pub fn run() {
    tauri::Builder::default()
        .setup(|app| {
            let runtime = setup_services(app.handle());
            setup_tray(app.handle(), &runtime)?;
            app.manage(Arc::clone(&runtime));

            if let Some(win) = app.get_webview_window("main") {
                let rt_close = Arc::clone(&runtime);
                win.on_window_event(move |event| {
                    if let WindowEvent::CloseRequested { api, .. } = event {
                        api.prevent_close();
                        rt_close.handle_window_close_request();
                    }
                });
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_status,
            get_hide_desktop_lyrics,
            set_hide_desktop_lyrics,
            set_close_behavior,
            confirm_close_result,
            reconnect_halo,
            quit_app,
        ])
        .run(tauri::generate_context!())
        .expect("error while running PixelLyrics");
}
