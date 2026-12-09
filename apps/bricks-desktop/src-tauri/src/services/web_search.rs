//! Reads and updates the `web.search` section of `~/.bricks/config.json`
//! while preserving sibling sections (`providers`, `preferences`, `mcp`, …).

use super::providers::write_replacing;
use super::{error, io_error};
use crate::contract::{
    IpcErrorCode, IpcResult, WebSearchProviderPatch, WebSearchProviderView, WebSearchSettingsPatch,
    WebSearchSettingsView,
};
use crate::i18n::{msg, tr};
use bricks_provider::config::SCHEMA_VERSION;
use bricks_web::WebConfig;
use serde_json::{Map, Value};
use std::path::Path;

const KNOWN_PROVIDERS: &[&str] = &[
    "duckduckgo",
    "ddg_lite",
    "tavily",
    "brave",
    "exa",
    "searxng",
];

pub fn view(path: &Path) -> WebSearchSettingsView {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return view_from_config(&WebConfig::default(), None);
        }
        Err(e) => {
            return view_from_config(&WebConfig::default(), Some(e.to_string()));
        }
    };
    match WebConfig::from_config_json(&text) {
        Ok(loaded) => view_from_config(&loaded.config, None),
        Err(err) => view_from_config(&WebConfig::default(), Some(localize_config_error(err))),
    }
}

fn localize_config_error(err: String) -> String {
    if err.contains("api_key_env is not set") {
        return tr!(msg::NO_API_KEY_SET);
    }
    err
}

fn view_from_config(cfg: &WebConfig, error: Option<String>) -> WebSearchSettingsView {
    let s = &cfg.search;
    let providers = s
        .providers
        .iter()
        .map(|p| WebSearchProviderView {
            id: p.kind.name().to_string(),
            needs_key: p.kind.needs_key(),
            has_api_key: p.api_key.is_some(),
            api_key: p.api_key.as_ref().map(|k| k.expose().to_string()),
            api_key_env: p.api_key_env.clone(),
            endpoint: p.endpoint.to_string(),
            mode: p.mode.clone(),
        })
        .collect();
    WebSearchSettingsView {
        native_web_search: s.native_web_search,
        provider: s.provider.name().to_string(),
        fallback: s.fallback.iter().map(|k| k.name().to_string()).collect(),
        providers,
        error,
    }
}

pub fn update(path: &Path, patch: &WebSearchSettingsPatch) -> IpcResult<WebSearchSettingsView> {
    let _guard = bricks_config::user_config_lock().lock();
    let mut root: Map<String, Value> = match std::fs::read(path) {
        Ok(bytes) => match serde_json::from_slice::<Value>(&bytes) {
            Ok(Value::Object(map)) => map,
            Ok(_) => {
                return Err(error(
                    IpcErrorCode::Config,
                    format!("{}: root must be a JSON object", path.display()),
                ));
            }
            Err(e) => {
                return Err(error(
                    IpcErrorCode::Config,
                    format!("{}: invalid JSON: {e}", path.display()),
                ));
            }
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let mut m = Map::new();
            m.insert("schema_version".into(), Value::from(SCHEMA_VERSION));
            m
        }
        Err(e) => {
            return Err(io_error(&format!("web.search ({})", path.display()), e));
        }
    };

    root.entry("schema_version".to_string())
        .or_insert_with(|| Value::from(SCHEMA_VERSION));

    let web_val = root
        .entry("web".to_string())
        .or_insert_with(|| Value::Object(Map::new()));
    let web = web_val.as_object_mut().ok_or_else(|| {
        error(
            IpcErrorCode::Config,
            format!("{}: `web` must be a JSON object", path.display()),
        )
    })?;
    let search_val = web
        .entry("search".to_string())
        .or_insert_with(|| Value::Object(Map::new()));
    let search = search_val.as_object_mut().ok_or_else(|| {
        error(
            IpcErrorCode::Config,
            format!("{}: `web.search` must be a JSON object", path.display()),
        )
    })?;

    if let Some(native) = patch.native_web_search {
        search.insert("native_web_search".into(), Value::Bool(native));
    }
    if let Some(provider) = &patch.provider {
        let trimmed = provider.trim();
        if !KNOWN_PROVIDERS.contains(&trimmed) {
            return Err(error(
                IpcErrorCode::Invalid,
                format!("unknown search provider: {trimmed}"),
            ));
        }
        search.insert("provider".into(), Value::String(trimmed.to_string()));
    }
    if let Some(fallback) = &patch.fallback {
        let list: Vec<Value> = fallback
            .iter()
            .map(|item| Value::String(item.trim().to_string()))
            .collect();
        search.insert("fallback".into(), Value::Array(list));
    }
    for p in &patch.providers {
        apply_provider_patch(search, p)?;
    }

    let candidate_text = serde_json::to_string_pretty(&Value::Object(root.clone()))
        .map_err(|e| error(IpcErrorCode::Internal, e.to_string()))?;
    let loaded = WebConfig::from_config_json(&candidate_text)
        .map_err(|e| error(IpcErrorCode::Config, localize_config_error(e)))?;

    let mut bytes = candidate_text.into_bytes();
    bytes.push(b'\n');
    write_replacing(path, &bytes)
        .map_err(|e| io_error(&format!("web.search ({})", path.display()), e))?;

    Ok(view_from_config(&loaded.config, None))
}

