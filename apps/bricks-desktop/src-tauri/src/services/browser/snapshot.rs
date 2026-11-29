//! Accessibility-tree snapshot builder and element ref resolver for browser tabs.

use super::cdp::{DEFAULT_CDP_TIMEOUT, TabCdpClient};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

pub const DEFAULT_MAX_NODES: usize = 300;
pub const DEFAULT_MAX_CHARS: usize = 14_000;
pub const MAX_PAGE_TEXT_CHARS: usize = 6_000;

/// Cached target resolved from a `[ref_N]` token returned by `browser_read_page`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefTarget {
    pub backend_dom_node_id: i64,
    pub role: String,
    pub name: String,
    pub generation: u64,
}

/// Output returned by [`read_page`].
#[derive(Debug, Clone)]
pub struct PageSnapshot {
    pub url: String,
    pub title: String,
    pub tree: String,
    pub refs: HashMap<String, RefTarget>,
    pub text: Option<String>,
    pub truncated: bool,
    pub generation: u64,
}

/// Captures a compact accessibility tree and optional readable text from `cdp`.
pub async fn read_page(
    cdp: &TabCdpClient,
    url: &str,
    title: &str,
    interactive_only: bool,
    include_text: bool,
    max_chars: usize,
) -> Result<PageSnapshot, String> {
    let generation = cdp.generation();
    let ax_res = cdp
        .call(
            "Accessibility.getFullAXTree",
            json!({}),
            DEFAULT_CDP_TIMEOUT,
        )
        .await?;

    let nodes = ax_res
        .get("nodes")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);

    let char_budget = max_chars.clamp(500, 40_000);
    let (tree, refs, truncated) = build_ax_snapshot(
        nodes,
        interactive_only,
        DEFAULT_MAX_NODES,
        char_budget,
        generation,
    );

    let text = if include_text {
        let eval = cdp
            .call(
                "Runtime.evaluate",
                json!({
                    "expression": format!(
                        "(() => {{ const el = document.querySelector('main') || document.body; const raw = el ? (el.innerText || '') : ''; return raw.replace(/\\n{{3,}}/g, '\\n\\n').trim().slice(0, {}); }})()",
                        MAX_PAGE_TEXT_CHARS
                    ),
                    "returnByValue": true,
                    "awaitPromise": false
                }),
                DEFAULT_CDP_TIMEOUT,
            )
            .await
            .ok();
        eval.and_then(|v| {
            v.get("result")
                .and_then(|r| r.get("value"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(String::from)
        })
    } else {
        None
    };

    Ok(PageSnapshot {
        url: url.to_string(),
        title: title.to_string(),
        tree,
        refs,
        text,
        truncated,
        generation,
    })
}

/// Formats CDP `Accessibility.getFullAXTree` nodes into a compact indented text
/// tree and a lookup map of `ref_1..ref_N` to [`RefTarget`].
pub fn build_ax_snapshot(
    nodes: &[Value],
    interactive_only: bool,
    max_nodes: usize,
    max_chars: usize,
    generation: u64,
) -> (String, HashMap<String, RefTarget>, bool) {
    if nodes.is_empty() {
        return (String::new(), HashMap::new(), false);
    }

    let mut by_id: HashMap<&str, &Value> = HashMap::with_capacity(nodes.len());
    let mut child_set: HashSet<&str> = HashSet::new();
    for node in nodes {
        if let Some(id) = node.get("nodeId").and_then(Value::as_str) {
            by_id.insert(id, node);
        }
        if let Some(children) = node.get("childIds").and_then(Value::as_array) {
            for cid in children.iter().filter_map(Value::as_str) {
                child_set.insert(cid);
            }
        }
    }

    let mut roots: Vec<&str> = nodes
        .iter()
        .filter_map(|n| n.get("nodeId").and_then(Value::as_str))
        .filter(|id| !child_set.contains(id))
        .collect();
    if roots.is_empty()
        && let Some(first_id) = nodes[0].get("nodeId").and_then(Value::as_str)
    {
        roots.push(first_id);
    }

    let mut ctx = SnapshotBuilder {
        by_id: &by_id,
        interactive_only,
        max_nodes: max_nodes.max(1),
        max_chars: max_chars.max(64),
        generation,
        visited: HashSet::with_capacity(nodes.len()),
        lines: Vec::new(),
        refs: HashMap::new(),
        char_count: 0,
        next_ref: 1,
        truncated: false,
    };

    for root in roots {
        if ctx.truncated {
            break;
        }
        ctx.visit(root, 0, None);
    }

    (ctx.lines.join("\n"), ctx.refs, ctx.truncated)
}

struct SnapshotBuilder<'a> {
    by_id: &'a HashMap<&'a str, &'a Value>,
    interactive_only: bool,
    max_nodes: usize,
    max_chars: usize,
    generation: u64,
    visited: HashSet<&'a str>,
    lines: Vec<String>,
    refs: HashMap<String, RefTarget>,
    char_count: usize,
    next_ref: usize,
    truncated: bool,
}

