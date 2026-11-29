//! Agent tools for controlling the embedded Bricks Chromium browser.

use super::BrowserService;
use super::cdp::{DEFAULT_CDP_TIMEOUT, TabCdpClient};
use super::snapshot::{self, DEFAULT_MAX_CHARS};
use base64::Engine as _;
use bricks_tools::{PermissionLevel, Tool, ToolCategory, ToolContext, ToolImage, ToolResult};
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::{Duration, Instant};

const MAX_WAIT_MS: u64 = 30_000;
const DEFAULT_WAIT_TIMEOUT_MS: u64 = 10_000;

/// Lends all embedded browser tools to every agent session.
pub struct BrowserLender {
    pub browser: Arc<BrowserService>,
}

impl BrowserLender {
    pub fn all_tools(browser: &Arc<BrowserService>) -> Vec<Arc<dyn Tool>> {
        vec![
            Arc::new(BrowserTabsTool(Arc::clone(browser))),
            Arc::new(BrowserNavigateTool(Arc::clone(browser))),
            Arc::new(BrowserReadPageTool(Arc::clone(browser))),
            Arc::new(BrowserClickTool(Arc::clone(browser))),
            Arc::new(BrowserTypeTool(Arc::clone(browser))),
            Arc::new(BrowserSelectTool(Arc::clone(browser))),
            Arc::new(BrowserPressKeyTool(Arc::clone(browser))),
            Arc::new(BrowserScrollTool(Arc::clone(browser))),
            Arc::new(BrowserHoverTool(Arc::clone(browser))),
            Arc::new(BrowserScreenshotTool(Arc::clone(browser))),
            Arc::new(BrowserWaitTool(Arc::clone(browser))),
            Arc::new(BrowserConsoleLogsTool(Arc::clone(browser))),
            Arc::new(BrowserNetworkLogsTool(Arc::clone(browser))),
        ]
    }
}

impl bricks_agent::ToolLender for BrowserLender {
    fn tools(&self) -> Vec<Arc<dyn Tool>> {
        Self::all_tools(&self.browser)
    }
}

/// Debug-only dispatcher used by the `browser_debug_tool` Tauri command during
/// live MCP verification. Supports all 13 browser tools plus `"eval_js"`.
#[cfg(debug_assertions)]
pub async fn execute_debug_tool(
    browser: &Arc<BrowserService>,
    name: &str,
    input: Value,
) -> Result<Value, String> {
    if name == "eval_js" {
        let tab_id = input.get("tab_id").and_then(Value::as_str);
        let expression = input
            .get("expression")
            .and_then(Value::as_str)
            .ok_or_else(|| "eval_js requires string parameter 'expression'".to_string())?;
        let tab = browser.begin_agent_action("debug", tab_id, false)?;
        let res = tab
            .cdp
            .call(
                "Runtime.evaluate",
                json!({
                    "expression": expression,
                    "returnByValue": true,
                    "awaitPromise": true
                }),
                DEFAULT_CDP_TIMEOUT,
            )
            .await?;
        let value = res
            .get("result")
            .and_then(|r| r.get("value"))
            .cloned()
            .unwrap_or(Value::Null);
        return Ok(json!({
            "is_error": res.get("exceptionDetails").is_some(),
            "value": value,
            "raw": res,
        }));
    }

    let tools = BrowserLender::all_tools(browser);
    let Some(tool) = tools.into_iter().find(|t| t.name() == name) else {
        return Err(format!("unknown browser tool '{name}'"));
    };
    let ctx = ToolContext {
        working_dir: std::env::temp_dir(),
        session_id: "debug-browser".to_string(),
        permissions: Arc::new(bricks_tools::permissions::AllowAll),
        cost_tracker: Arc::new(bricks_tools::CostTracker::new()),
        mcp_manager: None,
        extensions: bricks_tools::Extensions::default(),
    };
    let result = tool.execute(input, &ctx).await;
    Ok(json!({
        "is_error": result.is_error,
        "content": result.content,
        "metadata": result.metadata,
        "image_count": result.images.len(),
        "image_bytes": result.images.first().map(|i| i.bytes),
    }))
}

fn opt_str<'a>(input: &'a Value, key: &str) -> Option<&'a str> {
    input
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn opt_bool(input: &Value, key: &str, default: bool) -> bool {
    input.get(key).and_then(Value::as_bool).unwrap_or(default)
}

fn opt_u64(input: &Value, key: &str) -> Option<u64> {
    input.get(key).and_then(Value::as_u64)
}

fn opt_f64(input: &Value, key: &str) -> Option<f64> {
    input.get(key).and_then(Value::as_f64)
}

async fn dispatch_mouse_click(
    cdp: &TabCdpClient,
    x: f64,
    y: f64,
    button: &str,
    click_count: u64,
) -> Result<(), String> {
    cdp.call(
        "Input.dispatchMouseEvent",
        json!({ "type": "mouseMoved", "x": x, "y": y }),
        DEFAULT_CDP_TIMEOUT,
    )
    .await?;

    let count = click_count.clamp(1, 3);
    for step in 1..=count {
        cdp.call(
            "Input.dispatchMouseEvent",
            json!({
                "type": "mousePressed",
                "x": x,
                "y": y,
                "button": button,
                "clickCount": step
            }),
            DEFAULT_CDP_TIMEOUT,
        )
        .await?;
        cdp.call(
            "Input.dispatchMouseEvent",
            json!({
                "type": "mouseReleased",
                "x": x,
                "y": y,
                "button": button,
                "clickCount": step
            }),
            DEFAULT_CDP_TIMEOUT,
        )
        .await?;
    }
    Ok(())
}

async fn resolve_click_coords(
    browser: &BrowserService,
    tab_id: &str,
    cdp: &TabCdpClient,
    input: &Value,
) -> Result<(f64, f64), String> {
    if let Some(ref_id) = opt_str(input, "ref_id") {
        let target = browser.lookup_tab_ref(tab_id, ref_id)?;
        return snapshot::resolve_ref_center(cdp, ref_id, &target).await;
    }
    match (opt_f64(input, "x"), opt_f64(input, "y")) {
        (Some(x), Some(y)) if x.is_finite() && y.is_finite() => Ok((x, y)),
        _ => Err(
            "Provide either 'ref_id' (from browser_read_page) or numeric 'x' and 'y' coordinates."
                .to_string(),
        ),
    }
}

struct KeySpec {
    key: String,
    code: String,
    vk: i64,
    text: Option<String>,
}

