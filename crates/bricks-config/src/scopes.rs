//! The desktop's memory scopes: a global `MEMORY.md` store shared by every
//! project, and per-project `MEMORY.md` stores under `<bricks_home>/memory`.

use crate::MemoryConfig;
use bricks_agent::control::RunMemory;
use bricks_memory::{
    MarkdownMemoryStore, MemoryDocument, MemoryScope, MemoryStats, ScopedMarkdownMemory,
};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

type Result<T> = std::result::Result<T, String>;

/// A store of a project no longer in the list.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct RetiredStore {
    pub project_id: String,
    /// The last name known for it, when recorded.
    pub name: Option<String>,
}

/// File-backed memory service managing `global/` and `projects/<project_id>/`.
pub struct MemoryService {
    dir: PathBuf,
    stores: Mutex<HashMap<PathBuf, Arc<MarkdownMemoryStore>>>,
}

impl MemoryService {
    /// The memory directory under `<home>/memory`.
    pub fn in_home(home: &Path) -> Self {
        Self {
            dir: home.join("memory"),
            stores: Mutex::new(HashMap::new()),
        }
    }

    /// Return the shared [`MarkdownMemoryStore`] for `dir`, ensuring all
    /// concurrent callers serialize writes to `MEMORY.md`.
    fn shared_store(&self, dir: PathBuf) -> Arc<MarkdownMemoryStore> {
        let mut map = self.stores.lock().unwrap_or_else(|e| e.into_inner());
        Arc::clone(
            map.entry(dir.clone())
                .or_insert_with(|| Arc::new(MarkdownMemoryStore::new(dir))),
        )
    }

    /// Root memory directory (`<home>/memory`).
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn global_dir(&self) -> PathBuf {
        self.dir.join("global")
    }

    fn project_dir(&self, project_id: &str) -> Result<PathBuf> {
        check_project_id(project_id)?;
        Ok(self.dir.join("projects").join(project_id))
    }

    fn project_meta_path(&self, project_id: &str) -> PathBuf {
        self.dir.join("projects").join(format!("{project_id}.json"))
    }

    fn record_project_name(&self, project_id: &str, name: &str) {
        if check_project_id(project_id).is_err() || name.trim().is_empty() {
            return;
        }
        let path = self.project_meta_path(project_id);
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let body = serde_json::json!({ "name": name }).to_string();
        let _ = std::fs::write(path, body);
    }

    fn scope_dir(&self, scope: MemoryScope, project_id: Option<&str>) -> Result<PathBuf> {
        match (scope, project_id) {
            (MemoryScope::Global, _) => Ok(self.global_dir()),
            (MemoryScope::Project, Some(id)) => self.project_dir(id),
            (MemoryScope::Project, None) => Err("the project memory needs a project".into()),
        }
    }

    fn store_for(
        &self,
        scope: MemoryScope,
        project_id: Option<&str>,
    ) -> Result<Arc<MarkdownMemoryStore>> {
        let dir = self.scope_dir(scope, project_id)?;
        Ok(self.shared_store(dir))
    }

    /// The memory of a run starting now.
    pub fn for_run(&self, project: Option<(&str, &str)>) -> RunMemory {
        self.for_run_in_project(project.map(|(id, name)| (id, name, None)))
    }

    /// Like [`Self::for_run`], optionally receiving the project's directory to
    /// read optional `memory` index limits from `.bricks/config.json`.
    pub fn for_run_in_project(&self, project: Option<(&str, &str, Option<&Path>)>) -> RunMemory {
        let global = self.shared_store(self.global_dir());
        let mut warnings = Vec::new();
        let mut cfg = MemoryConfig::default();

        let project_store = match project {
            Some((id, name, dir)) => {
                if let Some(d) = dir
                    && let Ok(text) = std::fs::read_to_string(crate::project_config_file(d))
                {
                    match MemoryConfig::from_config_json(&text) {
                        Ok(parsed) => cfg = parsed,
                        Err(e) => warnings.push(format!(".bricks/config.json: {e}")),
                    }
                }
                match self.project_dir(id) {
                    Ok(pdir) => {
                        self.record_project_name(id, name);
                        Some(self.shared_store(pdir))
                    }
                    Err(e) => {
                        warnings.push(e);
                        None
                    }
                }
            }
            None => None,
        };

        let mem = ScopedMarkdownMemory::new(project_store, Some(global))
            .with_limits(cfg.max_index_lines, cfg.max_index_tokens);
        RunMemory {
            memory: Some(Arc::new(mem)),
            warnings,
            guard: None,
        }
    }

    /// Read `MEMORY.md` in `scope`.
    pub fn read(&self, scope: MemoryScope, project_id: Option<&str>) -> Result<MemoryDocument> {
        self.store_for(scope, project_id)?
            .read()
            .map_err(|e| e.to_string())
    }

    /// Write `MEMORY.md` in `scope` (trims trailing whitespace; empty clears).
    pub fn write(
        &self,
        scope: MemoryScope,
        project_id: Option<&str>,
        content: &str,
    ) -> Result<MemoryDocument> {
        self.store_for(scope, project_id)?
            .write(content)
            .map_err(|e| e.to_string())
    }

    /// Clear `MEMORY.md` (and any legacy `note_*.md` files) in `scope`.
    /// Returns `true` if any file was removed.
    pub fn clear(&self, scope: MemoryScope, project_id: Option<&str>) -> Result<bool> {
        self.store_for(scope, project_id)?
            .clear()
            .map_err(|e| e.to_string())
    }

