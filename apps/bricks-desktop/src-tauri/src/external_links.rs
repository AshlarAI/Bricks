//! A link followed inside the app (a diagram's link, in its sandboxed frame)
//! opens in the person's browser or mail client, never in the app. The app's
//! own pages (tauri://, the dev server on localhost) load as usual.

use crate::contract::BrowserLinkTarget;
use crate::engine::AppState;
use std::sync::Arc;
use tauri::opener::OpenerExt;
use tauri::plugin::{Builder, TauriPlugin};
use tauri::{Manager, Url};

pub fn init<R: tauri::Runtime>() -> TauriPlugin<R> {
    Builder::new("external-links")
        .on_navigation(|webview, url| {
            if blocks_navigation(webview.label(), url) {
                return false;
            }
            if !should_intercept_navigation(webview.label(), url) {
                return true;
            }
            if matches!(url.scheme(), "http" | "https")
                && let Some(state) = webview.app_handle().try_state::<AppState>()
                && state.prefs.get().browser.open_links_in == BrowserLinkTarget::BricksBrowser
            {
                let browser = Arc::clone(&state.browser);
                let target = url.as_str().to_string();
                let fallback = target.clone();
                let app_handle = webview.app_handle().clone();
                tauri::async_runtime::spawn(async move {
                    let res = tauri::async_runtime::spawn_blocking(move || {
                        browser.open_url_in_new_tab(&target)
                    })
                    .await;
                    if !matches!(res, Ok(Ok(_)))
                        && let Err(e) = app_handle.opener().open_url(&fallback, None::<&str>)
                    {
                        eprintln!("bricks-desktop: {fallback} could not be opened: {e}");
                    }
                });
                return false;
            }
            if let Err(e) = webview.opener().open_url(url.as_str(), None::<&str>) {
                eprintln!("bricks-desktop: {url} could not be opened: {e}");
            }
            false
        })
        .build()
}

/// Local files (for example from an OS file drop) must never navigate the
/// main app webview away from the React UI.
fn blocks_navigation(label: &str, url: &Url) -> bool {
    label == "main" && url.scheme() == "file"
}

/// Only the main app webview intercepts external links to hand them off to the
/// OS browser. Embedded browser tabs (`browser-*`) navigate inside Bricks.
fn should_intercept_navigation(label: &str, url: &Url) -> bool {
    label == "main" && leaves_app(url)
}

/// A web page off this machine, or a mail address.
fn leaves_app(url: &Url) -> bool {
    match url.scheme() {
        "mailto" => true,
        "http" | "https" => !matches!(
            url.host_str(),
            Some("localhost" | "127.0.0.1" | "[::1]" | "tauri.localhost")
        ),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn leaves(url: &str) -> bool {
        leaves_app(&Url::parse(url).unwrap())
    }

    #[test]
    fn web_pages_and_mail_leave_the_app() {
        assert!(leaves("https://example.com/docs"));
        assert!(leaves("http://example.com"));
        assert!(leaves("mailto:someone@example.com"));
    }

    #[test]
    fn the_app_s_own_pages_stay() {
        assert!(!leaves("tauri://localhost/index.html"));
        assert!(!leaves("http://localhost:1420/"));
        assert!(!leaves("http://tauri.localhost/"));
        assert!(!leaves("about:srcdoc"));
        assert!(!leaves("about:blank"));
        assert!(!leaves("data:text/html,x"));
    }

    #[test]
    fn only_main_webview_intercepts_external_navigation() {
        let external = Url::parse("https://example.com/docs").unwrap();
        let mail = Url::parse("mailto:someone@example.com").unwrap();
        let internal = Url::parse("tauri://localhost/index.html").unwrap();

        assert!(should_intercept_navigation("main", &external));
        assert!(should_intercept_navigation("main", &mail));
        assert!(!should_intercept_navigation("main", &internal));

        assert!(!should_intercept_navigation("browser-1", &external));
        assert!(!should_intercept_navigation("browser-1", &mail));
        assert!(!should_intercept_navigation("browser-42", &external));
    }

    #[test]
    fn main_webview_blocks_local_file_navigation() {
        let local_image = Url::parse("file:///Users/test/Desktop/screenshot.png").unwrap();

        assert!(blocks_navigation("main", &local_image));
        assert!(!blocks_navigation("browser-1", &local_image));
    }
}