fn resolve_key_spec(raw: &str) -> KeySpec {
    match raw {
        "Enter" | "Return" => KeySpec {
            key: "Enter".into(),
            code: "Enter".into(),
            vk: 13,
            text: Some("\r".into()),
        },
        "Tab" => KeySpec {
            key: "Tab".into(),
            code: "Tab".into(),
            vk: 9,
            text: None,
        },
        "Escape" | "Esc" => KeySpec {
            key: "Escape".into(),
            code: "Escape".into(),
            vk: 27,
            text: None,
        },
        "Backspace" => KeySpec {
            key: "Backspace".into(),
            code: "Backspace".into(),
            vk: 8,
            text: None,
        },
        "Delete" => KeySpec {
            key: "Delete".into(),
            code: "Delete".into(),
            vk: 46,
            text: None,
        },
        "Space" | " " => KeySpec {
            key: " ".into(),
            code: "Space".into(),
            vk: 32,
            text: Some(" ".into()),
        },
        "ArrowUp" => KeySpec {
            key: "ArrowUp".into(),
            code: "ArrowUp".into(),
            vk: 38,
            text: None,
        },
        "ArrowDown" => KeySpec {
            key: "ArrowDown".into(),
            code: "ArrowDown".into(),
            vk: 40,
            text: None,
        },
        "ArrowLeft" => KeySpec {
            key: "ArrowLeft".into(),
            code: "ArrowLeft".into(),
            vk: 37,
            text: None,
        },
        "ArrowRight" => KeySpec {
            key: "ArrowRight".into(),
            code: "ArrowRight".into(),
            vk: 39,
            text: None,
        },
        "Home" => KeySpec {
            key: "Home".into(),
            code: "Home".into(),
            vk: 36,
            text: None,
        },
        "End" => KeySpec {
            key: "End".into(),
            code: "End".into(),
            vk: 35,
            text: None,
        },
        "PageUp" => KeySpec {
            key: "PageUp".into(),
            code: "PageUp".into(),
            vk: 33,
            text: None,
        },
        "PageDown" => KeySpec {
            key: "PageDown".into(),
            code: "PageDown".into(),
            vk: 34,
            text: None,
        },
        other => {
            let mut chars = other.chars();
            if let (Some(ch), None) = (chars.next(), chars.next()) {
                let (code, vk) = if ch.is_ascii_alphabetic() {
                    let upper = ch.to_ascii_uppercase();
                    (format!("Key{upper}"), upper as i64)
                } else if ch.is_ascii_digit() {
                    (format!("Digit{ch}"), ch as i64)
                } else {
                    (String::new(), ch as i64)
                };
                KeySpec {
                    key: other.to_string(),
                    code,
                    vk,
                    text: Some(other.to_string()),
                }
            } else {
                KeySpec {
                    key: other.to_string(),
                    code: other.to_string(),
                    vk: 0,
                    text: None,
                }
            }
        }
    }
}

fn modifier_bitmask(modifiers: &[String]) -> i64 {
    let mut mask = 0i64;
    for m in modifiers {
        match m.trim().to_ascii_lowercase().as_str() {
            "alt" | "option" => mask |= 1,
            "ctrl" | "control" => mask |= 2,
            "meta" | "cmd" | "command" | "super" => mask |= 4,
            "shift" => mask |= 8,
            _ => {}
        }
    }
    mask
}

async fn dispatch_key_press(
    cdp: &TabCdpClient,
    key: &str,
    modifiers: i64,
    commands: Option<&[&str]>,
) -> Result<(), String> {
    let spec = resolve_key_spec(key);
    let send_text = (modifiers & (1 | 2 | 4)) == 0;

    let mut down = json!({
        "type": "rawKeyDown",
        "key": spec.key,
        "modifiers": modifiers,
    });
    if !spec.code.is_empty() {
        down["code"] = Value::String(spec.code.clone());
    }
    if spec.vk != 0 {
        down["windowsVirtualKeyCode"] = json!(spec.vk);
        down["nativeVirtualKeyCode"] = json!(spec.vk);
    }
    if send_text && let Some(t) = &spec.text {
        down["text"] = Value::String(t.clone());
        down["unmodifiedText"] = Value::String(t.clone());
    }
    if let Some(cmds) = commands {
        down["commands"] = json!(cmds);
    }

    cdp.call("Input.dispatchKeyEvent", down, DEFAULT_CDP_TIMEOUT)
        .await?;

    if send_text
        && let Some(t) = &spec.text
        && spec.key != "Enter"
    {
        cdp.call(
            "Input.dispatchKeyEvent",
            json!({
                "type": "char",
                "text": t,
                "unmodifiedText": t,
                "modifiers": modifiers
            }),
            DEFAULT_CDP_TIMEOUT,
        )
        .await?;
    }

    let mut up = json!({
        "type": "keyUp",
        "key": spec.key,
        "modifiers": modifiers,
    });
    if !spec.code.is_empty() {
        up["code"] = Value::String(spec.code);
    }
    if spec.vk != 0 {
        up["windowsVirtualKeyCode"] = json!(spec.vk);
        up["nativeVirtualKeyCode"] = json!(spec.vk);
    }
    cdp.call("Input.dispatchKeyEvent", up, DEFAULT_CDP_TIMEOUT)
        .await?;
    Ok(())
}

// ─── 1. browser_tabs ─────────────────────────────────────────────────────────

struct BrowserTabsTool(Arc<BrowserService>);