impl<'a> SnapshotBuilder<'a> {
    fn visit(&mut self, node_id: &'a str, depth: usize, parent_name: Option<&str>) {
        if self.truncated || !self.visited.insert(node_id) {
            return;
        }
        let Some(node) = self.by_id.get(node_id).copied() else {
            return;
        };

        let ignored = node
            .get("ignored")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let role = ax_str(node.get("role")).unwrap_or("");
        let name = ax_str(node.get("name"))
            .map(sanitize_inline)
            .unwrap_or_default();
        let value = ax_str(node.get("value"))
            .map(sanitize_inline)
            .unwrap_or_default();
        let backend_dom_node_id = node.get("backendDOMNodeId").and_then(Value::as_i64);
        let props = extract_props(node.get("properties"));

        let interactive = is_interactive_role(role) || props.focusable;
        let structural = is_structural_role(role);
        let redundant_text =
            role == "StaticText" && parent_name.is_some_and(|p| !p.is_empty() && p == name);

        let include = if ignored || redundant_text {
            false
        } else if self.interactive_only {
            interactive && backend_dom_node_id.is_some()
        } else if structural {
            false
        } else {
            interactive || !name.is_empty() || !value.is_empty() || is_landmark_role(role)
        };

        let next_depth = if include {
            if self.lines.len() >= self.max_nodes {
                self.truncated = true;
                return;
            }

            let ref_prefix = if let Some(backend_id) = backend_dom_node_id
                && !matches!(role, "RootWebArea" | "WebArea" | "StaticText")
            {
                let ref_id = format!("ref_{}", self.next_ref);
                self.next_ref += 1;
                self.refs.insert(
                    ref_id.clone(),
                    RefTarget {
                        backend_dom_node_id: backend_id,
                        role: role.to_string(),
                        name: name.clone(),
                        generation: self.generation,
                    },
                );
                format!("[{ref_id}] ")
            } else {
                String::new()
            };

            let indent = "  ".repeat(depth.min(8));
            let mut line = format!("{indent}{ref_prefix}{role}");
            if !name.is_empty() {
                line.push_str(&format!(" \"{}\"", clip_chars(&name, 160)));
            }
            if !value.is_empty() && value != name {
                line.push_str(&format!(" value=\"{}\"", clip_chars(&value, 120)));
            }
            if let Some(level) = props.level {
                line.push_str(&format!(" level={level}"));
            }
            if !props.flags.is_empty() {
                line.push_str(&format!(" ({})", props.flags.join(", ")));
            }

            let added_chars = line.chars().count() + usize::from(!self.lines.is_empty());
            if self.char_count + added_chars > self.max_chars {
                self.truncated = true;
                return;
            }
            self.char_count += added_chars;
            self.lines.push(line);
            depth + 1
        } else {
            depth
        };

        let pass_name = if !name.is_empty() {
            Some(name.as_str())
        } else {
            parent_name
        };

        if let Some(children) = node.get("childIds").and_then(Value::as_array) {
            for cid in children.iter().filter_map(Value::as_str) {
                if self.truncated {
                    break;
                }
                self.visit(cid, next_depth, pass_name);
            }
        }
    }
}

struct AxProps {
    focusable: bool,
    level: Option<i64>,
    flags: Vec<String>,
}