fn apply_provider_patch(
    search: &mut Map<String, Value>,
    patch: &WebSearchProviderPatch,
) -> IpcResult<()> {
    let id = patch.id.trim();
    if !KNOWN_PROVIDERS.contains(&id) {
        return Err(error(
            IpcErrorCode::Invalid,
            format!("unknown search provider: {id}"),
        ));
    }
    let entry = search
        .entry(id.to_string())
        .or_insert_with(|| Value::Object(Map::new()));
    let table = entry.as_object_mut().ok_or_else(|| {
        error(
            IpcErrorCode::Config,
            format!("web.search.{id} must be a JSON object"),
        )
    })?;

    set_optional_string(table, "api_key", patch.api_key.as_deref());
    set_optional_string(table, "api_key_env", patch.api_key_env.as_deref());
    set_optional_string(table, "endpoint", patch.endpoint.as_deref());
    set_optional_string(table, "mode", patch.mode.as_deref());

    if table.is_empty() {
        search.remove(id);
    }
    Ok(())
}

fn set_optional_string(table: &mut Map<String, Value>, key: &str, value: Option<&str>) {
    let Some(raw) = value else { return };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        table.remove(key);
    } else {
        table.insert(key.to_string(), Value::String(trimmed.to_string()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_defaults_updates_tavily_key_and_preserves_siblings() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("config.json");
        std::fs::write(
            &file,
            r#"{"schema_version":1,"preferences":{"theme":"dark"},"providers":[]}"#,
        )
        .unwrap();

        let initial = view(&file);
        assert!(initial.native_web_search);
        assert_eq!(initial.provider, "duckduckgo");
        assert_eq!(initial.fallback, vec!["ddg_lite".to_string()]);
        assert!(initial.error.is_none());

        let updated = update(
            &file,
            &WebSearchSettingsPatch {
                native_web_search: Some(false),
                provider: Some("tavily".into()),
                fallback: Some(vec!["duckduckgo".into(), "ddg_lite".into()]),
                providers: vec![WebSearchProviderPatch {
                    id: "tavily".into(),
                    api_key: Some("tvly-test-secret".into()),
                    api_key_env: None,
                    endpoint: None,
                    mode: Some("advanced".into()),
                }],
            },
        )
        .unwrap();
        assert!(!updated.native_web_search);
        assert_eq!(updated.provider, "tavily");
        assert_eq!(updated.fallback, vec!["duckduckgo", "ddg_lite"]);
        let tavily = updated
            .providers
            .iter()
            .find(|p| p.id == "tavily")
            .unwrap();
        assert!(tavily.has_api_key);
        assert_eq!(tavily.api_key.as_deref(), Some("tvly-test-secret"));
        assert_eq!(tavily.mode.as_deref(), Some("advanced"));

        let saved: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(saved["preferences"]["theme"], "dark");
        assert_eq!(saved["web"]["search"]["provider"], "tavily");
        assert_eq!(
            saved["web"]["search"]["tavily"]["api_key"],
            "tvly-test-secret"
        );
    }

    #[test]
    fn invalid_update_does_not_overwrite_existing_file() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("config.json");
        let original = r#"{"schema_version":1}"#;
        std::fs::write(&file, original).unwrap();

        let err = update(
            &file,
            &WebSearchSettingsPatch {
                provider: Some("brave".into()),
                ..Default::default()
            },
        )
        .unwrap_err();
        assert_eq!(err.code, IpcErrorCode::Config);
        assert!(
            err.message == msg::NO_API_KEY_SET.en || err.message == msg::NO_API_KEY_SET.fr,
            "{}",
            err.message
        );
        assert_eq!(std::fs::read_to_string(&file).unwrap(), original);
    }
}