#[async_trait::async_trait]
impl Tool for BrowserTabsTool {
    fn name(&self) -> &str {
        "browser_tabs"
    }
    fn description(&self) -> &str {
        "Manage tabs in the built-in Bricks Chromium browser (list, create, close, activate). \
         SAFETY: NEVER bypass CAPTCHAs, login/2FA screens, or payment pages. Stop immediately and ask the user to complete them directly in the visible built-in Bricks browser, then resume after confirmation."
    }
    fn permission_level(&self) -> PermissionLevel {
        PermissionLevel::ReadOnly
    }
    fn permission_level_for(&self, input: &Value) -> PermissionLevel {
        match opt_str(input, "action") {
            Some("list") | None => PermissionLevel::ReadOnly,
            _ => PermissionLevel::Write,
        }
    }
    fn is_concurrent_safe(&self, _input: &Value) -> bool {
        false
    }
    fn category(&self) -> ToolCategory {
        ToolCategory::Web
    }
    fn input_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": ["list", "create", "close", "activate"],
                    "description": "Tab operation to perform."
                },
                "tab_id": {
                    "type": "string",
                    "description": "Target tab id (required for close and activate)."
                },
                "url": {
                    "type": "string",
                    "description": "Optional URL to open when action is 'create' (defaults to about:blank)."
                }
            },
            "required": ["action"]
        })
    }

    async fn execute(&self, input: Value, ctx: &ToolContext) -> ToolResult {
        if let Err(err) = self.0.ensure_agent_allowed() {
            return ToolResult::error(err);
        }
        let action = opt_str(&input, "action").unwrap_or("");
        match action {
            "list" => {
                self.0.mark_agent_panel_requested(&ctx.session_id);
                let state = self.0.state();
                if state.tabs.is_empty() {
                    return ToolResult::success("No browser tabs are open.");
                }
                let lines: Vec<String> = state
                    .tabs
                    .iter()
                    .map(|t| {
                        let active = if state.active_tab_id.as_deref() == Some(t.id.as_str()) {
                            " [active]"
                        } else {
                            ""
                        };
                        let loading = if t.loading { " (loading)" } else { "" };
                        format!("- {}{active}: \"{}\" ({}){loading}", t.id, t.title, t.url)
                    })
                    .collect();
                ToolResult::success(lines.join("\n"))
            }
            "create" => {
                let url = opt_str(&input, "url").map(String::from);
                match self.0.create_tab(url) {
                    Ok(state) => {
                        self.0.mark_agent_panel_requested(&ctx.session_id);
                        let active_id = state.active_tab_id.unwrap_or_default();
                        let tab = state.tabs.iter().find(|t| t.id == active_id);
                        let url_text = tab.map(|t| t.url.as_str()).unwrap_or("about:blank");
                        ToolResult::success(format!(
                            "Created browser tab {active_id} ({url_text})."
                        ))
                    }
                    Err(e) => ToolResult::error(e.message),
                }
            }
            "close" => {
                let Some(tab_id) = opt_str(&input, "tab_id") else {
                    return ToolResult::error("'tab_id' is required for action 'close'.");
                };
                match self.0.close_tab(tab_id) {
                    Ok(_) => ToolResult::success(format!("Closed browser tab {tab_id}.")),
                    Err(e) => ToolResult::error(e.message),
                }
            }
            "activate" => {
                let Some(tab_id) = opt_str(&input, "tab_id") else {
                    return ToolResult::error("'tab_id' is required for action 'activate'.");
                };
                match self.0.activate_tab(tab_id) {
                    Ok(_) => {
                        self.0.mark_agent_panel_requested(&ctx.session_id);
                        ToolResult::success(format!("Activated browser tab {tab_id}."))
                    }
                    Err(e) => ToolResult::error(e.message),
                }
            }
            other => ToolResult::error(format!(
                "Unknown browser_tabs action '{other}'. Use list, create, close, or activate."
            )),
        }
    }
}

// ─── 2. browser_navigate ─────────────────────────────────────────────────────

struct BrowserNavigateTool(Arc<BrowserService>);

#[async_trait::async_trait]
impl Tool for BrowserNavigateTool {
    fn name(&self) -> &str {
        "browser_navigate"
    }
    fn description(&self) -> &str {
        "Navigate a tab in the built-in Bricks browser (goto, back, forward, reload). Creates a tab automatically if none is open. \
         SAFETY: NEVER bypass CAPTCHAs, login/2FA screens, or payment pages. Stop immediately and ask the user to complete them directly in the visible built-in Bricks browser, then resume after confirmation."
    }
    fn permission_level(&self) -> PermissionLevel {
        PermissionLevel::Write
    }
    fn is_concurrent_safe(&self, _input: &Value) -> bool {
        false
    }
    fn category(&self) -> ToolCategory {
        ToolCategory::Web
    }
    fn input_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": ["goto", "back", "forward", "reload"],
                    "description": "Navigation action (defaults to 'goto' when url is supplied)."
                },
                "url": {
                    "type": "string",
                    "description": "Target http/https URL (required for action 'goto')."
                },
                "tab_id": {
                    "type": "string",
                    "description": "Optional tab id; defaults to the active tab."
                }
            }
        })
    }

    async fn execute(&self, input: Value, ctx: &ToolContext) -> ToolResult {
        if let Err(err) = self.0.ensure_agent_allowed() {
            return ToolResult::error(err);
        }
        let tab_id = opt_str(&input, "tab_id");
        let action = opt_str(&input, "action").unwrap_or("goto");

        let res = match action {
            "goto" => {
                let Some(url) = opt_str(&input, "url") else {
                    return ToolResult::error(
                        "'url' is required for browser_navigate(action=\"goto\").",
                    );
                };
                self.0.navigate(tab_id, url).map_err(|e| e.message)
            }
            "back" => self.0.go_back(tab_id).map_err(|e| e.message),
            "forward" => self.0.go_forward(tab_id).map_err(|e| e.message),
            "reload" => self.0.reload(tab_id).map_err(|e| e.message),
            other => Err(format!(
                "Unknown browser_navigate action '{other}'. Use goto, back, forward, or reload."
            )),
        };

        let state = match res {
            Ok(s) => s,
            Err(e) => return ToolResult::error(e),
        };
        self.0.mark_agent_panel_requested(&ctx.session_id);

        let target_id = tab_id
            .map(String::from)
            .or(state.active_tab_id)
            .unwrap_or_default();

        // Give the page a brief window to settle before returning.
        let deadline = Instant::now() + Duration::from_millis(2500);
        while Instant::now() < deadline {
            if !self.0.is_tab_loading(&target_id) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(75)).await;
        }

        let current = self.0.state();
        let tab_info = current.tabs.iter().find(|t| t.id == target_id);
        match tab_info {
            Some(t) => ToolResult::success(format!(
                "Tab {} navigated ({action}): {} (title: \"{}\", loading: {})",
                t.id, t.url, t.title, t.loading
            )),
            None => ToolResult::success(format!("Navigation '{action}' dispatched.")),
        }
    }
}

// ─── 3. browser_read_page ────────────────────────────────────────────────────

struct BrowserReadPageTool(Arc<BrowserService>);

