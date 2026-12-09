use std::sync::{Arc, Mutex};

use crate::halo::display::DisplayStrategy;
use crate::lyrics::soda::SodaPayload;
use crate::media::session::TrackInfo;
use crate::pipeline::LyricPipeline;

pub fn format_track_display(track: Option<&TrackInfo>) -> String {
    let Some(t) = track else {
        return String::new();
    };
    let title = t.title.trim();
    let artist = t.artist.trim();
    if !title.is_empty() && !artist.is_empty() {
        format!("{title} - {artist}")
    } else if !title.is_empty() {
        title.to_string()
    } else {
        artist.to_string()
    }
}

struct State {
    current_track: Option<TrackInfo>,
    current_track_key: String,
    track_change_count: u64,
}

pub struct SongStateManager {
    pipeline: Arc<LyricPipeline>,
    display: Arc<DisplayStrategy>,
    state: Mutex<State>,
}

impl SongStateManager {
    pub fn new(pipeline: Arc<LyricPipeline>, display: Arc<DisplayStrategy>) -> Arc<Self> {
        Arc::new(Self {
            pipeline,
            display,
            state: Mutex::new(State {
                current_track: None,
                current_track_key: String::new(),
                track_change_count: 0,
            }),
        })
    }

    pub fn current_track(&self) -> Option<TrackInfo> {
        self.state.lock().unwrap().current_track.clone()
    }

    pub async fn handle_media_update(&self, track: Option<TrackInfo>) -> bool {
        let next_key = track
            .as_ref()
            .map(|t| t.track_key.clone())
            .unwrap_or_default();

        let changed = {
            let mut st = self.state.lock().unwrap();
            if next_key == st.current_track_key {
                if track.is_some() {
                    st.current_track = track;
                }
                false
            } else {
                st.current_track = track.clone();
                st.current_track_key = next_key.clone();
                st.track_change_count += 1;
                true
            }
        };

        self.pipeline.set_track(self.current_track());
        if !changed {
            return false;
        }

        let reason = if next_key.is_empty() {
            "track-cleared"
        } else {
            "track-changed"
        };
        let current = self.current_track();
        self.pipeline.track_changed(reason, current.clone());

        let display_text = format_track_display(current.as_ref());
        let publish_text = if !display_text.is_empty() {
            display_text.clone()
        } else {
            current.as_ref().map(|t| t.title.clone()).unwrap_or_default()
        };
        self.pipeline.publish_track_info(&publish_text, current);

        if !display_text.is_empty() {
            if let Err(e) = self.display.send_text(&display_text, false).await {
                println!("[song-state] 切歌显示失败：{e}");
            }
        }
        true
    }

    pub async fn handle_lyric(&self, payload: &SodaPayload) {
        self.pipeline.handle_lyric(payload).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_track_display_variants() {
        let full = TrackInfo {
            id: "soda".into(),
            title: "晴天".into(),
            artist: "周杰伦".into(),
            album: "".into(),
            playback_status: "playing".into(),
            playing: true,
            track_key: "soda | 周杰伦 | 晴天".into(),
            captured_at: 0,
        };
        assert_eq!(format_track_display(Some(&full)), "晴天 - 周杰伦");
        assert_eq!(format_track_display(None), "");
    }
}
