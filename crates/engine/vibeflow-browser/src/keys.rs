//! Keys as the protocol describes them.

use serde_json::{Value, json};

/// `(key, code, virtual key, text)`
fn describe(name: &str) -> Option<(String, String, u32, String)> {
    let named: Option<(&str, u32, &str)> = match name {
        "Enter" => Some(("Enter", 13, "\r")),
        "Tab" => Some(("Tab", 9, "")),
        "Escape" => Some(("Escape", 27, "")),
        "Backspace" => Some(("Backspace", 8, "")),
        "Delete" => Some(("Delete", 46, "")),
        "Insert" => Some(("Insert", 45, "")),
        "Home" => Some(("Home", 36, "")),
        "End" => Some(("End", 35, "")),
        "PageUp" => Some(("PageUp", 33, "")),
        "PageDown" => Some(("PageDown", 34, "")),
        "ArrowLeft" => Some(("ArrowLeft", 37, "")),
        "ArrowUp" => Some(("ArrowUp", 38, "")),
        "ArrowRight" => Some(("ArrowRight", 39, "")),
        "ArrowDown" => Some(("ArrowDown", 40, "")),
        "Shift" => Some(("ShiftLeft", 16, "")),
        "Control" => Some(("ControlLeft", 17, "")),
        "Alt" => Some(("AltLeft", 18, "")),
        "Meta" => Some(("MetaLeft", 91, "")),
        "Space" | " " => {
            return Some((" ".into(), "Space".into(), 32, " ".into()));
        }
        _ => None,
    };
    if let Some((code, n, text)) = named {
        return Some((name.into(), code.into(), n, text.into()));
    }
    if let Some(n) = name.strip_prefix('F').and_then(|n| n.parse::<u32>().ok())
        && (1..=12).contains(&n)
    {
        return Some((name.into(), name.into(), 111 + n, String::new()));
    }
    let mut chars = name.chars();
    let (c, None) = (chars.next()?, chars.next()) else {
        return None;
    };
    let up = c.to_ascii_uppercase();
    let (code, n) = match up {
        'A'..='Z' => (format!("Key{up}"), up as u32),
        '0'..='9' => (format!("Digit{up}"), up as u32),
        _ => (String::new(), 0),
    };
    Some((c.to_string(), code, n, c.to_string()))
}

/// Alt 1, Ctrl 2, Meta 4, Shift 8.
fn modifier(name: &str) -> Option<u32> {
    Some(match name {
        "Alt" => 1,
        "Control" | "Ctrl" => 2,
        "ControlOrMeta" => {
            if cfg!(target_os = "macos") {
                4
            } else {
                2
            }
        }
        "Meta" | "Cmd" | "Command" => 4,
        "Shift" => 8,
        _ => return None,
    })
}

/// Events of `Control+Shift+a`, `Enter`, `é`…
pub fn press(combination: &str) -> Result<Vec<Value>, String> {
    // The key `+` is itself the separator.
    let (front, last) = match combination {
        "+" => ("", "+"),
        c if c.ends_with("++") => (&c[..c.len() - 2], "+"),
        c => c.rsplit_once('+').unwrap_or(("", c)),
    };
    let mut held = 0;
    for m in front.split('+').filter(|m| !m.is_empty()) {
        held |= modifier(m).ok_or_else(|| format!("Unknown modifier key: {m}"))?;
    }
    events(last, held).ok_or_else(|| format!("Unknown key: {combination}"))
}

pub fn events(key: &str, held: u32) -> Option<Vec<Value>> {
    let (key, code, n, text) = describe(key)?;
    // With Ctrl, Alt or Meta, the key is a command and writes nothing.
    let text = if held & 7 != 0 { String::new() } else { text };
    let mut down = json!({"type": if text.is_empty() { "rawKeyDown" } else { "keyDown" }, "key": key, "code": code, "windowsVirtualKeyCode": n, "nativeVirtualKeyCode": n, "modifiers": held});
    if !text.is_empty() {
        down["text"] = json!(text);
    }
    // Without a window, the browser has no menu that would turn the keys into these commands.
    let command = match (held & 6 != 0, code.as_str()) {
        (true, "KeyA") => "selectAll",
        (true, "KeyC") => "copy",
        (true, "KeyX") => "cut",
        (true, "KeyV") => "paste",
        (true, "KeyZ") if held & 8 != 0 => "redo",
        (true, "KeyZ") => "undo",
        (true, "KeyY") => "redo",
        _ => "",
    };
    if !command.is_empty() {
        down["commands"] = json!([command]);
    }
    let up = json!({"type": "keyUp", "key": key, "code": code, "windowsVirtualKeyCode": n, "nativeVirtualKeyCode": n, "modifiers": held});
    Some(vec![down, up])
}