#[async_trait::async_trait]
impl Tool for BrowserReadPageTool {
    fn name(&self) -> &str {
        "browser_read_page"
    }
    fn description(&self) -> &str {
        "Read the current page in the built-in Bricks browser as a compact accessibility tree with element refs ([ref_1], [ref_2], ...) and optional page text. Always prefer this over screenshots for reading and locating interactive elements. \
         SAFETY: NEVER bypass CAPTCHAs, login/2FA screens, or payment pages. Stop immediately and ask the user to complete them directly in the visible built-in Bricks browser, then resume after confirmation."
    }
    fn permission_level(&self) -> PermissionLevel {
        PermissionLevel::ReadOnly
    }
    fn category(&self) -> ToolCategory {
        ToolCategory::Web
    }
    fn input_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "tab_id": { "type": "string", "description": "Optional tab id; defaults to active tab." },
                "interactive_only": { "type": "boolean", "description": "Only return interactive controls (default false)." },
                "include_text": { "type": "boolean", "description": "Include readable main body text (default true)." },
                "max_chars": { "type": "integer", "description": "Max characters for the accessibility tree (default 14000)." }
            }
        })
    }

    async fn execute(&self, input: Value, ctx: &ToolContext) -> ToolResult {
        let tab = match self
            .0
            .begin_agent_action(&ctx.session_id, opt_str(&input, "tab_id"), false)
        {
            Ok(t) => t,
            Err(e) => return ToolResult::error(e),
        };
        let interactive_only = opt_bool(&input, "interactive_only", false);
        let include_text = opt_bool(&input, "include_text", true);
        let max_chars = opt_u64(&input, "max_chars")
            .map(|n| n as usize)
            .unwrap_or(DEFAULT_MAX_CHARS);

        let snap = match snapshot::read_page(
            &tab.cdp,
            &tab.url,
            &tab.title,
            interactive_only,
            include_text,
            max_chars,
        )
        .await
        {
            Ok(s) => s,
            Err(e) => return ToolResult::error(e),
        };

        let ref_count = snap.refs.len();
        self.0.store_tab_refs(&tab.id, snap.refs);

        let mut out = format!(
            "Tab: {}\nTitle: {}\nURL: {}\nRefs: {}\n\nAccessibility tree:\n{}",
            tab.id,
            snap.title,
            snap.url,
            ref_count,
            if snap.tree.is_empty() {
                "(empty)"
            } else {
                snap.tree.as_str()
            }
        );
        if snap.truncated {
            out.push_str(
                "\n[tree truncated to budget; use interactive_only=true or scroll to inspect more]",
            );
        }
        if let Some(text) = &snap.text {
            out.push_str("\n\nPage text:\n");
            out.push_str(text);
        }

        ToolResult::success(out).with_metadata(json!({
            "tab_id": tab.id,
            "url": snap.url,
            "title": snap.title,
            "ref_count": ref_count,
            "truncated": snap.truncated,
            "generation": snap.generation
        }))
    }
}

// ─── 4. browser_click ────────────────────────────────────────────────────────

struct BrowserClickTool(Arc<BrowserService>);

#[async_trait::async_trait]
impl Tool for BrowserClickTool {
    fn name(&self) -> &str {
        "browser_click"
    }
    fn description(&self) -> &str {
        "Click an element by ref_id (from browser_read_page) or viewport coordinates (x, y) in the built-in Bricks browser. \
         SAFETY: NEVER click through CAPTCHAs, login/2FA confirmations, or payment buttons without explicit user intervention. Stop and ask the user to complete them in the visible browser."
    }
    fn permission_level(&self) -> PermissionLevel {
        PermissionLevel::Write
    }
    fn is_concurrent_safe(&self, _input: &Value) -> bool {
        false
    }
    fn category(&self) -> ToolCategory {
        ToolCategory::Web
    }
    fn input_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "ref_id": { "type": "string", "description": "Element ref token from browser_read_page (e.g. 'ref_3')." },
                "x": { "type": "number", "description": "Viewport X coordinate (used when ref_id is omitted)." },
                "y": { "type": "number", "description": "Viewport Y coordinate (used when ref_id is omitted)." },
                "button": { "type": "string", "enum": ["left", "right", "middle"], "description": "Mouse button (default 'left')." },
                "click_count": { "type": "integer", "description": "Click count 1..3 (default 1)." },
                "tab_id": { "type": "string", "description": "Optional tab id; defaults to active tab." }
            }
        })
    }

    async fn execute(&self, input: Value, ctx: &ToolContext) -> ToolResult {
        let tab = match self
            .0
            .begin_agent_action(&ctx.session_id, opt_str(&input, "tab_id"), false)
        {
            Ok(t) => t,
            Err(e) => return ToolResult::error(e),
        };
        let (x, y) = match resolve_click_coords(&self.0, &tab.id, &tab.cdp, &input).await {
            Ok(coords) => coords,
            Err(e) => return ToolResult::error(e),
        };
        let button = opt_str(&input, "button").unwrap_or("left");
        let click_count = opt_u64(&input, "click_count").unwrap_or(1);
        match dispatch_mouse_click(&tab.cdp, x, y, button, click_count).await {
            Ok(()) => ToolResult::success(format!(
                "Clicked ({button}, x={x:.1}, y={y:.1}) in tab {}.",
                tab.id
            )),
            Err(e) => ToolResult::error(e),
        }
    }
}

// ─── 5. browser_type ─────────────────────────────────────────────────────────

struct BrowserTypeTool(Arc<BrowserService>);

#[async_trait::async_trait]
impl Tool for BrowserTypeTool {
    fn name(&self) -> &str {
        "browser_type"
    }
    fn description(&self) -> &str {
        "Focus an input (optional ref_id) and insert text using Chromium Input.insertText (compatible with React/Svelte controlled inputs). \
         SAFETY: NEVER enter passwords, 2FA codes, payment card details, or CAPTCHA solutions on the user's behalf. Ask the user to type sensitive credentials directly in the visible built-in Bricks browser."
    }
    fn permission_level(&self) -> PermissionLevel {
        PermissionLevel::Write
    }
    fn is_concurrent_safe(&self, _input: &Value) -> bool {
        false
    }
    fn category(&self) -> ToolCategory {
        ToolCategory::Web
    }
    fn input_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "ref_id": { "type": "string", "description": "Element ref from browser_read_page to focus before typing." },
                "text": { "type": "string", "description": "Text to insert." },
                "clear": { "type": "boolean", "description": "Select all and delete existing input value first (default false)." },
                "submit": { "type": "boolean", "description": "Press Enter after inserting text (default false)." },
                "tab_id": { "type": "string", "description": "Optional tab id; defaults to active tab." }
            },
            "required": ["text"]
        })
    }

    async fn execute(&self, input: Value, ctx: &ToolContext) -> ToolResult {
        let Some(text) = input.get("text").and_then(Value::as_str) else {
            return ToolResult::error("'text' is required for browser_type.");
        };
        let tab = match self
            .0
            .begin_agent_action(&ctx.session_id, opt_str(&input, "tab_id"), false)
        {
            Ok(t) => t,
            Err(e) => return ToolResult::error(e),
        };

        if let Some(ref_id) = opt_str(&input, "ref_id") {
            let target = match self.0.lookup_tab_ref(&tab.id, ref_id) {
                Ok(t) => t,
                Err(e) => return ToolResult::error(e),
            };
            match snapshot::resolve_ref_center(&tab.cdp, ref_id, &target).await {
                Ok((x, y)) => {
                    if let Err(e) = dispatch_mouse_click(&tab.cdp, x, y, "left", 1).await {
                        return ToolResult::error(e);
                    }
                }
                Err(e) => return ToolResult::error(e),
            }
            let _ = tab
                .cdp
                .call(
                    "DOM.focus",
                    json!({ "backendNodeId": target.backend_dom_node_id }),
                    DEFAULT_CDP_TIMEOUT,
                )
                .await;
        }

        if opt_bool(&input, "clear", false) {
            let select_all_mod = if cfg!(target_os = "macos") { 4 } else { 2 };
            let _ = dispatch_key_press(&tab.cdp, "a", select_all_mod, Some(&["selectAll"])).await;
            if let Err(e) = dispatch_key_press(&tab.cdp, "Backspace", 0, None).await {
                return ToolResult::error(e);
            }
        }

        if !text.is_empty()
            && let Err(e) = tab
                .cdp
                .call(
                    "Input.insertText",
                    json!({ "text": text }),
                    DEFAULT_CDP_TIMEOUT,
                )
                .await
        {
            return ToolResult::error(e);
        }

        if opt_bool(&input, "submit", false)
            && let Err(e) = dispatch_key_press(&tab.cdp, "Enter", 0, None).await
        {
            return ToolResult::error(e);
        }

        ToolResult::success(format!(
            "Typed {} character(s) into tab {}.",
            text.chars().count(),
            tab.id
        ))
    }
}

