//! « Embed » and « Share Chatbot »: the widget for other sites, the public page and their appearance.

use super::config::{column, save_with};
use crate::dom;
use crate::look;
use crate::ui::{Field, Switch, Text, copy_button, icon, s};
use leptos::prelude::*;
use serde_json::{Map, Value, json};

const KINDS: [&str; 4] = [
    "Popup Html",
    "Fullpage Html",
    "Popup React",
    "Fullpage React",
];

/// Settings shown as an example; the chat has the look of « Share Chatbot » without them.
const THEME: &str = r##"theme: {
    button: {
        backgroundColor: "#3B81F6",
        right: 20,
        bottom: 20,
        size: 48, // small | medium | large | number
        dragAndDrop: true,
        iconColor: "white",
        customIconSrc: "", // address of a picture
        autoWindowOpen: {
            autoOpen: false,
            openDelay: 2, // seconds
            autoOpenOnMobile: false
        }
    },
    tooltip: {
        showTooltip: true,
        tooltipMessage: "Hi There 👋!",
        tooltipBackgroundColor: "black",
        tooltipTextColor: "white",
        tooltipFontSize: 16
    },
    disclaimer: { // accepted once by each visitor
        title: "Disclaimer",
        message: "By using this chatbot, you agree to our <a href=\"https://example.com/terms\">terms</a>.",
        buttonText: "Start Chatting",
        textColor: "black",
        buttonColor: "#3b82f6",
        buttonTextColor: "white",
        blurredBackgroundColor: "rgba(0, 0, 0, 0.4)",
        backgroundColor: "white"
    },
    customCSS: "", // rules added to the widget
    chatWindow: {
        showTitle: true,
        showAgentMessages: true,
        title: "My assistant",
        titleAvatarSrc: "",
        titleBackgroundColor: "#3B81F6",
        titleTextColor: "#ffffff",
        welcomeMessage: "Hello! How can I help?",
        errorMessage: "Something went wrong. Please try again.",
        backgroundColor: "#ffffff",
        backgroundImage: "",
        height: 700,
        width: 400,
        fontSize: 16,
        starterPrompts: ["What can you do?", "Who are you?"],
        starterPromptFontSize: 15,
        clearChatOnReload: false,
        sourceDocsTitle: "Sources:",
        renderHTML: false,
        botMessage: { backgroundColor: "#f7f8ff", textColor: "#303235", showAvatar: true, avatarSrc: "" },
        userMessage: { backgroundColor: "#3B81F6", textColor: "#ffffff", showAvatar: true, avatarSrc: "" },
        textInput: {
            placeholder: "Type your question",
            backgroundColor: "#ffffff",
            textColor: "#303235",
            sendButtonColor: "#3B81F6",
            maxChars: 500,
            maxCharsWarningMessage: "Please write less than 500 characters.",
            autoFocus: true,
            sendMessageSound: true, // sendSoundLocation: address of a sound
            receiveMessageSound: true // receiveSoundLocation: address of a sound
        },
        feedback: { color: "#303235" },
        dateTimeToggle: { date: true, time: true },
        footer: { textColor: "#303235", text: "Powered by", company: "My company", companyLink: "https://example.com" }
    }
}"##;

const MORE: &str = r#"chatflowConfig: {
    // Values allowed in Configuration > Override Config, for example sessionId or vars
},
observersConfig: {
    observeUserInput: (text) => console.log({ text }),
    observeMessages: (messages) => console.log({ messages }),
    observeLoading: (loading) => console.log({ loading })
},"#;

fn indented(t: &str, by: usize) -> String {
    t.replace('\n', &format!("\n{}", " ".repeat(by)))
}

