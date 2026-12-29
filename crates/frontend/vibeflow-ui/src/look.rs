//! Appearance of a public chat: what is saved with the agentflow (« Share Chatbot »), completed by the page
//! that shows the widget (`theme.chatWindow`).

use serde_json::Value;

/// Puts `over` on `base`. Objects are merged, and an empty value does not hide another one.
pub fn merge(base: &mut Value, over: &Value) {
    match (base, over) {
        (Value::Object(b), Value::Object(o)) => {
            for (k, v) in o {
                merge(b.entry(k.clone()).or_insert(Value::Null), v);
            }
        }
        (_, Value::Null) => {}
        (b, v) => *b = v.clone(),
    }
}

/// Text of a setting, when it has one.
pub fn text(v: &Value) -> Option<String> {
    v.as_str()
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_string)
}

/// Colour that can be written in a style. These values reach the visitors: an address, or a second property,
/// is not a colour.
pub fn colour(v: &Value) -> Option<&str> {
    let t = v.as_str()?.trim();
    let known = |f: &str| {
        [
            "rgb", "rgba", "hsl", "hsla", "hwb", "lab", "lch", "oklab", "oklch",
        ]
        .contains(&f)
    };
    let plain = |t: &str| {
        !t.is_empty()
            && t.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"#.,%/ -+".contains(&b))
    };
    let ok = match t.split_once('(') {
        Some((f, rest)) => {
            known(&f.to_ascii_lowercase()) && rest.strip_suffix(')').is_some_and(plain)
        }
        None => t
            .bytes()
            .enumerate()
            .all(|(i, b)| b.is_ascii_alphanumeric() || (i == 0 && b == b'#')),
    };
    (ok && !t.is_empty() && t.len() <= 80).then_some(t)
}

/// Whether dark text can be read on this colour; `None` when the notation is not understood.
fn is_light(c: &str) -> Option<bool> {
    let c = c.to_ascii_lowercase();
    let [r, g, b] = if let Some(h) = c.strip_prefix('#') {
        let h: String = if h.len() < 6 {
            h.chars().flat_map(|c| [c, c]).collect()
        } else {
            h.into()
        };
        let at = |i: usize| u8::from_str_radix(h.get(i..i + 2)?, 16).ok().map(f64::from);
        [at(0)?, at(2)?, at(4)?]
    } else if let Some(l) = c.strip_prefix("rgb") {
        let l = l.trim_start_matches('a').trim_matches(['(', ')']);
        let mut n = l
            .split([',', ' ', '/'])
            .filter(|p| !p.is_empty())
            .map(|p| p.parse::<f64>().ok());
        [n.next()??, n.next()??, n.next()??]
    } else {
        match c.as_str() {
            "white" => [255.0; 3],
            "black" => [0.0; 3],
            _ => return None,
        }
    };
    Some(0.299 * r + 0.587 * g + 0.114 * b > 140.0)
}

/// Light or dark, from the background; nothing without one.
pub fn theme(look: &Value) -> Option<&'static str> {
    let light = colour(&look["backgroundColor"]).and_then(is_light)?;
    Some(if light { "light" } else { "dark" })
}

/// Number of pixels, given as a number or as a text.
pub fn pixels(v: &Value) -> Option<f64> {
    let n = v
        .as_f64()
        .or_else(|| v.as_str()?.trim().trim_end_matches("px").parse().ok())?;
    (n > 0.0 && n <= 4000.0).then_some(n)
}

/// Address of a picture or of a sound: nothing that runs.
pub fn address(v: &Value) -> Option<String> {
    let t = text(v)?;
    let l = t.to_ascii_lowercase();
    let ok = ["https://", "http://", "data:image/", "data:audio/", "/"]
        .iter()
        .any(|p| l.starts_with(p));
    (ok && !t.contains(['"', '\\', '\n', '<', '>'])).then_some(t)
}

/// Variables read by the rules of `.look` in `style.css`.
pub fn style(look: &Value) -> String {
    let mut out = String::new();
    let mut put = |name: &str, v: Option<String>| {
        if let Some(v) = v {
            out.push_str(&format!("--lk-{name}:{v};"));
        }
    };
    let footer = &look["footer"]["textColor"];
    for (name, v) in [
        ("bg", &look["backgroundColor"]),
        ("title-bg", &look["titleBackgroundColor"]),
        ("title", &look["titleTextColor"]),
        ("bot-bg", &look["botMessage"]["backgroundColor"]),
        ("bot", &look["botMessage"]["textColor"]),
        ("user-bg", &look["userMessage"]["backgroundColor"]),
        ("user", &look["userMessage"]["textColor"]),
        ("input-bg", &look["textInput"]["backgroundColor"]),
        ("input", &look["textInput"]["textColor"]),
        ("send", &look["textInput"]["sendButtonColor"]),
        ("rate", &look["feedback"]["color"]),
        (
            "by",
            if footer.is_string() {
                footer
            } else {
                &look["poweredByTextColor"]
            },
        ),
    ] {
        put(name, colour(v).map(str::to_string));
    }
    let send = colour(&look["textInput"]["sendButtonColor"]);
    put(
        "send-bg",
        send.map(|c| format!("color-mix(in srgb,{c} 14%,transparent)")),
    );
    for (name, k) in [("size", "fontSize"), ("starter", "starterPromptFontSize")] {
        put(name, pixels(&look[k]).map(|n| format!("{n}px")));
    }
    put(
        "image",
        address(&look["backgroundImage"]).map(|a| format!("url(\"{a}\")")),
    );
    out
}