// ─── 6. browser_select ───────────────────────────────────────────────────────

struct BrowserSelectTool(Arc<BrowserService>);

#[async_trait::async_trait]
impl Tool for BrowserSelectTool {
    fn name(&self) -> &str {
        "browser_select"
    }
    fn description(&self) -> &str {
        "Select an option on a <select> element by ref_id using value or label, dispatching input and change events. \
         SAFETY: NEVER bypass CAPTCHAs, login/2FA screens, or payment pages."
    }
    fn permission_level(&self) -> PermissionLevel {
        PermissionLevel::Write
    }
    fn is_concurrent_safe(&self, _input: &Value) -> bool {
        false
    }
    fn category(&self) -> ToolCategory {
        ToolCategory::Web
    }
    fn input_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "ref_id": { "type": "string", "description": "Element ref of the <select> control from browser_read_page." },
                "value": { "type": "string", "description": "Option value attribute to select." },
                "label": { "type": "string", "description": "Option visible label/text to select." },
                "tab_id": { "type": "string", "description": "Optional tab id; defaults to active tab." }
            },
            "required": ["ref_id"]
        })
    }

    async fn execute(&self, input: Value, ctx: &ToolContext) -> ToolResult {
        let Some(ref_id) = opt_str(&input, "ref_id") else {
            return ToolResult::error("'ref_id' is required for browser_select.");
        };
        let value = opt_str(&input, "value");
        let label = opt_str(&input, "label");
        if value.is_none() && label.is_none() {
            return ToolResult::error("Provide 'value' or 'label' for browser_select.");
        }
        let tab = match self
            .0
            .begin_agent_action(&ctx.session_id, opt_str(&input, "tab_id"), false)
        {
            Ok(t) => t,
            Err(e) => return ToolResult::error(e),
        };
        let target = match self.0.lookup_tab_ref(&tab.id, ref_id) {
            Ok(t) => t,
            Err(e) => return ToolResult::error(e),
        };
        let object_id = match snapshot::resolve_ref_object_id(&tab.cdp, ref_id, &target).await {
            Ok(id) => id,
            Err(e) => return ToolResult::error(e),
        };

        let res = match tab
            .cdp
            .call(
                "Runtime.callFunctionOn",
                json!({
                    "objectId": object_id,
                    "arguments": [
                        { "value": value },
                        { "value": label }
                    ],
                    "functionDeclaration": "function(wantedValue, wantedLabel) {\n\
                        if (!this || this.tagName !== 'SELECT') { return { ok: false, error: 'Target element is not a <select>.' }; }\n\
                        const opts = Array.from(this.options || []);\n\
                        const match = opts.find(o => (wantedValue !== null && o.value === wantedValue) || (wantedLabel !== null && (o.textContent || o.label || '').trim() === wantedLabel));\n\
                        if (!match) { return { ok: false, error: 'No matching option found.' }; }\n\
                        this.value = match.value;\n\
                        match.selected = true;\n\
                        this.dispatchEvent(new Event('input', { bubbles: true }));\n\
                        this.dispatchEvent(new Event('change', { bubbles: true }));\n\
                        return { ok: true, value: match.value, label: (match.textContent || match.label || '').trim() };\n\
                    }",
                    "returnByValue": true
                }),
                DEFAULT_CDP_TIMEOUT,
            )
            .await
        {
            Ok(v) => v,
            Err(e) => return ToolResult::error(e),
        };

        let val = res.get("result").and_then(|r| r.get("value"));
        if val.and_then(|v| v.get("ok")).and_then(Value::as_bool) == Some(true) {
            let sel_val = val
                .and_then(|v| v.get("value"))
                .and_then(Value::as_str)
                .unwrap_or("");
            let sel_lbl = val
                .and_then(|v| v.get("label"))
                .and_then(Value::as_str)
                .unwrap_or("");
            ToolResult::success(format!(
                "Selected option \"{sel_lbl}\" (value=\"{sel_val}\") on {ref_id}."
            ))
        } else {
            let err = val
                .and_then(|v| v.get("error"))
                .and_then(Value::as_str)
                .unwrap_or("failed to select option");
            ToolResult::error(err)
        }
    }
}

// ─── 7. browser_press_key ────────────────────────────────────────────────────

struct BrowserPressKeyTool(Arc<BrowserService>);

#[async_trait::async_trait]
impl Tool for BrowserPressKeyTool {
    fn name(&self) -> &str {
        "browser_press_key"
    }
    fn description(&self) -> &str {
        "Send a keyboard key press with optional modifiers (alt, ctrl, meta, shift) to the active browser tab. \
         SAFETY: NEVER bypass CAPTCHAs, login/2FA screens, or payment pages."
    }
    fn permission_level(&self) -> PermissionLevel {
        PermissionLevel::Write
    }
    fn is_concurrent_safe(&self, _input: &Value) -> bool {
        false
    }
    fn category(&self) -> ToolCategory {
        ToolCategory::Web
    }
    fn input_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "key": { "type": "string", "description": "Key name such as Enter, Escape, Tab, ArrowDown, Backspace, or a single character." },
                "modifiers": {
                    "type": "array",
                    "items": { "type": "string" },
                    "description": "Optional modifier keys (alt, ctrl, meta, shift)."
                },
                "tab_id": { "type": "string", "description": "Optional tab id; defaults to active tab." }
            },
            "required": ["key"]
        })
    }

    async fn execute(&self, input: Value, ctx: &ToolContext) -> ToolResult {
        let Some(key) = opt_str(&input, "key") else {
            return ToolResult::error("'key' is required for browser_press_key.");
        };
        let tab = match self
            .0
            .begin_agent_action(&ctx.session_id, opt_str(&input, "tab_id"), false)
        {
            Ok(t) => t,
            Err(e) => return ToolResult::error(e),
        };
        let modifiers: Vec<String> = input
            .get("modifiers")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(String::from)
                    .collect()
            })
            .unwrap_or_default();
        let mask = modifier_bitmask(&modifiers);
        match dispatch_key_press(&tab.cdp, key, mask, None).await {
            Ok(()) => ToolResult::success(format!("Pressed key '{key}' in tab {}.", tab.id)),
            Err(e) => ToolResult::error(e),
        }
    }
}

