//! The `agent` section of `~/.bricks/config.json` and `.bricks/config.json`.
//!
//! ```json
//! {
//!   "agent": {
//!     "model": "my-provider/my-model",
//!     "reasoning": "deep"
//!   }
//! }
//! ```
//!
//! The model is never chosen here when the section is absent: the caller
//! must name one, and an unknown name is an error that lists the
//! configured models. Permissions are not configured in `config.json`
//! (see `crate::permission`): a `permissions` section is reported and
//! not applied.

use serde::{Deserialize, Serialize};

/// Default for [`AgentSettings::retry_after_max_wait_ms`].
pub const RETRY_AFTER_MAX_WAIT_MS: u64 = 60_000;
/// Default for [`AgentSettings::stream_idle_timeout_secs`] (240 seconds).
pub const STREAM_IDLE_TIMEOUT_SECS: u64 = 240;
/// Default for [`AgentSettings::response_timeout_secs`] (90 seconds).
pub const RESPONSE_TIMEOUT_SECS: u64 = 90;
/// Minimum allowed timeout in seconds (1 second).
pub const MIN_AGENT_TIMEOUT_SECS: u64 = 1;
/// Maximum allowed timeout in seconds (1 hour loop-guard).
pub const MAX_AGENT_TIMEOUT_SECS: u64 = 3_600;

/// `[agent]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AgentSettings {
    /// Default model selection (`provider_id/model_id`).
    pub model: Option<String>,
    /// Default reasoning profile of that model.
    pub reasoning: Option<String>,
    pub max_tokens: Option<u32>,
    /// The longest `Retry-After` a provider may ask for before a retry. A
    /// longer one is not waited for: no retry is sent, and the error says
    /// why. `0`: no server-asked wait at all.
    pub retry_after_max_wait_ms: u64,
    /// Maximum time (in seconds) with no stream event before considering a stream stalled.
    pub stream_idle_timeout_secs: u64,
    /// Maximum time (in seconds) waiting for initial response headers from a provider.
    pub response_timeout_secs: u64,
}

impl Default for AgentSettings {
    fn default() -> Self {
        Self {
            model: None,
            reasoning: None,
            max_tokens: None,
            retry_after_max_wait_ms: RETRY_AFTER_MAX_WAIT_MS,
            stream_idle_timeout_secs: STREAM_IDLE_TIMEOUT_SECS,
            response_timeout_secs: RESPONSE_TIMEOUT_SECS,
        }
    }
}

/// The `[agent]` table as read from the file. Its unknown keys are removed
/// by the configuration loader before it is read (see `bricks_config`).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FileAgent {
    model: Option<String>,
    reasoning: Option<String>,
    max_tokens: Option<u32>,
    retry_after_max_wait_ms: Option<u64>,
    stream_idle_timeout_secs: Option<serde_json::Value>,
    response_timeout_secs: Option<serde_json::Value>,
    stream_idle_timeout_ms: Option<serde_json::Value>,
    response_timeout_ms: Option<serde_json::Value>,
}

/// The diagnostic of a config file that still has a `permissions` section:
/// it is reported, never applied (not even its denials).
pub const OBSOLETE_PERMISSIONS: &str = "permissions is no longer read: its rules (denials included) \
     are not applied. Permissions are chosen per session: in the app, Settings › General for new \
     conversations and /config for one conversation; `--permissions` on the command line. \
     Remove this section.";

/// Parse `agent` from a JSON configuration text. An absent section gives the
/// defaults; an invalid one is an error naming it.
pub fn from_config_json(text: &str) -> Result<AgentSettings, String> {
    let value: serde_json::Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    from_json_doc(&value)
}

/// Parse `agent` from an already-parsed JSON document.
pub fn from_json_doc(value: &serde_json::Value) -> Result<AgentSettings, String> {
    from_json_doc_with_diagnostics(value).map(|(agent, _)| agent)
}

/// Parse `agent` from an already-parsed JSON document, validating timeout
/// bounds per field so an out-of-range timeout falls back to its default with
/// a diagnostic without discarding other keys in `[agent]`.
pub(crate) fn from_json_doc_with_diagnostics(
    value: &serde_json::Value,
) -> Result<(AgentSettings, Vec<String>), String> {
    let Some(obj) = value.as_object() else {
        return Err("configuration must be a JSON object".into());
    };
    let mut agent = AgentSettings::default();
    let mut diagnostics = Vec::new();
    if let Some(section) = obj.get("agent")
        && !section.is_null()
    {
        let f: FileAgent = serde_json::from_value(section.clone())
            .map_err(|e| format!("agent: {}", e.to_string().trim()))?;
        if let Some(m) = &f.model
            && !m.contains('/')
        {
            return Err(format!(
                "agent: model `{m}` must be `provider_id/model_id` as in ~/.bricks/config.json"
            ));
        }
        let stream_idle_timeout_secs = parse_timeout_secs(
            "stream_idle_timeout_secs",
            f.stream_idle_timeout_secs,
            "stream_idle_timeout_ms",
            f.stream_idle_timeout_ms,
            STREAM_IDLE_TIMEOUT_SECS,
            &mut diagnostics,
        );
        let response_timeout_secs = parse_timeout_secs(
            "response_timeout_secs",
            f.response_timeout_secs,
            "response_timeout_ms",
            f.response_timeout_ms,
            RESPONSE_TIMEOUT_SECS,
            &mut diagnostics,
        );
        agent = AgentSettings {
            model: f.model,
            reasoning: f.reasoning,
            max_tokens: f.max_tokens,
            retry_after_max_wait_ms: f.retry_after_max_wait_ms.unwrap_or(RETRY_AFTER_MAX_WAIT_MS),
            stream_idle_timeout_secs,
            response_timeout_secs,
        };
    }
    Ok((agent, diagnostics))
}

