//! Playwright and Chrome DevTools nodes, built in. Same actions as the original MCP servers, in the
//! integrated browser: the person sees the page in the side panel of the ChatBot.

use crate::{ToolEnv, arg_bool, arg_str, arg_u64, truncate};
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;
use vibeflow_browser::Page;
use vibeflow_node_api::NodeError;
use vibeflow_node_api::events::StreamEvent;
use vibeflow_node_api::runtime::{Artifact, Tool, ToolCallContext};

pub const PLAYWRIGHT: &str = "playwrightMCP";
pub const DEVTOOLS: &str = "chromeDevToolsMCP";

/// Name in each server, action, description.
const PLAYWRIGHT_TOOLS: &[(&str, &str, &str)] = &[
    ("browser_navigate", "navigate", "Open an address in the browser"),
    ("browser_navigate_back", "back", "Go back to the previous page"),
    ("browser_snapshot", "snapshot", "Read the page as a tree of elements with their references. Better than a screenshot to act."),
    ("browser_click", "click", "Click on an element"),
    ("browser_type", "type", "Write a text in a field, in place of its content"),
    ("browser_fill_form", "form", "Fill several fields at once"),
    ("browser_select_option", "select", "Choose one or more options of a list"),
    ("browser_press_key", "press", "Press a key, such as Enter, ArrowLeft or Control+a"),
    ("browser_hover", "hover", "Put the mouse over an element"),
    ("browser_drag", "drag", "Drag an element and drop it on another one"),
    ("browser_wait_for", "wait", "Wait for a text to appear or to leave, or for some seconds"),
    ("browser_take_screenshot", "screenshot", "Take a picture of the page for the person. You do not see it: read the page with browser_snapshot."),
    ("browser_evaluate", "evaluate", "Run JavaScript in the page and read its result"),
    ("browser_console_messages", "console", "Read the messages of the console, errors included"),
    ("browser_network_requests", "requests", "List the requests made by the page"),
    ("browser_handle_dialog", "dialog", "Choose the answer to the next question (alert, confirm, prompt) of the page. Without it, they are accepted."),
    ("browser_resize", "resize", "Change the size of the page"),
    ("browser_close", "close", "Close the page"),
];

const DEVTOOLS_TOOLS: &[(&str, &str, &str)] = &[
    ("navigate_page", "navigate", "Open an address, go back, go forward or reload"),
    ("take_snapshot", "snapshot", "Read the page as a tree of elements with their references"),
    ("click", "click", "Click on an element"),
    ("fill", "type", "Write a text in a field, or choose an option of a list"),
    ("fill_form", "form", "Fill several fields at once"),
    ("press_key", "press", "Press a key, such as Enter or Control+a"),
    ("hover", "hover", "Put the mouse over an element"),
    ("drag", "drag", "Drag an element and drop it on another one"),
    ("wait_for", "wait", "Wait for a text to appear"),
    ("take_screenshot", "screenshot", "Take a picture of the page for the person. You do not see it: read the page with take_snapshot."),
    ("evaluate_script", "evaluate", "Run JavaScript in the page and read its result"),
    ("list_console_messages", "console", "Read the messages of the console, errors included"),
    ("list_network_requests", "requests", "List the requests made by the page"),
    ("get_network_request", "request", "Read a request: headers, body and answer"),
    ("performance_start_trace", "measure", "Load the page again and measure it: LCP, CLS, time to first byte, long tasks, slowest resources, memory"),
    ("emulate", "emulate", "Emulate a slow network, a slow processor or a dark display"),
    ("handle_dialog", "dialog", "Choose the answer to the next question (alert, confirm, prompt) of the page"),
    ("resize_page", "resize", "Change the size of the page"),
    ("close_page", "close", "Close the page"),
];

/// Given to the agents of the ChatBot that run commands, so that they can test what they start.
const COMPANIONS: &[&str] = &[
    "navigate", "snapshot", "click", "type", "press", "wait", "screenshot", "evaluate", "console", "requests",
];

struct BrowserTool {
    name: &'static str,
    action: &'static str,
    about: &'static str,
    env: ToolEnv,
}

fn list(all: &'static [(&str, &str, &str)], env: &ToolEnv) -> Vec<Arc<dyn Tool>> {
    all.iter()
        .map(|&(name, action, about)| {
            Arc::new(BrowserTool {
                name,
                action,
                about,
                env: env.clone(),
            }) as Arc<dyn Tool>
        })
        .collect()
}