// ─── 8. browser_scroll ───────────────────────────────────────────────────────

struct BrowserScrollTool(Arc<BrowserService>);

#[async_trait::async_trait]
impl Tool for BrowserScrollTool {
    fn name(&self) -> &str {
        "browser_scroll"
    }
    fn description(&self) -> &str {
        "Scroll the page or a specific element (ref_id) using a mouse wheel event in the built-in Bricks browser. \
         SAFETY: NEVER bypass CAPTCHAs, login/2FA screens, or payment pages."
    }
    fn permission_level(&self) -> PermissionLevel {
        PermissionLevel::Write
    }
    fn is_concurrent_safe(&self, _input: &Value) -> bool {
        false
    }
    fn category(&self) -> ToolCategory {
        ToolCategory::Web
    }
    fn input_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "direction": { "type": "string", "enum": ["up", "down", "left", "right"], "description": "Scroll direction (default 'down')." },
                "amount": { "type": "number", "description": "Scroll distance in pixels (default 500)." },
                "delta_x": { "type": "number", "description": "Explicit horizontal wheel delta." },
                "delta_y": { "type": "number", "description": "Explicit vertical wheel delta." },
                "ref_id": { "type": "string", "description": "Optional element ref to scroll over." },
                "tab_id": { "type": "string", "description": "Optional tab id; defaults to active tab." }
            }
        })
    }

    async fn execute(&self, input: Value, ctx: &ToolContext) -> ToolResult {
        let tab = match self
            .0
            .begin_agent_action(&ctx.session_id, opt_str(&input, "tab_id"), false)
        {
            Ok(t) => t,
            Err(e) => return ToolResult::error(e),
        };

        let amount = opt_f64(&input, "amount").unwrap_or(500.0).abs().min(5000.0);
        let (dx, dy) = if input.get("delta_x").is_some() || input.get("delta_y").is_some() {
            (
                opt_f64(&input, "delta_x").unwrap_or(0.0),
                opt_f64(&input, "delta_y").unwrap_or(0.0),
            )
        } else {
            match opt_str(&input, "direction").unwrap_or("down") {
                "up" => (0.0, -amount),
                "down" => (0.0, amount),
                "left" => (-amount, 0.0),
                "right" => (amount, 0.0),
                other => {
                    return ToolResult::error(format!(
                        "Unknown scroll direction '{other}'. Use up, down, left, or right."
                    ));
                }
            }
        };

        let (x, y) = if let Some(ref_id) = opt_str(&input, "ref_id") {
            let target = match self.0.lookup_tab_ref(&tab.id, ref_id) {
                Ok(t) => t,
                Err(e) => return ToolResult::error(e),
            };
            match snapshot::resolve_ref_center(&tab.cdp, ref_id, &target).await {
                Ok(c) => c,
                Err(e) => return ToolResult::error(e),
            }
        } else {
            let vp = tab
                .cdp
                .call(
                    "Runtime.evaluate",
                    json!({
                        "expression": "({ x: window.innerWidth / 2, y: window.innerHeight / 2 })",
                        "returnByValue": true
                    }),
                    DEFAULT_CDP_TIMEOUT,
                )
                .await
                .ok();
            let val = vp
                .as_ref()
                .and_then(|v| v.get("result"))
                .and_then(|r| r.get("value"));
            (
                val.and_then(|v| v.get("x"))
                    .and_then(Value::as_f64)
                    .unwrap_or(240.0),
                val.and_then(|v| v.get("y"))
                    .and_then(Value::as_f64)
                    .unwrap_or(300.0),
            )
        };

        match tab
            .cdp
            .call(
                "Input.dispatchMouseEvent",
                json!({
                    "type": "mouseWheel",
                    "x": x,
                    "y": y,
                    "deltaX": dx,
                    "deltaY": dy
                }),
                DEFAULT_CDP_TIMEOUT,
            )
            .await
        {
            Ok(_) => ToolResult::success(format!(
                "Scrolled (delta_x={dx:.0}, delta_y={dy:.0}) in tab {}.",
                tab.id
            )),
            Err(e) => ToolResult::error(e),
        }
    }
}

// ─── 9. browser_hover ────────────────────────────────────────────────────────

struct BrowserHoverTool(Arc<BrowserService>);

#[async_trait::async_trait]
impl Tool for BrowserHoverTool {
    fn name(&self) -> &str {
        "browser_hover"
    }
    fn description(&self) -> &str {
        "Move the mouse pointer over an element (ref_id) or coordinates (x, y) in the built-in Bricks browser. \
         SAFETY: NEVER bypass CAPTCHAs, login/2FA screens, or payment pages."
    }
    fn permission_level(&self) -> PermissionLevel {
        PermissionLevel::Write
    }
    fn is_concurrent_safe(&self, _input: &Value) -> bool {
        false
    }
    fn category(&self) -> ToolCategory {
        ToolCategory::Web
    }
    fn input_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "ref_id": { "type": "string", "description": "Element ref from browser_read_page." },
                "x": { "type": "number", "description": "Viewport X coordinate." },
                "y": { "type": "number", "description": "Viewport Y coordinate." },
                "tab_id": { "type": "string", "description": "Optional tab id; defaults to active tab." }
            }
        })
    }

    async fn execute(&self, input: Value, ctx: &ToolContext) -> ToolResult {
        let tab = match self
            .0
            .begin_agent_action(&ctx.session_id, opt_str(&input, "tab_id"), false)
        {
            Ok(t) => t,
            Err(e) => return ToolResult::error(e),
        };
        let (x, y) = match resolve_click_coords(&self.0, &tab.id, &tab.cdp, &input).await {
            Ok(coords) => coords,
            Err(e) => return ToolResult::error(e),
        };
        match tab
            .cdp
            .call(
                "Input.dispatchMouseEvent",
                json!({ "type": "mouseMoved", "x": x, "y": y }),
                DEFAULT_CDP_TIMEOUT,
            )
            .await
        {
            Ok(_) => ToolResult::success(format!("Hovered at ({x:.1}, {y:.1}) in tab {}.", tab.id)),
            Err(e) => ToolResult::error(e),
        }
    }
}