/// Short sound (WAV, 8 bits): it goes up when a message leaves, and down when one arrives.
pub fn chime(leaving: bool) -> Vec<u8> {
    const RATE: u32 = 11_025;
    let count = RATE / 6;
    let (from, to) = if leaving {
        (520.0, 780.0)
    } else {
        (780.0, 590.0)
    };
    let mut phase = 0.0f64;
    let samples = (0..count).map(|i| {
        let t = f64::from(i) / f64::from(count);
        phase += std::f64::consts::TAU * (from + (to - from) * t) / f64::from(RATE);
        let volume = 46.0 * (1.0 - t) * (t * 30.0).min(1.0);
        (128.0 + phase.sin() * volume) as u8
    });
    let mut w = b"RIFF".to_vec();
    w.extend((36 + count).to_le_bytes());
    w.extend(b"WAVEfmt ");
    w.extend(16u32.to_le_bytes());
    // PCM, one channel.
    w.extend([1, 0, 1, 0]);
    w.extend(RATE.to_le_bytes());
    w.extend(RATE.to_le_bytes());
    w.extend([1, 0, 8, 0]);
    w.extend(b"data");
    w.extend(count.to_le_bytes());
    w.extend(samples);
    w
}

/// Style sheet of the application for the inside of a shadow tree: the page around it must not change the
/// sizes, and `:root` is not there.
pub fn isolated(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(i) = rest.find("rem") {
        let (before, after) = (&rest[..i], &rest[i + 3..]);
        let n = before
            .trim_end_matches(|c: char| c.is_ascii_digit() || c == '.')
            .len();
        match before[n..].parse::<f64>() {
            Ok(v) => out.push_str(&format!("{}{}px", &before[..n], v * 16.0)),
            Err(_) => out.push_str(&rest[..i + 3]),
        }
        rest = after;
    }
    out.push_str(rest);
    out.replace(":root", ":host")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_page_completes_what_is_saved() {
        let mut l =
            json!({"title": "Shop", "botMessage": {"textColor": "#111", "showAvatar": false}});
        merge(
            &mut l,
            &json!({"title": null, "fontSize": 18, "botMessage": {"textColor": "red"}}),
        );
        assert_eq!(
            l,
            json!({"title": "Shop", "botMessage": {"textColor": "red", "showAvatar": false}, "fontSize": 18})
        );
    }

    #[test]
    fn a_colour_is_never_something_else() {
        for ok in [
            "#fff",
            "#3B81F6",
            "white",
            "rgba(0, 0, 0, .4)",
            "hsl(210 50% 40% / 80%)",
        ] {
            assert_eq!(colour(&json!(ok)), Some(ok));
        }
        for bad in [
            "",
            "red;color:blue",
            "url(https://a.b/x)",
            "var(--x)",
            "rgb(1,2,3);x",
            "#fff}",
            "a b",
            "rgb(url(x))",
        ] {
            assert_eq!(colour(&json!(bad)), None, "{bad}");
        }
        assert_eq!(address(&json!("javascript:alert(1)")), None);
        assert_eq!(address(&json!("https://a.b/x\");color:red")), None);
        let s = style(
            &json!({"backgroundColor": "#fff", "fontSize": "18", "titleTextColor": "x;y", "backgroundImage": "https://a.b/c.png"}),
        );
        assert_eq!(
            s,
            "--lk-bg:#fff;--lk-size:18px;--lk-image:url(\"https://a.b/c.png\");"
        );
    }

    #[test]
    fn the_text_follows_the_background() {
        for (c, t) in [
            ("#ffffff", Some("light")),
            ("#000", Some("dark")),
            ("rgb(20, 20, 30)", Some("dark")),
            ("white", Some("light")),
            ("teal", None),
        ] {
            assert_eq!(theme(&json!({"backgroundColor": c})), t, "{c}");
        }
        assert_eq!(theme(&json!({})), None);
    }

    #[test]
    fn the_style_sheet_does_not_depend_on_the_page() {
        assert_eq!(
            isolated(":root{--a:1}.remove{font:400 .875rem/1.45 x;margin:1rem}"),
            ":host{--a:1}.remove{font:400 14px/1.45 x;margin:16px}"
        );
        let all = isolated(include_str!("../style.css"));
        assert!(!all.contains("rem;") && !all.contains("rem/") && !all.contains(":root"));
    }

    #[test]
    fn the_sounds_are_wave_files() {
        let w = chime(true);
        assert_eq!(&w[..4], b"RIFF");
        assert_eq!(
            u32::from_le_bytes(w[4..8].try_into().unwrap()) as usize,
            w.len() - 8
        );
        assert_eq!(
            u32::from_le_bytes(w[40..44].try_into().unwrap()) as usize,
            w.len() - 44
        );
    }
}
