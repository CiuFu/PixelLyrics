#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppState {
    Running,
    Hidden,
    Releasing,
    Exited,
}

impl AppState {
    pub fn as_str(&self) -> &'static str {
        match self {
            AppState::Running => "running",
            AppState::Hidden => "hidden",
            AppState::Releasing => "releasing",
            AppState::Exited => "exited",
        }
    }
}

#[derive(Debug)]
pub struct AppLifecycle {
    state: AppState,
    lyrics_paused: bool,
}

impl Default for AppLifecycle {
    fn default() -> Self {
        Self::new()
    }
}

impl AppLifecycle {
    pub fn new() -> Self {
        Self {
            state: AppState::Running,
            lyrics_paused: false,
        }
    }

    pub fn state(&self) -> AppState {
        self.state
    }

    pub fn is_lyrics_paused(&self) -> bool {
        self.lyrics_paused
    }

    pub fn hide_window(&mut self) -> AppState {
        if !matches!(self.state, AppState::Releasing | AppState::Exited) {
            self.state = AppState::Hidden;
        }
        self.state
    }

    pub fn show_window(&mut self) -> AppState {
        if !matches!(self.state, AppState::Releasing | AppState::Exited) {
            self.state = AppState::Running;
        }
        self.state
    }

    pub fn set_lyrics_paused(&mut self, paused: bool) -> bool {
        self.lyrics_paused = paused;
        self.lyrics_paused
    }

    pub fn begin_release(&mut self) -> AppState {
        self.state = AppState::Releasing;
        self.state
    }

    pub fn mark_exited(&mut self) -> AppState {
        self.state = AppState::Exited;
        self.state
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lifecycle_transitions() {
        let mut lc = AppLifecycle::new();
        assert_eq!(lc.state(), AppState::Running);
        assert_eq!(lc.hide_window(), AppState::Hidden);
        assert_eq!(lc.show_window(), AppState::Running);
        assert!(lc.set_lyrics_paused(true));
        assert!(lc.is_lyrics_paused());
        assert_eq!(lc.begin_release(), AppState::Releasing);
        // Once releasing, hide/show must not revert state.
        assert_eq!(lc.show_window(), AppState::Releasing);
        assert_eq!(lc.hide_window(), AppState::Releasing);
        assert_eq!(lc.mark_exited(), AppState::Exited);
    }
}