// ─── 10. browser_screenshot ──────────────────────────────────────────────────

struct BrowserScreenshotTool(Arc<BrowserService>);

#[async_trait::async_trait]
impl Tool for BrowserScreenshotTool {
    fn name(&self) -> &str {
        "browser_screenshot"
    }
    fn description(&self) -> &str {
        "Capture a PNG screenshot of the active or target browser tab. Use browser_read_page first for normal inspection; use screenshots only when visual layout matters. \
         SAFETY: NEVER bypass CAPTCHAs, login/2FA screens, or payment pages."
    }
    fn permission_level(&self) -> PermissionLevel {
        PermissionLevel::ReadOnly
    }
    fn category(&self) -> ToolCategory {
        ToolCategory::Web
    }
    fn input_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "tab_id": { "type": "string", "description": "Optional tab id; defaults to active tab." },
                "full_page": { "type": "boolean", "description": "Capture beyond the visible viewport (default false)." }
            }
        })
    }

    async fn execute(&self, input: Value, ctx: &ToolContext) -> ToolResult {
        let tab = match self
            .0
            .begin_agent_action(&ctx.session_id, opt_str(&input, "tab_id"), false)
        {
            Ok(t) => t,
            Err(e) => return ToolResult::error(e),
        };
        let full_page = opt_bool(&input, "full_page", false);
        let res = match tab
            .cdp
            .call(
                "Page.captureScreenshot",
                json!({
                    "format": "png",
                    "captureBeyondViewport": full_page
                }),
                Duration::from_secs(15),
            )
            .await
        {
            Ok(v) => v,
            Err(e) => return ToolResult::error(e),
        };

        let Some(data_base64) = res.get("data").and_then(Value::as_str).map(String::from) else {
            return ToolResult::error("Page.captureScreenshot returned no image data.");
        };
        let bytes = match base64::engine::general_purpose::STANDARD.decode(&data_base64) {
            Ok(raw) => raw.len(),
            Err(e) => return ToolResult::error(format!("invalid screenshot base64: {e}")),
        };

        let summary = format!(
            "Captured PNG screenshot of tab {} ({}, {} bytes).",
            tab.id, tab.url, bytes
        );
        ToolResult::success(summary).with_images(vec![ToolImage {
            media_type: "image/png".to_string(),
            data_base64,
            path: Some("browser-screenshot.png".to_string()),
            bytes,
        }])
    }
}

// ─── 11. browser_wait ────────────────────────────────────────────────────────

struct BrowserWaitTool(Arc<BrowserService>);

#[async_trait::async_trait]
impl Tool for BrowserWaitTool {
    fn name(&self) -> &str {
        "browser_wait"
    }
    fn description(&self) -> &str {
        "Wait for a duration (ms), page load completion, CSS selector, or visible text in a browser tab (bounded at 30s max). \
         SAFETY: NEVER bypass CAPTCHAs, login/2FA screens, or payment pages."
    }
    fn permission_level(&self) -> PermissionLevel {
        PermissionLevel::ReadOnly
    }
    fn category(&self) -> ToolCategory {
        ToolCategory::Web
    }
    fn input_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "ms": { "type": "integer", "description": "Fixed delay in milliseconds (max 30000)." },
                "selector": { "type": "string", "description": "CSS selector to wait for." },
                "text": { "type": "string", "description": "Substring to wait for in document body text." },
                "load": { "type": "boolean", "description": "Wait for document.readyState === 'complete'." },
                "timeout_ms": { "type": "integer", "description": "Maximum wait duration in ms (default 10000, max 30000)." },
                "tab_id": { "type": "string", "description": "Optional tab id; defaults to active tab." }
            }
        })
    }

    async fn execute(&self, input: Value, ctx: &ToolContext) -> ToolResult {
        let tab = match self
            .0
            .begin_agent_action(&ctx.session_id, opt_str(&input, "tab_id"), false)
        {
            Ok(t) => t,
            Err(e) => return ToolResult::error(e),
        };

        let selector = opt_str(&input, "selector").map(String::from);
        let text = opt_str(&input, "text").map(String::from);
        let wait_load = opt_bool(&input, "load", false);
        let fixed_ms = opt_u64(&input, "ms").map(|m| m.min(MAX_WAIT_MS));
        let timeout_ms = opt_u64(&input, "timeout_ms")
            .unwrap_or(DEFAULT_WAIT_TIMEOUT_MS)
            .min(MAX_WAIT_MS);

        if selector.is_none() && text.is_none() && !wait_load {
            let sleep_ms = fixed_ms.unwrap_or(500);
            tokio::time::sleep(Duration::from_millis(sleep_ms)).await;
            return ToolResult::success(format!("Waited {sleep_ms}ms on tab {}.", tab.id));
        }

        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        loop {
            let mut ready = true;

            if wait_load {
                if self.0.is_tab_loading(&tab.id) {
                    ready = false;
                } else {
                    let state = eval_bool(&tab.cdp, "document.readyState === 'complete'").await;
                    if !state {
                        ready = false;
                    }
                }
            }

            if ready && let Some(sel) = &selector {
                let sel_json = serde_json::to_string(sel).unwrap_or_else(|_| "\"\"".into());
                let expr = format!(
                    "(() => {{ try {{ return document.querySelector({sel_json}) !== null; }} catch (_) {{ return false; }} }})()"
                );
                if !eval_bool(&tab.cdp, &expr).await {
                    ready = false;
                }
            }

            if ready && let Some(needle) = &text {
                let needle_json = serde_json::to_string(needle).unwrap_or_else(|_| "\"\"".into());
                let expr = format!(
                    "(() => ((document.body && document.body.innerText) || '').includes({needle_json}))()"
                );
                if !eval_bool(&tab.cdp, &expr).await {
                    ready = false;
                }
            }

            if ready {
                return ToolResult::success(format!("Wait condition satisfied on tab {}.", tab.id));
            }
            if Instant::now() >= deadline {
                return ToolResult::error(format!(
                    "Timed out after {timeout_ms}ms waiting for condition on tab {}.",
                    tab.id
                ));
            }
            tokio::time::sleep(Duration::from_millis(120)).await;
        }
    }
}

async fn eval_bool(cdp: &TabCdpClient, expression: &str) -> bool {
    cdp.call(
        "Runtime.evaluate",
        json!({ "expression": expression, "returnByValue": true }),
        Duration::from_secs(3),
    )
    .await
    .ok()
    .and_then(|v| v.get("result")?.get("value")?.as_bool())
    .unwrap_or(false)
}

// ─── 12. browser_console_logs ────────────────────────────────────────────────

struct BrowserConsoleLogsTool(Arc<BrowserService>);