fn parse_timeout_secs(
    key: &str,
    raw_secs: Option<serde_json::Value>,
    legacy_key: &str,
    raw_ms: Option<serde_json::Value>,
    default_secs: u64,
    diagnostics: &mut Vec<String>,
) -> u64 {
    if let Some(val) = raw_secs.filter(|v| !v.is_null()) {
        return match val.as_u64() {
            Some(secs) if (MIN_AGENT_TIMEOUT_SECS..=MAX_AGENT_TIMEOUT_SECS).contains(&secs) => secs,
            Some(secs) => {
                diagnostics.push(format!(
                    "agent.{key} must be between {MIN_AGENT_TIMEOUT_SECS} and {MAX_AGENT_TIMEOUT_SECS} secs \
                     (got {secs}; default {default_secs} secs used)"
                ));
                default_secs
            }
            None => {
                diagnostics.push(format!(
                    "agent.{key} must be an integer between {MIN_AGENT_TIMEOUT_SECS} and \
                     {MAX_AGENT_TIMEOUT_SECS} secs (default {default_secs} secs used)"
                ));
                default_secs
            }
        };
    }
    if let Some(val) = raw_ms.filter(|v| !v.is_null()) {
        let min_ms = MIN_AGENT_TIMEOUT_SECS * 1000;
        let max_ms = MAX_AGENT_TIMEOUT_SECS * 1000;
        return match val.as_u64() {
            Some(ms) if (min_ms..=max_ms).contains(&ms) => ms.div_ceil(1000),
            Some(ms) => {
                diagnostics.push(format!(
                    "agent.{legacy_key} must be between {min_ms} and {max_ms} ms \
                     (got {ms}; default {default_secs} secs used)"
                ));
                default_secs
            }
            None => {
                diagnostics.push(format!(
                    "agent.{legacy_key} must be an integer between {min_ms} and \
                     {max_ms} ms (default {default_secs} secs used)"
                ));
                default_secs
            }
        };
    }
    default_secs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_documented_example_loads_cleanly() {
        let text = include_str!("../../../../docs/bricks.example.json");
        let agent = from_config_json(text).unwrap();
        assert_eq!(agent.max_tokens, None);
        let all = crate::BricksConfig::from_texts(Some(text), &[]);
        assert!(all.diagnostics.is_empty(), "{:?}", all.diagnostics);
    }

    #[test]
    fn invalid_sections_are_errors() {
        for (text, needle) in [
            (r#"{"agent":{"model":"no-slash"}}"#, "provider_id/model_id"),
            (r#"{"agent":{"bogus":1}}"#, "unknown field"),
        ] {
            let e = from_config_json(text).unwrap_err();
            assert!(e.contains(needle), "{text}: {e}");
        }
    }

    #[test]
    fn a_permissions_section_is_reported_and_not_applied() {
        let text = r#"{"permissions":{"default":"deny","tools":{"Bash":"deny"}}}"#;
        assert!(from_config_json(text).is_ok(), "agent still loads");
        let all = crate::BricksConfig::from_texts(Some(text), &[]);
        assert!(
            all.diagnostics
                .iter()
                .any(|d| d.contains("permissions is no longer read")),
            "{:?}",
            all.diagnostics
        );
    }

    #[test]
    fn the_retry_budget_is_read_checked_and_defaulted() {
        let a = from_config_json("{}").unwrap();
        assert_eq!(a.retry_after_max_wait_ms, RETRY_AFTER_MAX_WAIT_MS);
        let a = from_config_json(r#"{"agent":{"retry_after_max_wait_ms":1500}}"#).unwrap();
        assert_eq!(a.retry_after_max_wait_ms, 1500);
        let a = from_config_json(r#"{"agent":{"retry_after_max_wait_ms":0}}"#).unwrap();
        assert_eq!(a.retry_after_max_wait_ms, 0, "0 is a valid budget");
        let e = from_config_json(r#"{"agent":{"retry_after_max_wait_ms":-1}}"#).unwrap_err();
        assert!(e.contains("agent"), "{e}");
        let e = from_config_json(r#"{"agent":{"retry_after":5}}"#).unwrap_err();
        assert!(e.contains("agent") && e.contains("retry_after"), "{e}");
    }
}
