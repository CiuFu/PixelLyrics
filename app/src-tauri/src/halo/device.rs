use hidapi::{HidApi, HidDevice};
use serde::Serialize;
use std::ffi::CString;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::constants::{
    CONTROL_USAGE, CONTROL_USAGE_PAGE, DEFAULT_RGB, INTERFACE_NUMBER, PACKET_LENGTH, PRODUCT_ID,
    VENDOR_ID,
};
use super::packets::{
    build_pixel_state_query_packet, build_scene_packet, parse_pixel_state_response,
};

pub const DEFAULT_RECONNECT_INTERVAL_MS: u64 = 2000;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HaloDeviceInfo {
    pub product: String,
    pub manufacturer: String,
    pub vendor_id: String,
    pub product_id: String,
    pub interface_number: i32,
    pub usage_page: String,
    pub usage: u16,
    pub path: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HaloConnState {
    Disconnected,
    Connected,
    Reconnecting,
    Waiting,
}

impl HaloConnState {
    pub fn as_str(&self) -> &'static str {
        match self {
            HaloConnState::Disconnected => "disconnected",
            HaloConnState::Connected => "connected",
            HaloConnState::Reconnecting => "reconnecting",
            HaloConnState::Waiting => "waiting",
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CapturedMode {
    pub ok: bool,
    pub reason: String,
    pub captured_at: u64,
    pub scene: Option<String>,
    pub scene_id: Option<u8>,
    pub raw: Vec<u8>,
}

/// Abstraction so DisplayStrategy and HaloOwnership can be unit-tested without hardware.
pub trait HaloTransport: Send + Sync {
    fn send_packet(&self, packet: [u8; PACKET_LENGTH]) -> Result<usize, String>;
    fn capture_display_mode(&self, timeout_ms: i32) -> CapturedMode;
    fn restore_scene(&self, scene: &str, rgb: [u8; 3]) -> Result<(), String>;
    fn disconnect(&self);
    fn stop_reconnect(&self);
}

pub type StatusCallback = Arc<dyn Fn(HaloConnState, String, Option<HaloDeviceInfo>) + Send + Sync>;
pub type ReconnectCallback = Arc<dyn Fn(Option<HaloDeviceInfo>) + Send + Sync>;

struct Inner {
    device: Option<HidDevice>,
    info: Option<HaloDeviceInfo>,
    state: HaloConnState,
    last_error: Option<String>,
}

pub struct HaloClient {
    inner: Mutex<Inner>,
    reconnect_running: AtomicBool,
    reconnect_interval_ms: u64,
    on_status: Option<StatusCallback>,
    on_reconnect: Option<ReconnectCallback>,
}

fn hex4(v: u16) -> String {
    format!("0x{v:04X}")
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

impl HaloClient {
    pub fn new(
        on_status: Option<StatusCallback>,
        on_reconnect: Option<ReconnectCallback>,
    ) -> Arc<Self> {
        Arc::new(Self {
            inner: Mutex::new(Inner {
                device: None,
                info: None,
                state: HaloConnState::Disconnected,
                last_error: None,
            }),
            reconnect_running: AtomicBool::new(false),
            reconnect_interval_ms: DEFAULT_RECONNECT_INTERVAL_MS,
            on_status,
            on_reconnect,
        })
    }

    fn emit(&self, state: HaloConnState, message: impl Into<String>, info: Option<HaloDeviceInfo>) {
        let msg = message.into();
        println!("{msg}");
        if let Some(cb) = &self.on_status {
            cb(state, msg, info);
        }
    }

    pub fn is_connected(&self) -> bool {
        let guard = self.inner.lock().unwrap();
        guard.device.is_some() && guard.state == HaloConnState::Connected
    }

    pub fn device_info(&self) -> Option<HaloDeviceInfo> {
        self.inner.lock().unwrap().info.clone()
    }

    pub fn connect(&self) -> Result<HaloDeviceInfo, String> {
        {
            let guard = self.inner.lock().unwrap();
            if guard.device.is_some() && guard.state == HaloConnState::Connected {
                if let Some(info) = &guard.info {
                    return Ok(info.clone());
                }
            }
        }

        let api = HidApi::new().map_err(|e| format!("HID init failed: {e}"))?;
        let mut candidates: Vec<(CString, HaloDeviceInfo)> = Vec::new();
        for dev in api.device_list() {
            if dev.vendor_id() != VENDOR_ID || dev.product_id() != PRODUCT_ID {
                continue;
            }
            if dev.interface_number() != INTERFACE_NUMBER {
                continue;
            }
            if dev.usage_page() != CONTROL_USAGE_PAGE || dev.usage() != CONTROL_USAGE {
                continue;
            }
            let product = dev.product_string().unwrap_or("").to_string();
            let product_lower = product.to_lowercase();
            if !product_lower.contains("halo") && !product_lower.contains("pixelbar") {
                continue;
            }
            let info = HaloDeviceInfo {
                product,
                manufacturer: dev.manufacturer_string().unwrap_or("").to_string(),
                vendor_id: hex4(dev.vendor_id()),
                product_id: hex4(dev.product_id()),
                interface_number: dev.interface_number(),
                usage_page: hex4(dev.usage_page()),
                usage: dev.usage(),
                path: dev.path().to_string_lossy().to_string(),
            };
            candidates.push((dev.path().to_owned(), info));
        }

        if candidates.is_empty() {
            let err = format!(
                "Halo PixelBar HID control interface was not found (need VID {} PID {} interface {} usage {}/{}, product containing halo/pixelbar)",
                hex4(VENDOR_ID),
                hex4(PRODUCT_ID),
                INTERFACE_NUMBER,
                hex4(CONTROL_USAGE_PAGE),
                CONTROL_USAGE
            );
            self.inner.lock().unwrap().last_error = Some(err.clone());
            return Err(err);
        }

        let mut errors = Vec::new();
        for (path_cstr, info) in candidates {
            match api.open_path(&path_cstr) {
                Ok(handle) => {
                    {
                        let mut guard = self.inner.lock().unwrap();
                        guard.device = Some(handle);
                        guard.info = Some(info.clone());
                        guard.state = HaloConnState::Connected;
                        guard.last_error = None;
                    }
                    self.emit(HaloConnState::Connected, "[halo] connected", Some(info.clone()));
                    return Ok(info);
                }
                Err(e) => {
                    errors.push(format!("usagePage={}: {e}", info.usage_page));
                }
            }
        }

        let msg = format!("No openable Halo PixelBar HID channel: {}", errors.join("; "));
        {
            let mut guard = self.inner.lock().unwrap();
            guard.device = None;
            guard.info = None;
            guard.state = HaloConnState::Waiting;
            guard.last_error = Some(msg.clone());
        }
        Err(msg)
    }

    pub fn start_reconnect(self: &Arc<Self>) {
        if self.reconnect_running.swap(true, Ordering::SeqCst) {
            return;
        }
        {
            let mut guard = self.inner.lock().unwrap();
            guard.state = HaloConnState::Reconnecting;
        }
        self.emit(HaloConnState::Reconnecting, "[halo] reconnect attempt", None);

        let client = Arc::clone(self);
        let interval = Duration::from_millis(self.reconnect_interval_ms);
        tokio::spawn(async move {
            while client.reconnect_running.load(Ordering::SeqCst) {
                tokio::time::sleep(interval).await;
                if !client.reconnect_running.load(Ordering::SeqCst) {
                    break;
                }
                if client.is_connected() {
                    client.reconnect_running.store(false, Ordering::SeqCst);
                    break;
                }
                {
                    let mut guard = client.inner.lock().unwrap();
                    guard.device = None;
                    guard.info = None;
                    guard.state = HaloConnState::Reconnecting;
                }
                client.emit(HaloConnState::Reconnecting, "[halo] reconnect attempt", None);
                match client.connect() {
                    Ok(info) => {
                        client.reconnect_running.store(false, Ordering::SeqCst);
                        client.emit(
                            HaloConnState::Connected,
                            "[halo] reconnect success",
                            Some(info.clone()),
                        );
                        if let Some(cb) = &client.on_reconnect {
                            cb(Some(info));
                        }
                        break;
                    }
                    Err(e) => {
                        {
                            let mut guard = client.inner.lock().unwrap();
                            guard.state = HaloConnState::Waiting;
                            guard.last_error = Some(e.clone());
                        }
                        client.emit(
                            HaloConnState::Waiting,
                            format!("[halo] reconnect failed: {e}"),
                            None,
                        );
                    }
                }
            }
        });
    }

    fn mark_disconnected(self: &Arc<Self>, err: &str) {
        let was_connected = {
            let mut guard = self.inner.lock().unwrap();
            let prev = guard.state;
            guard.device = None;
            guard.info = None;
            guard.last_error = Some(err.to_string());
            guard.state = HaloConnState::Waiting;
            prev != HaloConnState::Disconnected
        };
        if was_connected {
            self.emit(HaloConnState::Waiting, "[halo] disconnected", None);
        }
        self.start_reconnect();
    }
}

impl HaloTransport for Arc<HaloClient> {
    fn send_packet(&self, packet: [u8; PACKET_LENGTH]) -> Result<usize, String> {
        {
            let guard = self.inner.lock().unwrap();
            if guard.state == HaloConnState::Reconnecting {
                return Err("Halo device reconnecting".into());
            }
        }

        if !self.is_connected() {
            if let Err(e) = self.connect() {
                self.mark_disconnected(&e);
                return Err(format!("Halo device not connected: {e}"));
            }
        }

        let write_res = {
            let guard = self.inner.lock().unwrap();
            match guard.device.as_ref() {
                Some(dev) => dev.write(&packet).map_err(|e| format!("HID write failed: {e}")),
                None => Err("Halo device handle missing".into()),
            }
        };

        match write_res {
            Ok(n) => Ok(n),
            Err(e) => {
                self.mark_disconnected(&e);
                Err(e)
            }
        }
    }

    fn capture_display_mode(&self, timeout_ms: i32) -> CapturedMode {
        let captured_at = now_ms();
        if !self.is_connected() {
            if let Err(e) = self.connect() {
                self.mark_disconnected(&e);
                return CapturedMode {
                    ok: false,
                    reason: format!("not-connected:{e}"),
                    captured_at,
                    scene: None,
                    scene_id: None,
                    raw: Vec::new(),
                };
            }
        }

        let query = match build_pixel_state_query_packet() {
            Ok(p) => p,
            Err(e) => {
                return CapturedMode {
                    ok: false,
                    reason: e,
                    captured_at,
                    scene: None,
                    scene_id: None,
                    raw: Vec::new(),
                };
            }
        };

        if let Err(e) = self.send_packet(query) {
            return CapturedMode {
                ok: false,
                reason: e,
                captured_at,
                scene: None,
                scene_id: None,
                raw: Vec::new(),
            };
        }

        let mut buf = [0u8; PACKET_LENGTH];
        let read_res = {
            let guard = self.inner.lock().unwrap();
            match guard.device.as_ref() {
                Some(dev) => dev.read_timeout(&mut buf, timeout_ms),
                None => {
                    return CapturedMode {
                        ok: false,
                        reason: "device-missing".into(),
                        captured_at,
                        scene: None,
                        scene_id: None,
                        raw: Vec::new(),
                    };
                }
            }
        };

        match read_res {
            Ok(len) => {
                let parsed = parse_pixel_state_response(&buf[..len]);
                let ok = parsed.ok && parsed.scene.is_some();
                println!(
                    "[halo] captured mode before lyrics: scene={} bytes={}",
                    parsed.scene.as_deref().unwrap_or("(unknown)"),
                    len
                );
                CapturedMode {
                    ok,
                    reason: if ok {
                        "captured".into()
                    } else {
                        "response-unparsed-or-no-scene".into()
                    },
                    captured_at,
                    scene: parsed.scene,
                    scene_id: parsed.scene_id,
                    raw: parsed.raw,
                }
            }
            Err(e) => CapturedMode {
                ok: false,
                reason: format!("read-failed:{e}"),
                captured_at,
                scene: None,
                scene_id: None,
                raw: Vec::new(),
            },
        }
    }

    fn restore_scene(&self, scene: &str, rgb: [u8; 3]) -> Result<(), String> {
        println!("[halo] restore scene {scene}");
        if !self.is_connected() {
            self.connect()
                .map_err(|e| format!("Cannot restore scene — device not connected: {e}"))?;
        }
        let pkt = build_scene_packet(scene, rgb)?;
        self.send_packet(pkt)?;
        println!("[halo] scene restored: {scene}");
        Ok(())
    }

    fn disconnect(&self) {
        self.stop_reconnect();
        let was_connected = {
            let mut guard = self.inner.lock().unwrap();
            let prev = guard.state;
            guard.device = None;
            guard.info = None;
            guard.state = HaloConnState::Disconnected;
            prev == HaloConnState::Connected
        };
        if was_connected {
            self.emit(HaloConnState::Disconnected, "[halo] disconnected", None);
        }
    }

    fn stop_reconnect(&self) {
        self.reconnect_running.store(false, Ordering::SeqCst);
    }
}

pub fn default_rgb() -> [u8; 3] {
    DEFAULT_RGB
}