/// Code to paste in a site.
pub fn embed(kind: usize, host: &str, id: &str, full_config: bool) -> String {
    let full = kind % 2 == 1;
    let call = if full { "initFull" } else { "init" };
    let mut props = format!("chatflowid: \"{id}\",\napiHost: \"{host}\"");
    if full_config {
        // The button, its tooltip and the size only exist around a bubble.
        let theme = match (full, THEME.find("    disclaimer:")) {
            (true, Some(at)) => format!("theme: {{\n{}", &THEME[at..])
                .replace("        height: 700,\n        width: 400,\n", ""),
            _ => THEME.to_string(),
        };
        props = format!("{props},\n{MORE}\n{theme}");
    }
    if kind < 2 {
        let tag = if full {
            "<vibeflow-fullchatbot></vibeflow-fullchatbot>\n"
        } else {
            ""
        };
        return format!(
            "{tag}<script type=\"module\">\n    import Chatbot from \"{host}/web.js\";\n    Chatbot.{call}({{\n        {}\n    }});\n</script>",
            indented(&props, 8)
        );
    }
    let view = if full {
        "<vibeflow-fullchatbot style={{ height: \"100vh\" }} />"
    } else {
        "null"
    };
    format!(
        "import {{ useEffect }} from \"react\";\n\nexport default function Chat() {{\n    useEffect(() => {{\n        let bot;\n        let gone = false;\n        // The server gives the script: there is no package to install.\n        import(/* webpackIgnore: true */ /* @vite-ignore */ \"{host}/web.js\").then((m) => {{\n            if (gone) return;\n            bot = m.default;\n            bot.{call}({{\n                {}\n            }});\n        }});\n        return () => {{\n            gone = true;\n            bot?.destroy();\n        }};\n    }}, []);\n    return {view};\n}}",
        indented(&props, 16)
    )
}

#[component]
pub fn Embed(#[prop(into)] id: String, #[prop(into)] secured: Signal<bool>) -> impl IntoView {
    let kind = RwSignal::new(0usize);
    let all = RwSignal::new(false);
    let text = Memo::new(move |_| embed(kind.get(), &dom::origin(), &id, all.get()));
    view! {
        <div class="tabs" style="margin:0" role="tablist">
            {KINDS.into_iter().enumerate().map(|(i, l)| view! { <button role="tab" aria-selected=move || (kind.get() == i).to_string() class:on=move || kind.get() == i on:click=move |_| kind.set(i)>{l}</button> }).collect_view()}
        </div>
        {move || secured.get().then(|| view! { <div class="alert small">"An API key protects this agentflow. The widget would show it to every visitor, so it does not use it: choose « No Authorization » above, and list your sites in Configuration > Allowed Domains."</div> })}
        <p class="small muted">{move || if kind.get().is_multiple_of(2) { "Paste this code anywhere in the <body> of your page. The bubble appears at the bottom right." } else { "Paste this code where the chat must be. It fills its parent element; directly in the <body>, it fills the page." }}</p>
        <div style="position:relative"><pre class="json">{move || text.get()}</pre><span style="position:absolute;right:8px;top:8px">{copy_button(move || text.get_untracked(), "Copy code")}</span></div>
        <label class="chk"><input type="checkbox" prop:checked=move || all.get() on:change=move |e| all.set(event_target_checked(&e))/>"Show Embed Chat Config"</label>
    }
}

/// Colour that can stay empty: the chat then has the colours of VibeFlow.
#[component]
fn Colour(label: &'static str, value: RwSignal<String>) -> impl IntoView {
    let known = move || look::colour(&json!(value.get())).map(str::to_string);
    let bad = move || !value.with(|v| v.trim().is_empty()) && known().is_none();
    // The browser only accepts the long notation here.
    let shown = move || {
        known()
            .filter(|c| c.len() == 7 && c.starts_with('#'))
            .unwrap_or_else(|| "#808080".into())
    };
    view! {
        <Field label=label><span class="colour">
            <input type="color" aria-label=format!("{label}: choose") prop:value=shown on:input=move |e| value.set(event_target_value(&e))/>
            <Text value=value placeholder="Default"/>
        </span></Field>
        {move || bad().then(|| view! { <span class="err small" role="alert">"This is not a colour, for example #3B81F6."</span> })}
    }
}

/// Fields of the form: `(path in chatbotConfig, label)`.
const TEXTS: [&str; 19] = [
    "title",
    "titleAvatarSrc",
    "titleBackgroundColor",
    "titleTextColor",
    "welcomeMessage",
    "errorMessage",
    "backgroundColor",
    "fontSize",
    "poweredByTextColor",
    "botMessage.backgroundColor",
    "botMessage.textColor",
    "botMessage.avatarSrc",
    "userMessage.backgroundColor",
    "userMessage.textColor",
    "userMessage.avatarSrc",
    "textInput.backgroundColor",
    "textInput.textColor",
    "textInput.placeholder",
    "textInput.sendButtonColor",
];