pub(crate) fn tools(node: &str, env: &ToolEnv) -> Vec<Arc<dyn Tool>> {
    list(
        if node == PLAYWRIGHT {
            PLAYWRIGHT_TOOLS
        } else {
            DEVTOOLS_TOOLS
        },
        env,
    )
}

/// The useful part of the browser, for an agent that has no node for it.
pub fn browser_companions(env: &ToolEnv) -> Vec<Arc<dyn Tool>> {
    PLAYWRIGHT_TOOLS
        .iter()
        .filter(|t| COMPANIONS.contains(&t.1))
        .map(|&(name, action, about)| {
            Arc::new(BrowserTool {
                name,
                action,
                about,
                env: env.clone(),
            }) as Arc<dyn Tool>
        })
        .collect()
}

/// The element designated by a call: the servers do not give it the same name.
fn element(args: &Value) -> Option<String> {
    ["ref", "uid", "target", "selector"]
        .iter()
        .map(|k| arg_str(args, k))
        .find(|v| !v.trim().is_empty())
}

fn needed(args: &Value) -> Result<String, String> {
    element(args).ok_or_else(|| "ref is required: read it in a snapshot of the page".into())
}

fn schema(action: &str) -> Value {
    let reference = json!({"type": "string", "description": "Reference of the element in the last snapshot, such as e12, or a CSS selector"});
    let text = |about: &str| json!({"type": "string", "description": about});
    let number = |about: &str| json!({"type": "number", "description": about});
    let flag = |about: &str| json!({"type": "boolean", "description": about});
    let (props, required) = match action {
        "navigate" => (
            json!({"url": text("Address to open"), "type": {"type": "string", "enum": ["url", "back", "forward", "reload"], "description": "default url"}}),
            json!([]),
        ),
        "click" => (
            json!({"ref": reference, "button": {"type": "string", "enum": ["left", "right", "middle"]}, "doubleClick": flag("Double click")}),
            json!(["ref"]),
        ),
        "hover" => (json!({"ref": reference}), json!(["ref"])),
        "type" => (
            json!({"ref": reference, "text": text("Text to write; true or false for a box to tick"), "submit": flag("Press Enter after"), "slowly": flag("Key by key, for a page that listens to the keyboard")}),
            json!(["ref", "text"]),
        ),
        "form" => (
            json!({"fields": {"type": "array", "items": {"type": "object", "properties": {"ref": reference, "value": text("Text; true or false for a box; label of the option for a list")}, "required": ["ref", "value"]}}}),
            json!(["fields"]),
        ),
        "select" => (
            json!({"ref": reference, "values": {"type": "array", "items": {"type": "string"}, "description": "Values or labels"}}),
            json!(["ref", "values"]),
        ),
        "press" => (json!({"key": text("Key or combination")}), json!(["key"])),
        "drag" => (
            json!({"startRef": reference, "endRef": reference}),
            json!(["startRef", "endRef"]),
        ),
        "wait" => (
            json!({"text": text("Text that must appear"), "textGone": text("Text that must leave"), "time": number("Seconds to wait")}),
            json!([]),
        ),
        "screenshot" => (
            json!({"ref": reference, "fullPage": flag("The whole page, not only its visible part"), "type": {"type": "string", "enum": ["png", "jpeg"]}}),
            json!([]),
        ),
        "evaluate" => (
            json!({"function": text("() => { … } or (element) => { … } when ref is given"), "ref": reference}),
            json!(["function"]),
        ),
        "console" => (json!({"onlyErrors": flag("Only the errors")}), json!([])),
        "requests" => (
            json!({"filter": text("Part of the address"), "static": flag("Also the images, styles, scripts and fonts")}),
            json!([]),
        ),
        "request" => (json!({"reqid": text("Identifier given by the list")}), json!(["reqid"])),
        "emulate" => (
            json!({"networkConditions": {"type": "string", "enum": ["No emulation", "Offline", "Slow 3G", "Fast 3G", "Slow 4G", "Fast 4G"]}, "cpuThrottlingRate": number("Slowdown from 1 to 20"), "colorScheme": {"type": "string", "enum": ["auto", "light", "dark"]}}),
            json!([]),
        ),
        "dialog" => (
            json!({"accept": flag("Accept or refuse"), "promptText": text("Answer to a prompt")}),
            json!(["accept"]),
        ),
        "resize" => (
            json!({"width": number("Pixels"), "height": number("Pixels")}),
            json!(["width", "height"]),
        ),
        _ => (json!({}), json!([])),
    };
    json!({"type": "object", "properties": props, "required": required})
}

