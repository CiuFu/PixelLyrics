use serde::Serialize;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use super::device::{default_rgb, CapturedMode, HaloTransport};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DisplaySnapshot {
    pub text: String,
    pub layout: Option<String>,
    pub saved_at: u64,
    pub source: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OwnershipStatus {
    pub state: String,
    pub snapshot: Option<DisplaySnapshot>,
    pub pre_takeover_mode: Option<CapturedMode>,
}

#[derive(Debug, Clone)]
pub struct ReleaseResult {
    pub restored: bool,
    pub method: String,
    pub restored_scene: Option<String>,
    pub reason: String,
}

struct Inner {
    state: String,
    snapshot: Option<DisplaySnapshot>,
    pre_takeover_mode: Option<CapturedMode>,
}

pub struct HaloOwnership {
    transport: Arc<dyn HaloTransport>,
    inner: Mutex<Inner>,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

impl HaloOwnership {
    pub fn new(transport: Arc<dyn HaloTransport>) -> Arc<Self> {
        Arc::new(Self {
            transport,
            inner: Mutex::new(Inner {
                state: "idle".into(),
                snapshot: None,
                pre_takeover_mode: None,
            }),
        })
    }

    pub fn status(&self) -> OwnershipStatus {
        let guard = self.inner.lock().unwrap();
        OwnershipStatus {
            state: guard.state.clone(),
            snapshot: guard.snapshot.clone(),
            pre_takeover_mode: guard.pre_takeover_mode.clone(),
        }
    }

    pub fn capture_before_lyrics(&self) -> CapturedMode {
        let captured = self.transport.capture_display_mode(500);
        self.inner.lock().unwrap().pre_takeover_mode = Some(captured.clone());
        captured
    }

    pub fn note_display(&self, text: &str, layout: Option<&str>) {
        let mut guard = self.inner.lock().unwrap();
        if guard.state == "releasing" {
            return;
        }
        guard.state = "active".into();
        guard.snapshot = Some(DisplaySnapshot {
            text: text.to_string(),
            layout: layout.map(String::from),
            saved_at: now_ms(),
            source: "pixellyrics-display".into(),
        });
    }

    /// True quit: restore pre-lyrics Halo scene if captured, otherwise fall back
    /// to clock scene so the device is not left stuck on lyrics, then disconnect HID.
    pub fn release(&self, reason: &str) -> ReleaseResult {
        let pre_mode = {
            let mut guard = self.inner.lock().unwrap();
            let active = guard.state == "active"
                || guard.snapshot.as_ref().is_some_and(|s| !s.text.is_empty())
                || guard.pre_takeover_mode.is_some();
            if !active {
                println!("[halo-ownership] idle — skip restore ({reason})");
                return ReleaseResult {
                    restored: false,
                    method: "none".into(),
                    restored_scene: None,
                    reason: "idle".into(),
                };
            }
            guard.state = "releasing".into();
            guard.pre_takeover_mode.clone()
        };

        println!("[halo-ownership] releasing ({reason})");
        let captured_scene = pre_mode
            .as_ref()
            .filter(|m| m.ok)
            .and_then(|m| m.scene.clone());

        let result = if let Some(scene) = captured_scene {
            match self.transport.restore_scene(&scene, default_rgb()) {
                Ok(()) => ReleaseResult {
                    restored: true,
                    method: "pre-takeover-scene".into(),
                    restored_scene: Some(scene.clone()),
                    reason: format!("restored-pre-lyrics-{scene}"),
                },
                Err(e) => ReleaseResult {
                    restored: false,
                    method: "none".into(),
                    restored_scene: None,
                    reason: format!("scene-restore-failed:{e}"),
                },
            }
        } else {
            match self.transport.restore_scene("clock", default_rgb()) {
                Ok(()) => ReleaseResult {
                    restored: true,
                    method: "clock-fallback".into(),
                    restored_scene: Some("clock".into()),
                    reason: "pre-takeover-unknown; restored-clock".into(),
                },
                Err(e) => ReleaseResult {
                    restored: false,
                    method: "none".into(),
                    restored_scene: None,
                    reason: format!("clock-fallback-failed:{e}"),
                },
            }
        };

        self.transport.stop_reconnect();
        self.transport.disconnect();
        self.inner.lock().unwrap().state = "idle".into();
        println!("[halo-ownership] released -> idle ({})", result.reason);
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::halo::constants::PACKET_LENGTH;

    struct FakeTransport {
        capture_scene: Option<String>,
        restored: Mutex<Vec<String>>,
        disconnected: Mutex<bool>,
    }

    impl HaloTransport for FakeTransport {
        fn send_packet(&self, _packet: [u8; PACKET_LENGTH]) -> Result<usize, String> {
            Ok(PACKET_LENGTH)
        }
        fn capture_display_mode(&self, _timeout_ms: i32) -> CapturedMode {
            CapturedMode {
                ok: self.capture_scene.is_some(),
                reason: "fake".into(),
                captured_at: 1,
                scene: self.capture_scene.clone(),
                scene_id: None,
                raw: Vec::new(),
            }
        }
        fn restore_scene(&self, scene: &str, _rgb: [u8; 3]) -> Result<(), String> {
            self.restored.lock().unwrap().push(scene.to_string());
            Ok(())
        }
        fn disconnect(&self) {
            *self.disconnected.lock().unwrap() = true;
        }
        fn stop_reconnect(&self) {}
    }

    #[test]
    fn restores_captured_scene_on_release() {
        let t = Arc::new(FakeTransport {
            capture_scene: Some("cyber".into()),
            restored: Mutex::new(Vec::new()),
            disconnected: Mutex::new(false),
        });
        let own = HaloOwnership::new(t.clone());
        own.capture_before_lyrics();
        own.note_display("hello", Some("center"));
        let res = own.release("quit");
        assert!(res.restored);
        assert_eq!(res.restored_scene.as_deref(), Some("cyber"));
        assert_eq!(t.restored.lock().unwrap().as_slice(), &["cyber"]);
        assert!(*t.disconnected.lock().unwrap());
    }

    #[test]
    fn falls_back_to_clock_when_capture_unknown() {
        let t = Arc::new(FakeTransport {
            capture_scene: None,
            restored: Mutex::new(Vec::new()),
            disconnected: Mutex::new(false),
        });
        let own = HaloOwnership::new(t.clone());
        own.note_display("hello", Some("center"));
        let res = own.release("quit");
        assert!(res.restored);
        assert_eq!(res.restored_scene.as_deref(), Some("clock"));
        assert_eq!(t.restored.lock().unwrap().as_slice(), &["clock"]);
    }
}
