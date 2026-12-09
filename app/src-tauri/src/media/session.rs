use serde::Serialize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSessionManager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus,
};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TrackInfo {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub playback_status: String,
    pub playing: bool,
    pub track_key: String,
    pub captured_at: u64,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub fn clean_text(value: &str, max_len: usize) -> String {
    let filtered: String = value
        .chars()
        .filter(|&c| {
            let cp = c as u32;
            cp >= 0x20 && cp != 0x7F
        })
        .collect();
    filtered.trim().chars().take(max_len).collect()
}

pub fn build_track_key(id: &str, artist: &str, title: &str) -> String {
    format!(
        "{} | {} | {}",
        clean_text(id, 300),
        clean_text(artist, 200),
        clean_text(title, 200)
    )
}

fn playback_status_str(status: GlobalSystemMediaTransportControlsSessionPlaybackStatus) -> &'static str {
    match status {
        GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing => "playing",
        GlobalSystemMediaTransportControlsSessionPlaybackStatus::Paused => "paused",
        GlobalSystemMediaTransportControlsSessionPlaybackStatus::Stopped => "stopped",
        GlobalSystemMediaTransportControlsSessionPlaybackStatus::Closed => "closed",
        GlobalSystemMediaTransportControlsSessionPlaybackStatus::Opened => "opened",
        GlobalSystemMediaTransportControlsSessionPlaybackStatus::Changing => "changing",
        _ => "unknown",
    }
}

fn poll_primary_session(
    manager: &GlobalSystemMediaTransportControlsSessionManager,
) -> Result<Option<TrackInfo>, String> {
    let sessions = manager
        .GetSessions()
        .map_err(|e| format!("GetSessions failed: {e}"))?;
    let count = sessions.Size().unwrap_or(0);
    let mut paused_candidate: Option<TrackInfo> = None;

    for idx in 0..count {
        let Ok(session) = sessions.GetAt(idx) else {
            continue;
        };
        let status_str = session
            .GetPlaybackInfo()
            .and_then(|info| info.PlaybackStatus())
            .map(playback_status_str)
            .unwrap_or("unknown");

        if status_str != "playing" && status_str != "paused" {
            continue;
        }

        let Ok(props_op) = session.TryGetMediaPropertiesAsync() else {
            continue;
        };
        let Ok(props) = props_op.get() else {
            continue;
        };

        let title = clean_text(&props.Title().map(|s| s.to_string()).unwrap_or_default(), 200);
        if title.is_empty() {
            continue;
        }
        let artist = clean_text(&props.Artist().map(|s| s.to_string()).unwrap_or_default(), 200);
        let album = clean_text(&props.AlbumTitle().map(|s| s.to_string()).unwrap_or_default(), 200);
        let id = clean_text(
            &session
                .SourceAppUserModelId()
                .map(|s| s.to_string())
                .unwrap_or_default(),
            300,
        );
        let track_key = build_track_key(&id, &artist, &title);
        let track = TrackInfo {
            id,
            title,
            artist,
            album,
            playback_status: status_str.to_string(),
            playing: status_str == "playing",
            track_key,
            captured_at: now_ms(),
        };

        if status_str == "playing" {
            return Ok(Some(track));
        }
        if paused_candidate.is_none() {
            paused_candidate = Some(track);
        }
    }

    Ok(paused_candidate)
}

pub type TrackCallback = Arc<dyn Fn(Option<TrackInfo>, bool) + Send + Sync>;
pub type MediaErrorCallback = Arc<dyn Fn(String) + Send + Sync>;

pub struct MediaSessionMonitor {
    running: Arc<AtomicBool>,
}

impl MediaSessionMonitor {
    pub fn start(
        poll_interval_ms: u64,
        on_track: TrackCallback,
        on_error: MediaErrorCallback,
    ) -> Self {
        let running = Arc::new(AtomicBool::new(true));
        let flag = Arc::clone(&running);

        std::thread::Builder::new()
            .name("media-session-monitor".into())
            .spawn(move || {
                // Initialize WinRT/COM MTA on this dedicated thread.
                unsafe {
                    let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                }

                let manager = match GlobalSystemMediaTransportControlsSessionManager::RequestAsync()
                    .and_then(|op| op.get())
                {
                    Ok(m) => m,
                    Err(e) => {
                        on_error(format!("WinRT MediaSession unavailable: {e}"));
                        return;
                    }
                };

                let mut last_key = String::new();
                while flag.load(Ordering::SeqCst) {
                    match poll_primary_session(&manager) {
                        Ok(track) => {
                            let next_key = track
                                .as_ref()
                                .map(|t| t.track_key.clone())
                                .unwrap_or_default();
                            let changed = next_key != last_key;
                            last_key = next_key;
                            on_track(track, changed);
                        }
                        Err(e) => {
                            on_error(e);
                        }
                    }
                    std::thread::sleep(Duration::from_millis(poll_interval_ms));
                }
            })
            .expect("spawn media-session-monitor thread");

        Self { running }
    }

    pub fn stop(&self) {
        self.running.store(false, Ordering::SeqCst);
    }
}
