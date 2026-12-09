//! The [`bricks_web::WebContext`] the web tools use.
//!
//! The agent installs one per session in `ToolContext::extensions`
//! ([`WebRuntime`]): configuration from `bricks.toml` `[web]`, documents
//! stored with the session. Without it, the tools use defaults (DuckDuckGo,
//! default limits) and a store under the system temporary directory, one per
//! session id.

use crate::ToolContext;
use bricks_web::store::WebStore;
use bricks_web::{WebConfig, WebContext};
use std::sync::Arc;

/// Installed in `ToolContext::extensions` by the agent.
#[derive(Clone)]
pub struct WebRuntime(pub Arc<WebContext>);

/// Result of a provider-native web search call (`web_search_20260209`).
#[derive(Debug, Clone)]
pub struct NativeSearchHit {
    pub title: String,
    pub url: String,
    pub page_age: Option<String>,
}

/// Outcome returned by [`NativeWebSearchBackend::search`].
#[derive(Debug, Clone)]
pub struct NativeSearchOutcome {
    pub hits: Vec<NativeSearchHit>,
    pub summary: Option<String>,
    pub elapsed_ms: u64,
}

/// Provider-native search bridge injected by `bricks-agent`.
#[async_trait::async_trait]
pub trait NativeWebSearchBackend: Send + Sync {
    fn supports_native_web_search(&self) -> bool;
    async fn search(
        &self,
        query: &str,
        max_uses: usize,
        include_domains: &[String],
        exclude_domains: &[String],
    ) -> Result<NativeSearchOutcome, String>;
}

/// Installed in `ToolContext::extensions` by `bricks-agent`.
#[derive(Clone)]
pub struct NativeWebSearchHandle(pub Arc<dyn NativeWebSearchBackend>);

static DEFAULTS: once_cell::sync::Lazy<dashmap::DashMap<String, Arc<WebContext>>> =
    once_cell::sync::Lazy::new(dashmap::DashMap::new);

const MAX_DEFAULT_SESSIONS: usize = 32;

/// The session's web context.
pub fn context(ctx: &ToolContext) -> Result<Arc<WebContext>, String> {
    if let Some(rt) = ctx.extensions.get::<WebRuntime>() {
        return Ok(rt.0.clone());
    }
    if let Some(c) = DEFAULTS.get(&ctx.session_id) {
        return Ok(c.clone());
    }
    let config = WebConfig::default();
    let dir = std::env::temp_dir()
        .join("bricks")
        .join("web")
        .join(sanitize(&ctx.session_id));
    let store = Arc::new(WebStore::open(dir, config.store.max_session_bytes));
    let c = Arc::new(WebContext::new(config, Some(store))?);
    if DEFAULTS.len() >= MAX_DEFAULT_SESSIONS
        && let Some(evict_key) = DEFAULTS.iter().next().map(|e| e.key().clone())
    {
        DEFAULTS.remove(&evict_key);
    }
    DEFAULTS.insert(ctx.session_id.clone(), c.clone());
    Ok(c)
}

fn sanitize(s: &str) -> String {
    let out: String = s
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .take(80)
        .collect();
    if out.is_empty() {
        "session".into()
    } else {
        out
    }
}

/// `1234567` → `1 234 567`.
pub(crate) fn thousands(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(' ');
        }
        out.push(c);
    }
    out
}
