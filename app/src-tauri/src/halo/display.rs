use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::constants::{DEFAULT_RGB, DISPLAY_WIDTH_UNITS};
use super::device::HaloTransport;
use super::layout::build_scroll_windows;
use super::packets::{build_layout_packet, build_text_packet};

pub const DEFAULT_WINDOW_HOLD_MS: u64 = 300;
pub const DEFAULT_MAX_WINDOWS: usize = 200;
pub const DEFAULT_CENTER_LAYOUT_DELAY_MS: u64 = 80;

#[derive(Debug, Clone)]
pub struct DisplaySendResult {
    pub success: bool,
    pub cancelled: bool,
    pub already_running: bool,
    pub mode: String,
    pub full_text: String,
    pub windows: Vec<String>,
    pub window_count: usize,
}

#[derive(Debug, Clone)]
pub struct TickerEvent {
    pub window_index: usize,
    pub window_count: usize,
    pub text: String,
    pub full_text: String,
    pub mode: String,
}

pub type TickerCallback = Arc<dyn Fn(TickerEvent) + Send + Sync>;

struct State {
    current_mode: Option<String>,
    current_full_text: String,
    current_windows: Vec<String>,
    current_window_index: usize,
    ticker_running: bool,
}

pub struct DisplayStrategy {
    transport: Arc<dyn HaloTransport>,
    window_hold_ms: u64,
    max_windows: usize,
    center_layout_delay_ms: u64,
    rgb: [u8; 3],
    display_width_units: usize,
    sequence_id: AtomicU64,
    state: Mutex<State>,
    on_ticker: Option<TickerCallback>,
}

impl DisplayStrategy {
    pub fn new(
        transport: Arc<dyn HaloTransport>,
        window_hold_ms: u64,
        on_ticker: Option<TickerCallback>,
    ) -> Arc<Self> {
        Arc::new(Self {
            transport,
            window_hold_ms,
            max_windows: DEFAULT_MAX_WINDOWS,
            center_layout_delay_ms: DEFAULT_CENTER_LAYOUT_DELAY_MS,
            rgb: DEFAULT_RGB,
            display_width_units: DISPLAY_WIDTH_UNITS,
            sequence_id: AtomicU64::new(0),
            state: Mutex::new(State {
                current_mode: None,
                current_full_text: String::new(),
                current_windows: Vec::new(),
                current_window_index: 0,
                ticker_running: false,
            }),
            on_ticker,
        })
    }

    pub fn reset(&self, reason: &str) {
        self.sequence_id.fetch_add(1, Ordering::SeqCst);
        let mut st = self.state.lock().unwrap();
        st.current_mode = None;
        st.current_full_text.clear();
        st.current_windows.clear();
        st.current_window_index = 0;
        st.ticker_running = false;
        println!("[display] 显示已重置（{reason}）");
    }

