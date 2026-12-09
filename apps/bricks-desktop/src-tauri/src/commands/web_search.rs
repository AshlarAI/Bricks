//! Tauri commands for reading and updating `web.search` settings in
//! `~/.bricks/config.json`.

use crate::contract::{IpcResult, WebSearchSettingsPatch, WebSearchSettingsView};
use crate::engine::AppState;
use crate::services::{join_error, web_search};
use std::sync::Arc;
use tauri::State;

#[tauri::command]
pub async fn web_search_settings_get(
    state: State<'_, AppState>,
) -> IpcResult<WebSearchSettingsView> {
    let path = state.providers_path.clone();
    let lock = Arc::clone(&state.providers_lock);
    tokio::task::spawn_blocking(move || {
        let _guard = lock.lock();
        web_search::view(&path)
    })
    .await
    .map_err(join_error)
}

#[tauri::command]
pub async fn web_search_settings_set(
    state: State<'_, AppState>,
    patch: WebSearchSettingsPatch,
) -> IpcResult<WebSearchSettingsView> {
    let path = state.providers_path.clone();
    let lock = Arc::clone(&state.providers_lock);
    tokio::task::spawn_blocking(move || {
        let _guard = lock.lock();
        web_search::update(&path, &patch)
    })
    .await
    .map_err(join_error)?
}