/// Switches, with their value when nothing is saved.
const FLAGS: [(&str, bool); 5] = [
    ("showAgentMessages", true),
    ("renderHTML", false),
    ("generateNewSession", false),
    ("botMessage.showAvatar", true),
    ("userMessage.showAvatar", false),
];

fn at<'a>(c: &'a Value, path: &str) -> &'a Value {
    path.split('.').fold(c, |v, k| &v[k])
}

/// Saved settings with those of the form; what the form does not know is kept.
fn edited(saved: Value, form: Vec<(&str, Value)>) -> Value {
    let mut c = saved;
    for (path, v) in form {
        let (mut m, mut path) = (Map::new(), path);
        if let Some((group, k)) = path.split_once('.') {
            m.insert(k.into(), v);
            let v = Value::Object(m);
            path = group;
            look::merge(&mut c, &json!({path: v}));
        } else {
            look::merge(&mut c, &json!({path: v}));
        }
    }
    c
}

/// Public page of the chatbot, and its appearance.
#[component]
pub fn Share(row: RwSignal<Value>, locked: bool) -> impl IntoView {
    let id = row.with_untracked(|r| s(r, "id"));
    let link = StoredValue::new(format!("{}/chatbot/{id}", dom::origin()));
    let public = Memo::new(move |_| row.with(|r| r["isPublic"] == true));
    let saved = row.with_untracked(|r| column(r, "chatbotConfig"));
    let texts = TEXTS.map(|k| {
        let v = at(&saved, k);
        RwSignal::new(v.as_str().map(str::to_string).unwrap_or_else(|| {
            if v.is_number() {
                v.to_string()
            } else {
                String::new()
            }
        }))
    });
    let flags = FLAGS.map(|(k, d)| RwSignal::new(at(&saved, k).as_bool().unwrap_or(d)));
    let text = move |k: &str| texts[TEXTS.iter().position(|x| *x == k).unwrap_or(0)];
    let flag = move |k: &str| flags[FLAGS.iter().position(|x| x.0 == k).unwrap_or(0)];
    let wrong = Memo::new(move |_| {
        TEXTS.iter().zip(texts).any(|(k, v)| {
            let v = json!(v.get());
            let empty = look::text(&v).is_none();
            !empty
                && match *k {
                    "fontSize" => look::pixels(&v).is_none(),
                    k if k.ends_with("Color") => look::colour(&v).is_none(),
                    k if k.ends_with("Src") => look::address(&v).is_none(),
                    _ => false,
                }
        })
    });
    let save = move |_| {
        let mut form: Vec<(&str, Value)> = vec![];
        for (k, v) in TEXTS.iter().zip(texts) {
            let v = v.get_untracked().trim().to_string();
            let number = if *k == "fontSize" {
                v.parse::<f64>().ok()
            } else {
                None
            };
            form.push((*k, number.map(|n| json!(n)).unwrap_or_else(|| json!(v))));
        }
        for ((k, _), v) in FLAGS.iter().zip(flags) {
            form.push((*k, json!(v.get_untracked())));
        }
        save_with(
            row,
            "Chatbot Configuration",
            move |fresh| json!({"chatbotConfig": edited(column(fresh, "chatbotConfig"), form).to_string()}),
        );
    };
    let line = move |k: &'static str, label: &'static str, hint: &'static str| view! { <Field label=label><Text value=text(k) placeholder=hint/></Field> };
    let colour =
        move |k: &'static str, label: &'static str| view! { <Colour label=label value=text(k)/> };
    let on = move |k: &'static str, label: &'static str| {
        let v = flag(k);
        view! { <div class="row between"><span>{label}</span><Switch checked=v label=label on_change=move |x| v.set(x)/></div> }
    };
    let group = |title: &'static str| view! { <h4 style="margin:10px 0 0">{title}</h4> };
    view! {
        <div class="row between"><span><b>"Make Public"</b><br/><span class="small muted">"Anyone who has the link can chat with this agentflow, without an account."</span></span><Switch checked=public disabled=Signal::derive(move || locked) label="Make Public" on_change=move |v: bool| save_with(row, "Chatbot Configuration", move |_| json!({"isPublic": v}))/></div>
        {move || public.get().then(|| view! { <div class="row"><input class="input mono" readonly aria-label="Link" prop:value=link.get_value()/>{copy_button(move || link.get_value(), "Copy link")}<a class="ib" target="_blank" aria-label="Open" title="Open" href=link.get_value()>{icon("expand")}</a></div> })}
        <p class="small muted">"The page and the widget have this look. An empty field keeps the one of VibeFlow."</p>
        {group("Title Settings")}
        {line("title", "Title", "Name of the agentflow")}
        {line("titleAvatarSrc", "Title Avatar Link", "https://")}
        {colour("titleBackgroundColor", "Title Background Color")}
        {colour("titleTextColor", "Title TextColor")}
        {group("General Settings")}
        {line("welcomeMessage", "Welcome Message", "Hi there! How can I help?")}
        {line("errorMessage", "Error Message", "The reason of the error")}
        {colour("backgroundColor", "Background Color")}
        {line("fontSize", "Font Size", "14")}
        {colour("poweredByTextColor", "PoweredBy TextColor")}
        {on("showAgentMessages", "Show agent reasonings when using Agentflow")}
        {on("renderHTML", "Render HTML on the chat")}
        {on("generateNewSession", "Start new session when chatbot link is opened or refreshed")}
        {group("Bot Message")}
        {colour("botMessage.backgroundColor", "Background Color")}
        {colour("botMessage.textColor", "Text Color")}
        {line("botMessage.avatarSrc", "Avatar Link", "https://")}
        {on("botMessage.showAvatar", "Show Avatar")}
        {group("User Message")}
        {colour("userMessage.backgroundColor", "Background Color")}
        {colour("userMessage.textColor", "Text Color")}
        {line("userMessage.avatarSrc", "Avatar Link", "https://")}
        {on("userMessage.showAvatar", "Show Avatar")}
        {group("Text Input")}
        {colour("textInput.backgroundColor", "Background Color")}
        {colour("textInput.textColor", "Text Color")}
        {line("textInput.placeholder", "TextInput Placeholder", "Type your question…")}
        {colour("textInput.sendButtonColor", "TextInput Send Button Color")}
        {move || wrong.get().then(|| view! { <div class="alert small" role="alert">"A colour, a link (https://) or the font size is not valid."</div> })}
        <div class="row end"><button class="btn primary" disabled=move || locked || wrong.get() on:click=save>"Save Changes"</button></div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_code_can_be_pasted() {
        let html = embed(0, "https://ai.example", "42", false);
        assert_eq!(
            html,
            "<script type=\"module\">\n    import Chatbot from \"https://ai.example/web.js\";\n    Chatbot.init({\n        chatflowid: \"42\",\n        apiHost: \"https://ai.example\"\n    });\n</script>"
        );
        let full = embed(1, "h", "42", true);
        assert!(full.starts_with("<vibeflow-fullchatbot>") && full.contains("initFull("));
        assert!(
            !full.contains("tooltip")
                && !full.contains("height: 700")
                && full.contains("disclaimer")
        );
        for k in 0..4 {
            let t = embed(k, "h", "42", true);
            for (a, b) in [('{', '}'), ('(', ')'), ('[', ']')] {
                assert_eq!(t.matches(a).count(), t.matches(b).count(), "{k} {a}");
            }
        }
        assert!(embed(2, "h", "42", false).contains("bot?.destroy()"));
    }

    #[test]
    fn the_form_keeps_the_other_settings() {
        let saved = json!({"leads": {"status": true}, "title": "a", "textInput": {"maxChars": 9, "textColor": "red"}});
        let c = edited(
            saved,
            vec![
                ("title", json!("")),
                ("textInput.textColor", json!("#fff")),
                ("botMessage.showAvatar", json!(false)),
            ],
        );
        assert_eq!(
            c,
            json!({"leads": {"status": true}, "title": "", "textInput": {"maxChars": 9, "textColor": "#fff"}, "botMessage": {"showAvatar": false}})
        );
    }
}