fn extract_props(props_val: Option<&Value>) -> AxProps {
    let mut out = AxProps {
        focusable: false,
        level: None,
        flags: Vec::new(),
    };
    let Some(arr) = props_val.and_then(Value::as_array) else {
        return out;
    };
    for prop in arr {
        let Some(name) = prop.get("name").and_then(Value::as_str) else {
            continue;
        };
        let val = prop.get("value").and_then(|v| v.get("value"));
        match name {
            "focusable" => {
                if val.and_then(Value::as_bool) == Some(true) {
                    out.focusable = true;
                }
            }
            "focused" => {
                if val.and_then(Value::as_bool) == Some(true) {
                    out.flags.push("focused".into());
                }
            }
            "disabled" => {
                if val.and_then(Value::as_bool) == Some(true) {
                    out.flags.push("disabled".into());
                }
            }
            "required" => {
                if val.and_then(Value::as_bool) == Some(true) {
                    out.flags.push("required".into());
                }
            }
            "readonly" => {
                if val.and_then(Value::as_bool) == Some(true) {
                    out.flags.push("readonly".into());
                }
            }
            "selected" => {
                if val.and_then(Value::as_bool) == Some(true) {
                    out.flags.push("selected".into());
                }
            }
            "expanded" => {
                if let Some(b) = val.and_then(Value::as_bool) {
                    out.flags.push(format!("expanded={b}"));
                }
            }
            "checked" => match val {
                Some(Value::Bool(true)) => out.flags.push("checked".into()),
                Some(Value::String(s)) if s == "true" || s == "mixed" => {
                    out.flags.push(format!("checked={s}"));
                }
                _ => {}
            },
            "level" => {
                out.level = val.and_then(Value::as_i64);
            }
            _ => {}
        }
    }
    out
}

fn ax_str(field: Option<&Value>) -> Option<&str> {
    field.and_then(|f| f.get("value")).and_then(Value::as_str)
}

fn is_interactive_role(role: &str) -> bool {
    matches!(
        role,
        "button"
            | "link"
            | "textbox"
            | "searchbox"
            | "combobox"
            | "listbox"
            | "option"
            | "checkbox"
            | "radio"
            | "switch"
            | "tab"
            | "menuitem"
            | "menuitemcheckbox"
            | "menuitemradio"
            | "slider"
            | "spinbutton"
            | "treeitem"
            | "select"
            | "textarea"
            | "popUpButton"
            | "toggleButton"
    )
}

fn is_structural_role(role: &str) -> bool {
    matches!(
        role,
        "" | "none"
            | "generic"
            | "GenericContainer"
            | "InlineTextBox"
            | "LineBreak"
            | "LayoutTable"
            | "LayoutTableRow"
            | "LayoutTableCell"
            | "RootWebArea"
            | "WebArea"
            | "Iframe"
            | "IframePresentational"
            | "presentation"
    )
}

fn is_landmark_role(role: &str) -> bool {
    matches!(
        role,
        "navigation" | "main" | "form" | "dialog" | "alert" | "alertdialog" | "search"
    )
}

fn sanitize_inline(raw: &str) -> String {
    raw.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn clip_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let mut clipped: String = s.chars().take(max.saturating_sub(3)).collect();
    clipped.push_str("...");
    clipped
}

/// Validates that `target` belongs to the current document generation.
pub fn ensure_fresh_ref(
    cdp: &TabCdpClient,
    ref_id: &str,
    target: &RefTarget,
) -> Result<(), String> {
    let current = cdp.generation();
    if target.generation != current {
        return Err(format!(
            "Element ref '{ref_id}' is stale because the page navigated or updated since it was captured. Call browser_read_page again to get fresh refs."
        ));
    }
    Ok(())
}

/// Resolves a `RefTarget` to a CDP `Runtime.RemoteObject` `objectId`.
pub async fn resolve_ref_object_id(
    cdp: &TabCdpClient,
    ref_id: &str,
    target: &RefTarget,
) -> Result<String, String> {
    ensure_fresh_ref(cdp, ref_id, target)?;
    let resolved = cdp
        .call(
            "DOM.resolveNode",
            json!({ "backendNodeId": target.backend_dom_node_id }),
            DEFAULT_CDP_TIMEOUT,
        )
        .await?;
    resolved
        .get("object")
        .and_then(|o| o.get("objectId"))
        .and_then(Value::as_str)
        .map(String::from)
        .ok_or_else(|| {
            format!(
                "Element ref '{ref_id}' could not be resolved in the DOM. Call browser_read_page again to refresh refs."
            )
        })
}

