use serde::Serialize;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::halo::display::DisplayStrategy;
use crate::halo::layout::normalize_lyric_text;
use crate::lyrics::soda::SodaPayload;
use crate::media::session::TrackInfo;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PipelineEvent {
    #[serde(rename = "type")]
    pub event_type: String,
    pub text: String,
    pub track: Option<TrackInfo>,
    pub timestamp: u64,
    pub status: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PipelineStatus {
    pub last_text: String,
    pub sent_count: u64,
    pub track_epoch: u64,
    pub last_event: Option<PipelineEvent>,
}

pub type PipelineEventCallback = Arc<dyn Fn(PipelineEvent) + Send + Sync>;

struct State {
    current_track: Option<TrackInfo>,
    current_displayed_text: String,
    lyric_version: u64,
    track_epoch: u64,
    sent_count: u64,
    skipped_count: u64,
    error_count: u64,
    last_error: String,
    last_event: Option<PipelineEvent>,
}

pub struct LyricPipeline {
    display: Arc<DisplayStrategy>,
    state: Mutex<State>,
    on_event: PipelineEventCallback,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

impl LyricPipeline {
    pub fn new(display: Arc<DisplayStrategy>, on_event: PipelineEventCallback) -> Arc<Self> {
        Arc::new(Self {
            display,
            state: Mutex::new(State {
                current_track: None,
                current_displayed_text: String::new(),
                lyric_version: 0,
                track_epoch: 0,
                sent_count: 0,
                skipped_count: 0,
                error_count: 0,
                last_error: String::new(),
                last_event: None,
            }),
            on_event,
        })
    }

    pub fn set_track(&self, track: Option<TrackInfo>) {
        self.state.lock().unwrap().current_track = track;
    }

    pub fn status(&self) -> PipelineStatus {
        let st = self.state.lock().unwrap();
        PipelineStatus {
            last_text: st.current_displayed_text.clone(),
            sent_count: st.sent_count,
            track_epoch: st.track_epoch,
            last_event: st.last_event.clone(),
        }
    }

    fn emit_event(&self, event_type: &str, text: &str, track: Option<TrackInfo>, status: &str) {
        let ev = PipelineEvent {
            event_type: event_type.to_string(),
            text: text.to_string(),
            track,
            timestamp: now_ms(),
            status: status.to_string(),
        };
        self.state.lock().unwrap().last_event = Some(ev.clone());
        (self.on_event)(ev);
    }

    pub fn publish_track_info(&self, text: &str, track: Option<TrackInfo>) {
        self.emit_event("track-info", text, track, "track-info");
    }

    pub fn clear(&self, reason: &str, track: Option<TrackInfo>) {
        {
            let mut st = self.state.lock().unwrap();
            st.current_displayed_text.clear();
            st.track_epoch += 1;
            st.last_error.clear();
            st.current_track = track;
        }
        self.display.reset(reason);
    }

    pub fn track_changed(&self, reason: &str, track: Option<TrackInfo>) {
        self.clear(reason, track.clone());
        self.emit_event("track-changed", "", track, "track-changed");
    }

    pub async fn handle_lyric(&self, payload: &SodaPayload) {
        let text = normalize_lyric_text(&payload.text);
        if text.is_empty() {
            self.state.lock().unwrap().skipped_count += 1;
            return;
        }

        let previous_displayed = {
            let mut st = self.state.lock().unwrap();
            if st.current_displayed_text == text {
                st.skipped_count += 1;
                return;
            }
            let prev = st.current_displayed_text.clone();
            // Lock immediately so ~1s soda heartbeats do not cancel an active cyclic ticker.
            st.current_displayed_text = text.clone();
            prev
        };

        match self.display.send_text(&text, false).await {
            Ok(res) => {
                if res.cancelled || res.already_running {
                    return;
                }
                let track = {
                    let mut st = self.state.lock().unwrap();
                    st.lyric_version += 1;
                    st.sent_count += 1;
                    st.last_error.clear();
                    st.current_track.clone()
                };
                println!("[halo] send lyric text={text} mode={}", res.mode);
                self.emit_event("lyric-updated", &text, track, "playing");
            }
            Err(e) => {
                let mut st = self.state.lock().unwrap();
                st.error_count += 1;
                st.last_error = e.clone();
                st.current_displayed_text = previous_displayed;
                println!("[pipeline] Halo 发送失败：{e}");
            }
        }
    }
}
