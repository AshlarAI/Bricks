//! Shared workspace admission.
//!
//! Sticky shared-workspace writer leases (`WorkspaceWriters` / `WriterGuard`)
//! were removed so multiple agents in the same checkout can work concurrently
//! without serializing on a workspace-wide lock. Per-file locking in
//! `bricks-tools` and isolated git worktree boundaries in `runner/dispatch.rs`
//! protect concurrent edits.