fn table(page: &Page, filter: &str, all: bool) -> String {
    let small = ["image", "stylesheet", "script", "font", "media"];
    let lines: Vec<String> = page
        .requests()
        .iter()
        .filter(|r| r.url.contains(filter) && (all || !small.contains(&r.kind.as_str())))
        .map(|r| {
            let end = match (r.status, r.error.as_str()) {
                (0, "") => "pending".to_string(),
                (0, e) => format!("failed: {e}"),
                (s, _) => s.to_string(),
            };
            format!("[{}] {} {} => {end}", r.id, r.method, r.url)
        })
        .collect();
    if lines.is_empty() {
        return "No request".into();
    }
    lines.join("\n")
}

impl BrowserTool {
    async fn run(&self, args: &Value, ctx: &ToolCallContext) -> Result<String, String> {
        let hub = &self.env.browsers;
        if self.action == "close" {
            hub.close(&ctx.chat_id).await;
            return Ok("The page is closed".into());
        }
        let fresh = hub.find(&ctx.chat_id).is_none();
        let page = hub.page(&ctx.chat_id).await?;
        if fresh {
            ctx.emit(StreamEvent::new("browser", json!({"open": true})));
        }
        page.activity(self.about);
        let done = self.act(&page, args, ctx).await;
        page.activity("");
        done
    }

