//! Native quit & OS shutdown/restart protection over CTauri's [`AppCefExt`].
//!
//! Keeps the OS block reason synchronized with active work (running sessions,
//! open terminals, or an in-progress update installation), deduplicating
//! updates so macOS sudden-termination refcounting stays strictly balanced.

use crate::contract::DesktopEvent;
use crate::engine::{self, AppState};
use crate::i18n::{msg, tr};
use crate::pty::{self, PtyManager};
use crate::services::updater::UpdaterService;
use parking_lot::Mutex;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::Manager;
use tauri_runtime_cef::AppCefExt;

static APP: OnceLock<tauri::AppHandle> = OnceLock::new();
static STATE: GuardState = GuardState::new();

struct GuardState {
    exit_approved: AtomicBool,
    shutdown_started: AtomicBool,
    last_reason: Mutex<Option<String>>,
}

impl GuardState {
    const fn new() -> Self {
        Self {
            exit_approved: AtomicBool::new(false),
            shutdown_started: AtomicBool::new(false),
            last_reason: Mutex::new(None),
        }
    }

    fn is_exit_approved(&self) -> bool {
        self.exit_approved.load(Ordering::SeqCst)
    }

    fn sync_with<F>(&self, compute_reason: impl FnOnce() -> Option<String>, mut apply: F)
    where
        F: FnMut(Option<&str>),
    {
        let mut last = self.last_reason.lock();
        let next = if self.exit_approved.load(Ordering::SeqCst) {
            None
        } else {
            compute_reason()
        };
        if *last != next {
            apply(next.as_deref());
            *last = next;
        }
    }

    fn approve_exit<F>(&self, mut apply: F)
    where
        F: FnMut(Option<&str>),
    {
        self.exit_approved.store(true, Ordering::SeqCst);
        let mut last = self.last_reason.lock();
        if last.take().is_some() {
            apply(None);
        }
    }

    fn run_shutdown_once(&self, shutdown: impl FnOnce()) {
        if self.shutdown_started.swap(true, Ordering::SeqCst) {
            return;
        }
        shutdown();
    }
}

/// Snapshot of active work that blocks native quit and OS shutdown/restart.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ActiveWork {
    pub runs: Vec<String>,
    pub active_terminals: u32,
    pub updating: bool,
}

impl ActiveWork {
    pub fn is_empty(&self) -> bool {
        self.runs.is_empty() && self.active_terminals == 0 && !self.updating
    }

    pub fn block_reason(&self) -> Option<String> {
        if self.is_empty() {
            return None;
        }
        let mut parts = Vec::new();
        if self.updating {
            parts.push(tr!(msg::SHUTDOWN_BLOCK_UPDATE));
        }
        match self.runs.len() {
            0 => {}
            1 => parts.push(tr!(msg::SHUTDOWN_BLOCK_RUN_ONE)),
            count => parts.push(tr!(msg::SHUTDOWN_BLOCK_RUNS_MANY, count = count)),
        }
        match self.active_terminals {
            0 => {}
            1 => parts.push(tr!(msg::SHUTDOWN_BLOCK_TERM_ONE)),
            count => parts.push(tr!(msg::SHUTDOWN_BLOCK_TERMS_MANY, count = count)),
        }
        Some(parts.join(", "))
    }
}

/// Registers the application handle used by [`sync`].
pub fn init(app: tauri::AppHandle) {
    let _ = APP.set(app);
}

/// Returns `true` once an exit or updater restart has been approved.
pub fn is_exit_approved() -> bool {
    STATE.is_exit_approved()
}

/// Inspects current busy sessions, active terminals, and updater installation.
pub fn active_work(app: &tauri::AppHandle) -> ActiveWork {
    let runs = app
        .try_state::<AppState>()
        .map(|state| state.busy_session_titles())
        .unwrap_or_default();
    let active_terminals = app
        .try_state::<PtyManager>()
        .map(|manager| manager.count())
        .unwrap_or(0);
    let updating = app
        .try_state::<UpdaterService>()
        .map(|updater| updater.is_installing())
        .unwrap_or(false);
    ActiveWork {
        runs,
        active_terminals,
        updating,
    }
}

/// Recomputes the OS shutdown block reason using the registered [`AppHandle`].
/// Safe no-op in unit tests where [`init`] has not been called.
pub fn sync() {
    if let Some(app) = APP.get() {
        sync_with(app);
    }
}

/// Recomputes the OS shutdown block reason and updates CTauri only on changes.
pub fn sync_with(app: &tauri::AppHandle) {
    STATE.sync_with(
        || active_work(app).block_reason(),
        |reason| app.set_shutdown_block_reason(reason),
    );
}

/// Marks exit as approved and clears any active OS shutdown block reason.
pub fn approve_exit(app: &tauri::AppHandle) {
    STATE.approve_exit(|reason| app.set_shutdown_block_reason(reason));
}