    /// Send text to Halo. Short lines center immediately; long lines start a
    /// cancellable background cyclic ticker task so callers never block.
    pub async fn send_text(
        self: &Arc<Self>,
        text: &str,
        force_center: bool,
    ) -> Result<DisplaySendResult, String> {
        let layout = build_scroll_windows(text, Some(self.display_width_units), None)?;
        let full_text = layout.normalized_text;
        if full_text.is_empty() || layout.windows.is_empty() {
            return Ok(DisplaySendResult {
                success: false,
                cancelled: false,
                already_running: false,
                mode: "center".into(),
                full_text: String::new(),
                windows: Vec::new(),
                window_count: 0,
            });
        }

        let mode = if !force_center && layout.windows.len() > 1 {
            "cyclic".to_string()
        } else {
            "center".to_string()
        };

        let windows: Vec<String> = if mode == "center" {
            vec![layout.windows[0].text.clone()]
        } else {
            layout.windows.iter().map(|w| w.text.clone()).collect()
        };

        {
            let st = self.state.lock().unwrap();
            let same_in_progress = st.current_full_text == full_text
                && if mode == "cyclic" {
                    st.ticker_running
                } else {
                    st.current_mode.as_deref() == Some("center")
                };
            if same_in_progress {
                return Ok(DisplaySendResult {
                    success: true,
                    cancelled: false,
                    already_running: true,
                    mode,
                    full_text,
                    windows: st.current_windows.clone(),
                    window_count: st.current_windows.len(),
                });
            }
        }

        let active_seq = self.sequence_id.fetch_add(1, Ordering::SeqCst) + 1;
        {
            let mut st = self.state.lock().unwrap();
            st.current_full_text = full_text.clone();
            st.current_windows = windows.clone();
            st.current_window_index = 0;
            st.ticker_running = mode == "cyclic";
            st.current_mode = Some(mode.clone());
        }

        // Write center layout before text frames.
        let layout_pkt = build_layout_packet("center", self.rgb)?;
        self.transport.send_packet(layout_pkt)?;
        if self.center_layout_delay_ms > 0 {
            tokio::time::sleep(Duration::from_millis(self.center_layout_delay_ms)).await;
        }

        if active_seq != self.sequence_id.load(Ordering::SeqCst) {
            return Ok(DisplaySendResult {
                success: false,
                cancelled: true,
                already_running: false,
                mode,
                full_text,
                windows: Vec::new(),
                window_count: 0,
            });
        }

        // Write the first window synchronously so errors surface immediately.
        let first_text = windows[0].clone();
        let text_pkt = build_text_packet(&first_text)?;
        self.transport.send_packet(text_pkt)?;
        if let Some(cb) = &self.on_ticker {
            cb(TickerEvent {
                window_index: 0,
                window_count: windows.len(),
                text: first_text,
                full_text: full_text.clone(),
                mode: mode.clone(),
            });
        }

        if mode == "cyclic" && windows.len() > 1 {
            let this = Arc::clone(self);
            let windows_bg = windows.clone();
            let full_bg = full_text.clone();
            tokio::spawn(async move {
                let hold = Duration::from_millis(this.window_hold_ms);
                for iteration in 1..this.max_windows {
                    if hold > Duration::ZERO {
                        tokio::time::sleep(hold).await;
                    }
                    if active_seq != this.sequence_id.load(Ordering::SeqCst) {
                        this.state.lock().unwrap().ticker_running = false;
                        return;
                    }
                    let idx = iteration % windows_bg.len();
                    let win_text = &windows_bg[idx];
                    this.state.lock().unwrap().current_window_index = idx;
                    match build_text_packet(win_text).and_then(|p| this.transport.send_packet(p)) {
                        Ok(_) => {
                            if let Some(cb) = &this.on_ticker {
                                cb(TickerEvent {
                                    window_index: idx,
                                    window_count: windows_bg.len(),
                                    text: win_text.clone(),
                                    full_text: full_bg.clone(),
                                    mode: "cyclic".into(),
                                });
                            }
                        }
                        Err(e) => {
                            println!("[ticker] write failed: {e}");
                            this.state.lock().unwrap().ticker_running = false;
                            return;
                        }
                    }
                }
                this.state.lock().unwrap().ticker_running = false;
            });
        }

        Ok(DisplaySendResult {
            success: true,
            cancelled: false,
            already_running: false,
            mode,
            full_text,
            window_count: windows.len(),
            windows,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::halo::constants::PACKET_LENGTH;
    use crate::halo::device::CapturedMode;

    struct MockTransport {
        packets: Mutex<Vec<[u8; PACKET_LENGTH]>>,
    }

    impl MockTransport {
        fn new() -> Arc<Self> {
            Arc::new(Self {
                packets: Mutex::new(Vec::new()),
            })
        }
    }

    impl HaloTransport for MockTransport {
        fn send_packet(&self, packet: [u8; PACKET_LENGTH]) -> Result<usize, String> {
            self.packets.lock().unwrap().push(packet);
            Ok(PACKET_LENGTH)
        }
        fn capture_display_mode(&self, _timeout_ms: i32) -> CapturedMode {
            CapturedMode {
                ok: false,
                reason: "mock".into(),
                captured_at: 0,
                scene: None,
                scene_id: None,
                raw: Vec::new(),
            }
        }
        fn restore_scene(&self, _scene: &str, _rgb: [u8; 3]) -> Result<(), String> {
            Ok(())
        }
        fn disconnect(&self) {}
        fn stop_reconnect(&self) {}
    }

    #[tokio::test]
    async fn short_text_sends_layout_and_single_text_packet() {
        let mock = MockTransport::new();
        let display = DisplayStrategy::new(mock.clone(), 10, None);
        let res = display.send_text("晴天", false).await.unwrap();
        assert!(res.success);
        assert_eq!(res.mode, "center");
        assert_eq!(res.window_count, 1);
        // Layout packet + text packet = 2 packets
        assert_eq!(mock.packets.lock().unwrap().len(), 2);

        // Sending same line again is skipped
        let res2 = display.send_text("晴天", false).await.unwrap();
        assert!(res2.already_running);
        assert_eq!(mock.packets.lock().unwrap().len(), 2);
    }
}