    async fn act(&self, page: &Page, args: &Value, ctx: &ToolCallContext) -> Result<String, String> {
        match self.action {
            "navigate" => match arg_str(args, "type").as_str() {
                "back" => page.history(-1).await?,
                "forward" => page.history(1).await?,
                "reload" => page.reload().await?,
                _ => {
                    let url = arg_str(args, "url");
                    if url.trim().is_empty() {
                        return Err("url is required".into());
                    }
                    page.navigate(&url).await?;
                }
            },
            "back" => page.history(-1).await?,
            "snapshot" => {}
            "click" => {
                let times = 1 + u32::from(arg_bool(args, "doubleClick", false) || arg_bool(args, "dblClick", false));
                let button = arg_str(args, "button");
                page.click(&needed(args)?, &button, times).await?;
            }
            "hover" => page.hover(&needed(args)?).await?,
            "type" => {
                let e = needed(args)?;
                let value = args.get("text").or(args.get("value")).cloned();
                let value = value.map_or_else(String::new, |v| v.as_str().map_or_else(|| v.to_string(), Into::into));
                if arg_bool(args, "slowly", false) {
                    page.type_slowly(&e, &value).await?;
                } else {
                    page.fill(&e, &value).await?;
                }
                if arg_bool(args, "submit", false) {
                    page.press("Enter").await?;
                }
            }
            "form" => {
                let fields = args.get("fields").or(args.get("elements"));
                let fields = fields.and_then(Value::as_array).ok_or("fields is required")?;
                for f in fields {
                    let v = &f["value"];
                    let v = v.as_str().map_or_else(|| v.to_string(), Into::into);
                    let e = needed(f)?;
                    page.fill(&e, &v).await.map_err(|m| format!("{e}: {m}"))?;
                }
            }
            "select" => {
                let values = crate::arg_list(args, "values");
                page.select(&needed(args)?, &values).await?;
            }
            "press" => page.press(&arg_str(args, "key")).await?,
            "drag" => {
                let end = |a: &str, b: &str| {
                    Some(arg_str(args, a))
                        .filter(|v| !v.is_empty())
                        .unwrap_or_else(|| arg_str(args, b))
                };
                let (from, to) = (end("startRef", "from_uid"), end("endRef", "to_uid"));
                page.drag(&from, &to).await?;
            }
            "wait" => {
                let limit = Duration::from_secs(30);
                let (shown, gone) = (arg_str(args, "text"), arg_str(args, "textGone"));
                if let Some(s) = args["time"].as_f64() {
                    tokio::time::sleep(Duration::from_secs_f64(s.clamp(0.0, 60.0))).await;
                }
                if !shown.is_empty() {
                    page.wait_text(&shown, true, limit).await?;
                }
                if !gone.is_empty() {
                    page.wait_text(&gone, false, limit).await?;
                }
            }
            "screenshot" => {
                let kind = arg_str(args, "type") + &arg_str(args, "format");
                let full = arg_bool(args, "fullPage", false);
                let shot = page.screenshot(element(args).as_deref(), full, kind == "jpeg").await?;
                let size = shot.data.len() / 1024;
                ctx.artifacts.add(Artifact {
                    kind: shot.kind.into(),
                    data: shot.data,
                });
                return Ok(format!(
                    "The picture ({size} KB) of {} is shown to the person.",
                    page.state().url
                ));
            }
            "evaluate" => {
                let code = arg_str(args, "function") + &arg_str(args, "expression");
                let v = page.evaluate(&code, element(args).as_deref()).await?;
                return Ok(match v {
                    Value::String(s) => s,
                    Value::Null => "undefined".into(),
                    v => v.to_string(),
                });
            }
            "console" => {
                let only = arg_bool(args, "onlyErrors", false) || arg_str(args, "level") == "error";
                let lines: Vec<String> = page
                    .console()
                    .iter()
                    .filter(|l| !only || l.level == "error")
                    .map(|l| format!("[{}] {} {}", l.level, l.text, l.at).trim_end().into())
                    .collect();
                return Ok(if lines.is_empty() {
                    "The console is empty".into()
                } else {
                    lines.join("\n")
                });
            }
            "requests" => {
                return Ok(table(page, &arg_str(args, "filter"), arg_bool(args, "static", false)));
            }
            "request" => {
                let id = arg_str(args, "reqid");
                let r = page.requests().into_iter().find(|r| r.id == id);
                let r = r.ok_or("Unknown request: list them first")?;
                let body = page.response_body(&id).await.unwrap_or_else(|e| format!("({e})"));
                return Ok(json!({"method": r.method, "url": r.url, "status": r.status, "error": r.error, "requestHeaders": r.request_headers, "requestBody": r.body, "responseHeaders": r.response_headers, "responseBody": body}).to_string());
            }
            "measure" => return Ok(page.measure().await?.to_string()),
            "emulate" => {
                let network = arg_str(args, "networkConditions");
                let scheme = arg_str(args, "colorScheme");
                let some = |s: &str| (!s.is_empty()).then(|| s.to_string());
                page.emulate(some(&network).as_deref(), args["cpuThrottlingRate"].as_f64(), some(&scheme).as_deref()).await?;
                return Ok("Done".into());
            }
            "dialog" => {
                let accept = arg_bool(args, "accept", arg_str(args, "action") != "dismiss");
                let answer = Some(arg_str(args, "promptText")).filter(|t| !t.is_empty());
                page.answer_next(accept, answer);
                return Ok("The next question of the page will receive this answer".into());
            }
            "resize" => {
                let n = |k: &str| arg_u64(args, k).and_then(|n| u32::try_from(n).ok());
                let (Some(w), Some(h)) = (n("width"), n("height")) else {
                    return Err("width and height are required".into());
                };
                page.resize(w, h).await?;
            }
            a => return Err(format!("Unknown action {a}")),
        }
        let mut out = String::new();
        for d in page.take_dialogs() {
            let end = if d.accepted { "accepted" } else { "refused" };
            out += &format!("- The page asked ({}): \"{}\", {end}\n", d.kind, d.message);
        }
        Ok(out + &page.snapshot().await?)
    }
}

#[async_trait::async_trait]
impl Tool for BrowserTool {
    fn name(&self) -> String {
        self.name.into()
    }
    fn description(&self) -> String {
        self.about.into()
    }
    fn schema(&self) -> Value {
        schema(self.action)
    }
    async fn call(&self, args: Value, ctx: &ToolCallContext) -> Result<String, NodeError> {
        let r = tokio::select! {
            r = self.run(&args, ctx) => r,
            _ = ctx.cancel.cancelled() => return Err(NodeError::Aborted),
        };
        r.map(|t| truncate(t, self.env.max_output))
            .map_err(NodeError::Message)
    }
}