/// Closes embedded browsers, shuts down the engine, and kills PTYs at most once.
pub fn run_shutdown_once(app: &tauri::AppHandle) {
    STATE.run_shutdown_once(|| {
        if let Some(state) = app.try_state::<AppState>() {
            state.browser.close_all();
        }
        engine::shutdown(app);
        pty::shutdown(app);
    });
}

/// Fast synchronous hook for OS-forced shutdown (`WM_ENDSESSION` on Windows):
/// cancels open session controllers without blocking and kills all PTYs.
pub fn handle_forced_shutdown(app: &tauri::AppHandle) {
    if let Some(state) = app.try_state::<AppState>() {
        state.cancel_all_runs();
    }
    pty::shutdown(app);
}

/// Unminimizes, shows, and focuses the `"main"` window if present.
pub fn focus_main_window(app: &tauri::AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

/// Emits [`DesktopEvent::QuitRequested`] whenever active work is blocking quit.
pub fn publish_quit_requested(app: &tauri::AppHandle, active: &ActiveWork) {
    if active.is_empty() {
        return;
    }
    if let Some(state) = app.try_state::<AppState>() {
        state.hub.publish(DesktopEvent::QuitRequested {
            runs: active.runs.clone(),
            active_terminals: active.active_terminals,
            updating: active.updating,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    #[test]
    fn active_work_emptiness_and_block_reason() {
        let idle = ActiveWork::default();
        assert!(idle.is_empty());
        assert_eq!(idle.block_reason(), None);

        let one_run = ActiveWork {
            runs: vec!["Fix auth".into()],
            active_terminals: 0,
            updating: false,
        };
        assert!(!one_run.is_empty());
        assert_eq!(
            one_run.block_reason(),
            Some(tr!(msg::SHUTDOWN_BLOCK_RUN_ONE))
        );

        let multi = ActiveWork {
            runs: vec!["A".into(), "B".into()],
            active_terminals: 1,
            updating: true,
        };
        assert!(!multi.is_empty());
        assert_eq!(
            multi.block_reason(),
            Some(format!(
                "{}, {}, {}",
                tr!(msg::SHUTDOWN_BLOCK_UPDATE),
                tr!(msg::SHUTDOWN_BLOCK_RUNS_MANY, count = 2),
                tr!(msg::SHUTDOWN_BLOCK_TERM_ONE)
            ))
        );

        let terms_only = ActiveWork {
            runs: Vec::new(),
            active_terminals: 3,
            updating: false,
        };
        assert_eq!(
            terms_only.block_reason(),
            Some(tr!(msg::SHUTDOWN_BLOCK_TERMS_MANY, count = 3))
        );
    }

    #[test]
    fn sync_only_applies_on_reason_changes_for_balanced_refcounting() {
        let guard = GuardState::new();
        let mut applied: Vec<Option<String>> = Vec::new();
        let mut record = |reason: Option<&str>| applied.push(reason.map(str::to_string));

        guard.sync_with(|| None, &mut record);
        guard.sync_with(|| Some("1 conversation running".into()), &mut record);
        guard.sync_with(|| Some("1 conversation running".into()), &mut record);
        guard.sync_with(|| Some("2 conversations running".into()), &mut record);
        guard.sync_with(|| None, &mut record);
        guard.sync_with(|| None, &mut record);

        assert_eq!(
            applied,
            vec![
                Some("1 conversation running".into()),
                Some("2 conversations running".into()),
                None,
            ]
        );
    }

    #[test]
    fn approve_exit_clears_active_reason_and_prevents_rearming() {
        let guard = GuardState::new();
        let mut applied: Vec<Option<String>> = Vec::new();
        let mut record = |reason: Option<&str>| applied.push(reason.map(str::to_string));

        guard.sync_with(|| Some("1 active terminal".into()), &mut record);
        assert!(!guard.is_exit_approved());

        guard.approve_exit(&mut record);
        assert!(guard.is_exit_approved());

        // Subsequent syncs after exit approval must not re-arm the OS block.
        guard.sync_with(|| Some("1 active terminal".into()), &mut record);
        // Second approve_exit is a no-op since last_reason is already None.
        guard.approve_exit(&mut record);

        assert_eq!(applied, vec![Some("1 active terminal".into()), None]);
    }

    #[test]
    fn run_shutdown_once_executes_at_most_once() {
        let guard = GuardState::new();
        let count = AtomicUsize::new(0);

        guard.run_shutdown_once(|| {
            count.fetch_add(1, Ordering::SeqCst);
        });
        guard.run_shutdown_once(|| {
            count.fetch_add(1, Ordering::SeqCst);
        });

        assert_eq!(count.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn sync_without_init_is_safe_noop() {
        // Pure unit test without Tauri runtime: must not panic.
        sync();
    }
}