    /// Stats for `MEMORY.md` in `scope`.
    pub fn stats(&self, scope: MemoryScope, project_id: Option<&str>) -> Result<MemoryStats> {
        self.store_for(scope, project_id)?
            .stats()
            .map_err(|e| e.to_string())
    }

    /// Path to `MEMORY.md` in `scope`.
    pub fn path(&self, scope: MemoryScope, project_id: Option<&str>) -> Result<PathBuf> {
        let dir = self.scope_dir(scope, project_id)?;
        Ok(MarkdownMemoryStore::new(dir).path())
    }

    /// The last name recorded for a project's store.
    pub fn known_name(&self, project_id: &str) -> Option<String> {
        check_project_id(project_id).ok()?;
        std::fs::read_to_string(self.project_meta_path(project_id))
            .ok()
            .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
            .and_then(|v| v.get("name").and_then(|n| n.as_str()).map(str::to_string))
    }

    /// Stores of projects not in `known` (ids), with their last names.
    pub fn retired(&self, known: &[String]) -> Vec<RetiredStore> {
        let Ok(dir) = std::fs::read_dir(self.dir.join("projects")) else {
            return Vec::new();
        };
        let mut out: Vec<RetiredStore> = dir
            .flatten()
            .filter_map(|e| {
                let path = e.path();
                if !path.is_dir() {
                    return None;
                }
                let id = e.file_name().to_string_lossy().to_string();
                if check_project_id(&id).is_err() || known.contains(&id) {
                    return None;
                }
                let exists = MarkdownMemoryStore::new(&path)
                    .stats()
                    .is_ok_and(|s| s.exists);
                exists.then_some(id)
            })
            .map(|project_id| RetiredStore {
                name: self.known_name(&project_id),
                project_id,
            })
            .collect();
        out.sort_by(|a, b| a.project_id.cmp(&b.project_id));
        out
    }

    /// Delete the store of a project no longer in the list.
    pub fn delete_retired(&self, project_id: &str) -> Result<bool> {
        let path = self.project_dir(project_id)?;
        let store = self.shared_store(path.clone());
        let mut removed = store.clear().map_err(|e| e.to_string())?;
        if path.is_dir() {
            std::fs::remove_dir_all(&path).map_err(|e| e.to_string())?;
            removed = true;
        }
        let meta = self.project_meta_path(project_id);
        if meta.is_file() {
            let _ = std::fs::remove_file(&meta);
            removed = true;
        }
        self.stores
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&path);
        Ok(removed)
    }
}

fn check_project_id(id: &str) -> Result<()> {
    if id.is_empty()
        || id.len() > 128
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return Err(format!("invalid project id `{id}`"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn projects_are_isolated_and_global_is_shared() {
        let home = tempfile::tempdir().unwrap();
        let svc = MemoryService::in_home(home.path());

        let a = svc.for_run(Some(("pa", "Alpha"))).memory.unwrap();
        let b = svc.for_run(Some(("pb", "Beta"))).memory.unwrap();

        assert_eq!(
            svc.path(MemoryScope::Project, Some("pa")).unwrap(),
            home.path().join("memory/projects/pa/MEMORY.md")
        );
        assert_eq!(
            svc.path(MemoryScope::Global, None).unwrap(),
            home.path().join("memory/global/MEMORY.md")
        );

        let written = svc
            .write(MemoryScope::Project, Some("pa"), "- Alpha uses Postgres.  ")
            .unwrap();
        assert_eq!(written.content, "- Alpha uses Postgres.");
        assert_eq!(
            svc.read(MemoryScope::Project, Some("pa")).unwrap().content,
            "- Alpha uses Postgres."
        );
        svc.write(MemoryScope::Global, None, "- Prefers concise replies.")
            .unwrap();

        let snap_a = a.snapshot(1000).await.unwrap();
        let snap_b = b.snapshot(1000).await.unwrap();
        assert!(snap_a.project_hash.is_some());
        assert!(snap_b.project_hash.is_none());
        assert_eq!(snap_a.global_hash, snap_b.global_hash);

        let rec_b = snap_b.recalled.unwrap();
        assert!(!rec_b.text.contains("Postgres"));
        assert!(rec_b.text.contains("Prefers concise replies."));

        let stats_a = svc.stats(MemoryScope::Project, Some("pa")).unwrap();
        assert!(stats_a.exists);
        assert_eq!(stats_a.lines, 1);

        assert_eq!(svc.known_name("pa").as_deref(), Some("Alpha"));
        assert_eq!(svc.retired(&["pb".into()]).len(), 1);
        assert!(svc.delete_retired("pa").unwrap());
        assert!(svc.retired(&["pb".into()]).is_empty());
        assert!(!svc.clear(MemoryScope::Project, Some("pa")).unwrap());

        // Project config limits are respected by for_run_in_project.
        let proj_dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(proj_dir.path().join(".bricks")).unwrap();
        std::fs::write(
            proj_dir.path().join(".bricks/config.json"),
            r#"{"memory":{"enabled":true,"max_index_lines":2,"max_index_tokens":500}}"#,
        )
        .unwrap();
        svc.write(MemoryScope::Project, Some("pc"), "- L1\n- L2\n- L3")
            .unwrap();
        let run_c = svc.for_run_in_project(Some(("pc", "Gamma", Some(proj_dir.path()))));
        let rec_c = run_c
            .memory
            .unwrap()
            .recall_context("", 1000)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(rec_c.items, 2);
        assert!(rec_c.omitted >= 1);
    }
}