/// Scrolls a `RefTarget` into view and computes its viewport center `(x, y)`.
pub async fn resolve_ref_center(
    cdp: &TabCdpClient,
    ref_id: &str,
    target: &RefTarget,
) -> Result<(f64, f64), String> {
    ensure_fresh_ref(cdp, ref_id, target)?;

    // Scroll into view first (best-effort; hidden/inline elements may still resolve below).
    let _ = cdp
        .call(
            "DOM.scrollIntoViewIfNeeded",
            json!({ "backendNodeId": target.backend_dom_node_id }),
            DEFAULT_CDP_TIMEOUT,
        )
        .await;

    // Preferred path: DOM.getBoxModel quad center.
    if let Ok(box_res) = cdp
        .call(
            "DOM.getBoxModel",
            json!({ "backendNodeId": target.backend_dom_node_id }),
            DEFAULT_CDP_TIMEOUT,
        )
        .await
        && let Some(center) = box_model_center(&box_res)
    {
        return Ok(center);
    }

    // Fallback path: DOM.resolveNode + getBoundingClientRect().
    let object_id = resolve_ref_object_id(cdp, ref_id, target).await?;
    let rect_res = cdp
        .call(
            "Runtime.callFunctionOn",
            json!({
                "objectId": object_id,
                "functionDeclaration": "function() { if (this.scrollIntoView) { this.scrollIntoView({ block: 'center', inline: 'center' }); } const r = this.getBoundingClientRect(); return { x: r.left + r.width / 2, y: r.top + r.height / 2, w: r.width, h: r.height }; }",
                "returnByValue": true
            }),
            DEFAULT_CDP_TIMEOUT,
        )
        .await?;

    let val = rect_res.get("result").and_then(|r| r.get("value"));
    let x = val.and_then(|v| v.get("x")).and_then(Value::as_f64);
    let y = val.and_then(|v| v.get("y")).and_then(Value::as_f64);
    let w = val
        .and_then(|v| v.get("w"))
        .and_then(Value::as_f64)
        .unwrap_or(0.0);
    let h = val
        .and_then(|v| v.get("h"))
        .and_then(Value::as_f64)
        .unwrap_or(0.0);

    match (x, y) {
        (Some(x), Some(y)) if x.is_finite() && y.is_finite() && (w > 0.0 || h > 0.0) => Ok((x, y)),
        _ => Err(format!(
            "Element ref '{ref_id}' has no visible bounding box on screen. Try scrolling or calling browser_read_page again."
        )),
    }
}

