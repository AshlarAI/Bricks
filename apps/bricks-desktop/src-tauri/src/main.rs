// Prevents an additional console window on Windows, debug builds included
// (ignored on other platforms).
#![windows_subsystem = "windows"]

#[tauri_runtime_cef::cef_entry_point]
fn main() {
    bricks_desktop_lib::run()
}
