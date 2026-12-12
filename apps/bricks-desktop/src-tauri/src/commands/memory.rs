//! The Mémoire section of the settings and memory editor: overview, reading, saving, clearing.

use crate::contract::*;
use crate::engine::AppState;
use tauri::State;

#[tauri::command]
pub async fn memory_overview(
    state: State<'_, AppState>,
    project_id: Option<String>,
) -> IpcResult<MemoryOverview> {
    state.memory_overview(project_id).await
}

#[tauri::command]
pub async fn memory_read(
    state: State<'_, AppState>,
    scope: MemoryScope,
    project_id: Option<String>,
) -> IpcResult<MemoryDocument> {
    state.memory_read(scope, project_id).await
}

#[tauri::command]
pub async fn memory_save(
    state: State<'_, AppState>,
    scope: MemoryScope,
    project_id: Option<String>,
    content: String,
) -> IpcResult<MemoryDocument> {
    state.memory_save(scope, project_id, content).await
}

#[tauri::command]
pub async fn memory_delete(
    state: State<'_, AppState>,
    scope: MemoryScope,
    project_id: Option<String>,
) -> IpcResult<()> {
    state.memory_delete(scope, project_id).await
}

#[tauri::command]
pub async fn memory_delete_retired(
    state: State<'_, AppState>,
    project_id: String,
) -> IpcResult<()> {
    state.memory_delete_retired(project_id).await
}