#[async_trait::async_trait]
impl Tool for BrowserConsoleLogsTool {
    fn name(&self) -> &str {
        "browser_console_logs"
    }
    fn description(&self) -> &str {
        "Read recent JavaScript console messages captured from a browser tab. \
         SAFETY: NEVER bypass CAPTCHAs, login/2FA screens, or payment pages."
    }
    fn permission_level(&self) -> PermissionLevel {
        PermissionLevel::ReadOnly
    }
    fn category(&self) -> ToolCategory {
        ToolCategory::Web
    }
    fn input_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "level": { "type": "string", "description": "Optional level filter (log, info, warn, warning, error, debug)." },
                "limit": { "type": "integer", "description": "Maximum entries to return (default 50, max 200)." },
                "clear": { "type": "boolean", "description": "Clear the console buffer after reading (default false)." },
                "tab_id": { "type": "string", "description": "Optional tab id; defaults to active tab." }
            }
        })
    }

    async fn execute(&self, input: Value, ctx: &ToolContext) -> ToolResult {
        let tab = match self
            .0
            .begin_agent_action(&ctx.session_id, opt_str(&input, "tab_id"), false)
        {
            Ok(t) => t,
            Err(e) => return ToolResult::error(e),
        };
        let level = opt_str(&input, "level");
        let limit = opt_u64(&input, "limit").unwrap_or(50) as usize;
        let clear = opt_bool(&input, "clear", false);
        let entries = tab.cdp.console_logs(level, limit, clear);
        if entries.is_empty() {
            return ToolResult::success(format!("No console logs captured for tab {}.", tab.id));
        }
        let lines: Vec<String> = entries
            .iter()
            .map(|e| {
                let loc = match (&e.url, e.line_number) {
                    (Some(u), Some(l)) => format!(" ({u}:{l})"),
                    (Some(u), None) => format!(" ({u})"),
                    _ => String::new(),
                };
                format!("[{}] {}{loc}", e.level, e.text)
            })
            .collect();
        ToolResult::success(lines.join("\n"))
    }
}

// ─── 13. browser_network_logs ────────────────────────────────────────────────

struct BrowserNetworkLogsTool(Arc<BrowserService>);

#[async_trait::async_trait]
impl Tool for BrowserNetworkLogsTool {
    fn name(&self) -> &str {
        "browser_network_logs"
    }
    fn description(&self) -> &str {
        "Read recent network requests and responses captured from a browser tab. \
         SAFETY: NEVER bypass CAPTCHAs, login/2FA screens, or payment pages."
    }
    fn permission_level(&self) -> PermissionLevel {
        PermissionLevel::ReadOnly
    }
    fn category(&self) -> ToolCategory {
        ToolCategory::Web
    }
    fn input_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "url_contains": { "type": "string", "description": "Optional case-insensitive URL substring filter." },
                "method": { "type": "string", "description": "Optional HTTP method filter (GET, POST, etc.)." },
                "limit": { "type": "integer", "description": "Maximum entries to return (default 50, max 200)." },
                "clear": { "type": "boolean", "description": "Clear the network buffer after reading (default false)." },
                "tab_id": { "type": "string", "description": "Optional tab id; defaults to active tab." }
            }
        })
    }

    async fn execute(&self, input: Value, ctx: &ToolContext) -> ToolResult {
        let tab = match self
            .0
            .begin_agent_action(&ctx.session_id, opt_str(&input, "tab_id"), false)
        {
            Ok(t) => t,
            Err(e) => return ToolResult::error(e),
        };
        let url_contains = opt_str(&input, "url_contains");
        let method = opt_str(&input, "method");
        let limit = opt_u64(&input, "limit").unwrap_or(50) as usize;
        let clear = opt_bool(&input, "clear", false);
        let entries = tab.cdp.network_logs(url_contains, method, limit, clear);
        if entries.is_empty() {
            return ToolResult::success(format!("No network logs captured for tab {}.", tab.id));
        }
        let lines: Vec<String> = entries
            .iter()
            .map(|e| {
                let status = match (e.status, &e.error) {
                    (Some(code), _) => format!("{code}"),
                    (None, Some(err)) => format!("FAILED({err})"),
                    (None, None) => "pending".into(),
                };
                let rtype = e
                    .resource_type
                    .as_deref()
                    .map(|t| format!(" [{t}]"))
                    .unwrap_or_default();
                format!("{} {} -> {}{rtype}", e.method, e.url, status)
            })
            .collect();
        ToolResult::success(lines.join("\n"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::hub::Hub;
    use crate::services::changes::ChangeJournal;

    #[test]
    fn browser_lender_exposes_all_13_web_tools_with_safety_guidance() {
        let dir = tempfile::tempdir().unwrap();
        let hub = Arc::new(Hub::new(Arc::new(ChangeJournal::at(
            dir.path().join("changes"),
        ))));
        let svc = BrowserService::new(hub, dir.path().join("browser-profile"));
        let lender = BrowserLender { browser: svc };
        let tools = bricks_agent::ToolLender::tools(&lender);
        let names: Vec<&str> = tools.iter().map(|t| t.name()).collect();
        assert_eq!(
            names,
            vec![
                "browser_tabs",
                "browser_navigate",
                "browser_read_page",
                "browser_click",
                "browser_type",
                "browser_select",
                "browser_press_key",
                "browser_scroll",
                "browser_hover",
                "browser_screenshot",
                "browser_wait",
                "browser_console_logs",
                "browser_network_logs",
            ]
        );
        for tool in &tools {
            assert_eq!(tool.category(), ToolCategory::Web);
            assert!(
                tool.description().contains("CAPTCHA"),
                "tool {} should include CAPTCHA safety policy",
                tool.name()
            );
        }
        // Verify browser_tabs permission_level_for distinguishes list vs mutations.
        let tabs_tool = &tools[0];
        assert_eq!(
            tabs_tool.permission_level_for(&json!({ "action": "list" })),
            PermissionLevel::ReadOnly
        );
        assert_eq!(
            tabs_tool.permission_level_for(&json!({ "action": "create" })),
            PermissionLevel::Write
        );
        assert!(!tabs_tool.is_concurrent_safe(&json!({ "action": "create" })));
    }

    #[test]
    fn key_spec_and_modifier_bitmask_map_common_keys() {
        let enter = resolve_key_spec("Enter");
        assert_eq!(enter.vk, 13);
        assert_eq!(enter.text.as_deref(), Some("\r"));

        let letter = resolve_key_spec("a");
        assert_eq!(letter.code, "KeyA");
        assert_eq!(letter.vk, 65);

        assert_eq!(modifier_bitmask(&["ctrl".into(), "shift".into()]), 2 | 8);
        assert_eq!(modifier_bitmask(&["cmd".into(), "alt".into()]), 4 | 1);
    }
}
