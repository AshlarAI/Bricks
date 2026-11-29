//! Keeps the computer from sleeping while Bricks asks for it, delegating to
//! CTauri's native `tauri::keep_awake` module (macOS `caffeinate -i -w <pid>`,
//! Windows dedicated-thread `SetThreadExecutionState`).

#[derive(Default)]
pub struct KeepAwake {
    inner: tauri::keep_awake::KeepAwake,
}

impl KeepAwake {
    /// Holds (`true`) or releases (`false`) the assertion; repeating a state
    /// changes nothing.
    pub fn set(&self, active: bool) -> std::io::Result<()> {
        self.inner
            .set(active)
            .map_err(|e| std::io::Error::other(e.to_string()))
    }

    pub fn active(&self) -> bool {
        self.inner.active()
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    #[test]
    fn holds_once_and_releases() {
        let keep = KeepAwake::default();
        keep.set(true).unwrap();
        assert!(keep.active());
        keep.set(true).unwrap();
        assert!(keep.active());
        keep.set(false).unwrap();
        assert!(!keep.active());
        keep.set(false).unwrap();
        assert!(!keep.active());
    }
}