fn box_model_center(box_res: &Value) -> Option<(f64, f64)> {
    let model = box_res.get("model")?;
    for key in ["content", "padding", "border"] {
        if let Some(quad) = model.get(key).and_then(Value::as_array)
            && quad.len() == 8
        {
            let xs: Vec<f64> = [0, 2, 4, 6]
                .into_iter()
                .filter_map(|i| quad[i].as_f64())
                .collect();
            let ys: Vec<f64> = [1, 3, 5, 7]
                .into_iter()
                .filter_map(|i| quad[i].as_f64())
                .collect();
            if xs.len() == 4 && ys.len() == 4 {
                let min_x = xs.iter().copied().fold(f64::INFINITY, f64::min);
                let max_x = xs.iter().copied().fold(f64::NEG_INFINITY, f64::max);
                let min_y = ys.iter().copied().fold(f64::INFINITY, f64::min);
                let max_y = ys.iter().copied().fold(f64::NEG_INFINITY, f64::max);
                if (max_x - min_x) > 0.0 && (max_y - min_y) > 0.0 {
                    let cx = xs.iter().sum::<f64>() / 4.0;
                    let cy = ys.iter().sum::<f64>() / 4.0;
                    if cx.is_finite() && cy.is_finite() {
                        return Some((cx, cy));
                    }
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_ax_tree() -> Vec<Value> {
        vec![
            json!({
                "nodeId": "1",
                "ignored": false,
                "role": { "type": "role", "value": "RootWebArea" },
                "name": { "type": "computedString", "value": "Login - Example" },
                "childIds": ["2", "3"],
                "backendDOMNodeId": 100
            }),
            json!({
                "nodeId": "2",
                "ignored": false,
                "role": { "type": "role", "value": "heading" },
                "name": { "type": "computedString", "value": "Sign in" },
                "properties": [
                    { "name": "level", "value": { "type": "integer", "value": 1 } }
                ],
                "childIds": ["2a"],
                "backendDOMNodeId": 101
            }),
            json!({
                "nodeId": "2a",
                "ignored": false,
                "role": { "type": "role", "value": "StaticText" },
                "name": { "type": "computedString", "value": "Sign in" },
                "childIds": [],
                "backendDOMNodeId": 102
            }),
            json!({
                "nodeId": "3",
                "ignored": true,
                "role": { "type": "role", "value": "generic" },
                "childIds": ["4", "5", "6"]
            }),
            json!({
                "nodeId": "4",
                "ignored": false,
                "role": { "type": "role", "value": "textbox" },
                "name": { "type": "computedString", "value": "Email" },
                "value": { "type": "string", "value": "a@b.c" },
                "properties": [
                    { "name": "focusable", "value": { "type": "boolean", "value": true } },
                    { "name": "focused", "value": { "type": "boolean", "value": true } }
                ],
                "childIds": [],
                "backendDOMNodeId": 201
            }),
            json!({
                "nodeId": "5",
                "ignored": false,
                "role": { "type": "role", "value": "checkbox" },
                "name": { "type": "computedString", "value": "Remember me" },
                "properties": [
                    { "name": "checked", "value": { "type": "tristate", "value": "true" } }
                ],
                "childIds": [],
                "backendDOMNodeId": 202
            }),
            json!({
                "nodeId": "6",
                "ignored": false,
                "role": { "type": "role", "value": "button" },
                "name": { "type": "computedString", "value": "Submit" },
                "properties": [
                    { "name": "focusable", "value": { "type": "boolean", "value": true } }
                ],
                "childIds": ["6a"],
                "backendDOMNodeId": 203
            }),
            json!({
                "nodeId": "6a",
                "ignored": false,
                "role": { "type": "role", "value": "StaticText" },
                "name": { "type": "computedString", "value": "Submit" },
                "childIds": [],
                "backendDOMNodeId": 204
            }),
        ]
    }

    #[test]
    fn builds_compact_full_tree_skipping_ignored_containers_and_redundant_text() {
        let nodes = sample_ax_tree();
        let (tree, refs, truncated) = build_ax_snapshot(&nodes, false, 100, 10_000, 7);
        assert!(!truncated);
        assert!(tree.contains("[ref_1] heading \"Sign in\" level=1"));
        assert!(tree.contains("[ref_2] textbox \"Email\" value=\"a@b.c\" (focused)"));
        assert!(tree.contains("[ref_3] checkbox \"Remember me\" (checked=true)"));
        assert!(tree.contains("[ref_4] button \"Submit\""));
        // Redundant StaticText children whose text matches parent name are omitted.
        assert!(!tree.contains("StaticText"));
        assert_eq!(refs.len(), 4);
        assert_eq!(refs["ref_2"].backend_dom_node_id, 201);
        assert_eq!(refs["ref_2"].generation, 7);
        assert_eq!(refs["ref_4"].backend_dom_node_id, 203);
    }

    #[test]
    fn interactive_only_filters_out_non_interactive_headings() {
        let nodes = sample_ax_tree();
        let (tree, refs, truncated) = build_ax_snapshot(&nodes, true, 100, 10_000, 3);
        assert!(!truncated);
        assert!(!tree.contains("heading"));
        assert!(tree.contains("[ref_1] textbox \"Email\" value=\"a@b.c\" (focused)"));
        assert!(tree.contains("[ref_2] checkbox \"Remember me\" (checked=true)"));
        assert!(tree.contains("[ref_3] button \"Submit\""));
        assert_eq!(refs.len(), 3);
    }

    #[test]
    fn enforces_max_nodes_and_max_chars_budgets() {
        let nodes = sample_ax_tree();
        let (_tree, refs, truncated) = build_ax_snapshot(&nodes, false, 2, 10_000, 1);
        assert!(truncated);
        assert_eq!(refs.len(), 2);

        let (tree2, _refs2, truncated2) = build_ax_snapshot(&nodes, false, 100, 70, 1);
        assert!(truncated2);
        assert!(tree2.chars().count() <= 70);
    }

    #[test]
    fn box_model_center_computes_quad_midpoint() {
        let model = json!({
            "model": {
                "content": [10.0, 20.0, 110.0, 20.0, 110.0, 60.0, 10.0, 60.0]
            }
        });
        assert_eq!(box_model_center(&model), Some((60.0, 40.0)));
    }
}
