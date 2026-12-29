//! Credentials: the server never returns a secret in clear text.

use crate::auth::denied;
use crate::canvas::inputs::description_html;
use crate::pages::team::ShareDialog;
use crate::ui::{
    Combo, Dialog, Empty, Field, Header, Loader, Opt, Password, Switch, Text, confirm, copy_button,
    icon, loading, s, toasts,
};
use crate::{api, dom};
use leptos::prelude::*;
use serde_json::{Map, Value, json};
use wasm_bindgen::JsCast;

/// Mark that replaces a password inside an address.
const MASK: &str = "••••••";

fn label_of(types: &[Value], name: &str) -> String {
    types
        .iter()
        .find(|t| t["name"] == name)
        .map(|t| s(t, "label"))
        .unwrap_or_else(|| name.to_string())
}

#[component]
pub fn Credentials() -> impl IntoView {
    let t = toasts();
    let search = RwSignal::new(String::new());
    let dialog = RwSignal::new(None::<Option<String>>);
    let share = RwSignal::new(None::<(String, String)>);
    let l = Loader::new(|| "/credentials".into());
    let types = Loader::new(|| "/components-credentials".into());
    let remove = move |r: &Value| {
        let id = s(r, "id");
        confirm().ask(
            "Delete",
            format!("Delete credential {}?", s(r, "name")),
            "Delete",
            move || {
                let id = id.clone();
                api::spawn(async move {
                    match api::delete(&format!("/credentials/{id}")).await {
                        Ok(_) => l.reload(),
                        Err(e) => t.error(e),
                    }
                });
            },
        );
    };
    view! {
        <Header title="Credentials" description="API keys, tokens, and secrets for 3rd party integrations" search=search>
            <button hidden=denied("credentials:create") class="btn primary" on:click=move |_| dialog.set(Some(None))>{icon("plus")}"Add Credential"</button>
        </Header>
        {move || l.state().unwrap_or_else(|| {
            let q = search.get().to_lowercase();
            let names = types.rows();
            let rows: Vec<Value> = l.rows().into_iter().filter(|r| q.is_empty() || s(r, "name").to_lowercase().contains(&q) || s(r, "credentialName").to_lowercase().contains(&q)).collect();
            if rows.is_empty() {
                return view! { <Empty icon_name="lock" text="No Credentials Yet"/> }.into_any();
            }
            view! { <div class="tw"><table><thead><tr><th>"Name"</th><th>"Type"</th><th>"Last Updated"</th><th>"Created"</th><th></th></tr></thead><tbody>
                {rows.into_iter().map(|r| { let (a, b) = (s(&r, "id"), r.clone()); let c = (s(&r, "id"), s(&r, "name")); let shared = r["shared"] == true; view! {
                    <tr><td><div class="row wrap"><b>{s(&r, "name")}</b>{shared.then(|| view! { <span class="chip" title="This credential belongs to another workspace">"Shared"</span> })}</div></td><td>{label_of(&names, &s(&r, "credentialName"))}</td><td>{dom::date(&r["updatedDate"])}</td><td>{dom::date(&r["createdDate"])}</td>
                    <td class="act">{(!shared).then(|| view! { <button hidden=denied("credentials:share") class="ib sm" title="Share" aria-label="Share" on:click=move |_| share.set(Some(c.clone()))>{icon("share")}</button><button hidden=denied("credentials:update") class="ib sm" title="Edit" aria-label="Edit" on:click=move |_| dialog.set(Some(Some(a.clone())))>{icon("edit")}</button><button hidden=denied("credentials:delete") class="ib sm danger" title="Delete" aria-label="Delete" on:click=move |_| remove(&b)>{icon("trash")}</button> })}</td></tr>
                } }).collect_view()}
            </tbody></table></div> }.into_any()
        })}
        {move || share.get().map(|(id, name)| view! { <ShareDialog id=id name=name kind="credential" on_close=move |()| share.set(None)/> })}
        {move || dialog.get().map(|id| view! { <CredentialDialog id=id kinds=vec![] on_close=move |()| dialog.set(None) on_saved=move |_: String| { dialog.set(None); l.reload(); }/> })}
    }
}

fn redirect_url() -> String {
    format!("{}/api/v1/oauth2-credential/callback", dom::origin())
}

/// Creates (`id` absent) or edits a credential. `kinds` limits the types proposed.
#[component]
pub fn CredentialDialog(
    id: Option<String>,
    kinds: Vec<String>,
    #[prop(into)] on_close: Callback<()>,
    #[prop(into)] on_saved: Callback<String>,
) -> impl IntoView {
    let t = toasts();
    let id = StoredValue::new(id);
    let kinds = StoredValue::new(kinds);
    let types = RwSignal::new(None::<Vec<Value>>);
    let (kind, name) = (RwSignal::new(String::new()), RwSignal::new(String::new()));
    let values = RwSignal::new(Map::<String, Value>::new());
    let busy = RwSignal::new(false);
    // State of an OAuth2 credential, and page of the provider while it is open.
    let connected = RwSignal::new(false);
    let page = RwSignal::new(None::<String>);
    let created = StoredValue::new(false);
    let on_close = Callback::new(move |()| {
        // A credential saved by « Authenticate » exists even when the dialog is closed.
        match id.get_value().filter(|_| created.get_value()) {
            Some(id) => on_saved.run(id),
            None => on_close.run(()),
        }
    });
    api::spawn(async move {
        let load = async {
            let all = api::get("/components-credentials")
                .await?
                .as_array()
                .cloned()
                .unwrap_or_default();
            if let Some(id) = id.get_value() {
                let c = api::get(&format!("/credentials/{id}")).await?;
                name.set(s(&c, "name"));
                kind.set(s(&c, "credentialName"));
                values.set(c["plainDataObj"].as_object().cloned().unwrap_or_default());
                connected.set(c["oauth2"]["authorized"] == true);
            } else if let [only] = kinds.get_value().as_slice() {
                kind.set(only.clone());
            }
            types.set(Some(
                all.into_iter()
                    .filter(|x| {
                        kinds.with_value(|k| {
                            k.is_empty() || k.iter().any(|n| x["name"] == n.as_str())
                        })
                    })
                    .collect(),
            ));
            Ok::<_, api::ApiError>(())
        };
        if let Err(e) = load.await {
            t.error(e);
            on_close.run(());
        }
    });
    let options = Signal::derive(move || {
        let mut l = types.with(|x| Opt::list(x.as_deref().unwrap_or(&[])));
        // Descriptions contain links: they are shown once the type is chosen.
        l.iter_mut().for_each(|o| o.description = String::new());
        l
    });
    let current = Memo::new(move |_| {
        types.with(|x| {
            x.as_ref()
                .and_then(|x| x.iter().find(|c| c["name"] == kind.get().as_str()).cloned())
        })
    });
    let body = move || -> Option<Value> {
        let c = current.get_untracked()?;
        let mut data = values.get_untracked();
        for p in c["inputs"].as_array().into_iter().flatten() {
            let k = s(p, "name");
            if !p["default"].is_null() {
                data.entry(k.clone()).or_insert(p["default"].clone());
            }
            if p["optional"] != true
                && p["type"] != "boolean"
                && data.get(&k).is_none_or(|v| v.is_null() || v == "")
            {
                t.error(format!("{} is required", s(p, "label")));
                return None;
            }
        }
        Some(
            json!({"name": name.get_untracked().trim(), "credentialName": kind.get_untracked(), "plainDataObj": data}),
        )
    };
    let store = move |body: Value| async move {
        match id.get_value() {
            Some(id) => api::put(&format!("/credentials/{id}"), body).await,
            None => api::post("/credentials", body).await,
        }
    };
    let authorized = move || {
        if page.try_set(None).is_none() {
            t.ok("OAuth2 authorization completed successfully");
            on_saved.run(id.get_value().unwrap_or_default());
        }
    };
    dom::on_window("message", move |e| {
        let m: &web_sys::MessageEvent = e.unchecked_ref();
        if m.origin() != dom::origin() || page.with_untracked(Option::is_none) {
            return;
        }
        let data = m.data();
        let get = |k: &str| {
            js_sys::Reflect::get(&data, &k.into())
                .ok()
                .and_then(|v| v.as_string())
                .unwrap_or_default()
        };
        match get("type").as_str() {
            "OAUTH2_SUCCESS" if id.get_value() == Some(get("credentialId")) => authorized(),
            "OAUTH2_ERROR" => {
                page.set(None);
                t.error(format!("OAuth2 authorization failed: {}", get("message")));
            }
            _ => {}
        }
    });
    let authenticate = move |_| {
        let Some(body) = body() else { return };
        busy.set(true);
        api::spawn(async move {
            let r = async {
                let saved = store(body).await?;
                let new = s(&saved, "id");
                if id.with_value(Option::is_none) {
                    created.set_value(true);
                    id.set_value(Some(new.clone()));
                }
                let path = format!("/oauth2-credential/authorize/{new}");
                let r = api::post(&path, json!({})).await?;
                Ok::<_, api::ApiError>((new, s(&saved, "updatedDate"), s(&r, "authorizationUrl")))
            }
            .await;
            busy.try_set(false);
            let (id, before, url) = match r {
                Ok(v) => v,
                Err(e) => return t.error(e),
            };
            if page.try_set(Some(url.clone())).is_some() {
                return;
            }
            let _ = dom::window().open_with_url_and_target_and_features(
                &url,
                "_blank",
                "width=600,height=700,scrollbars=yes",
            );
            // The window may be in another browser, or cut from this page by the provider:
            // the state of the credential is then the only sign.
            let waiting = || page.try_get_untracked().flatten().as_ref() == Some(&url);
            while waiting() {
                dom::sleep(2500).await;
                if waiting()
                    && let Ok(c) = api::get(&format!("/credentials/{id}")).await
                    && c["oauth2"]["authorized"] == true
                    && s(&c, "updatedDate") != before
                    && waiting()
                {
                    return authorized();
                }
            }
        });
    };
    let save = move |_| {
        let Some(body) = body() else { return };
        busy.set(true);
        api::spawn(async move {
            let r = store(body).await;
            busy.try_set(false);
            match r {
                Ok(v) => {
                    t.ok("Credential saved");
                    on_saved.run(s(&v, "id"));
                }
                Err(e) => t.error(format!("Failed to save Credential: {e}")),
            }
        });
    };
    let editing = id.with_value(Option::is_some);
    let field = move |p: Value| {
        let k = StoredValue::new(s(&p, "name"));
        let default = StoredValue::new(p["default"].clone());
        let v = Signal::derive(move || {
            values
                .with(|m| k.with_value(|k| m.get(k).cloned()))
                .unwrap_or_else(|| default.get_value())
        });
        let text = Signal::derive(move || {
            v.with(|v| {
                v.as_str().map(str::to_string).unwrap_or_else(|| {
                    if v.is_null() {
                        String::new()
                    } else {
                        v.to_string()
                    }
                })
            })
        });
        let set = move |x: Value| {
            values.update(|m| {
                m.insert(k.get_value(), x);
            })
        };
        let (label, placeholder) = (s(&p, "label"), s(&p, "placeholder"));
        let required = p["optional"] != true;
        match p["type"].as_str().unwrap_or("string") {
            "boolean" => view! { <div class="row between"><span class="lbl">{label.clone()}</span><Switch checked=Signal::derive(move || v.get() == json!(true)) label=label on_change=move |b: bool| set(json!(b))/></div> }.into_any(),
            "password" => view! { <Field label=label required=required><Password value=text placeholder=placeholder on_input=move |x: String| set(json!(x))/></Field> }.into_any(),
            "options" => {
                let o = StoredValue::new(Opt::list(p["options"].as_array().map(Vec::as_slice).unwrap_or(&[])));
                view! { <Field label=label required=required><Combo value=text options=Signal::derive(move || o.get_value()) on_select=move |x: String| set(json!(x))/></Field> }.into_any()
            }
            "url" => {
                // The password of the address is asked to the server only on demand.
                let hidden = move || text.with(|t| t.contains(MASK));
                let reveal = move |_| {
                    let Some(id) = id.get_value() else { return };
                    api::spawn(async move {
                        match api::get(&format!("/credentials/{id}/reveal")).await {
                            Ok(v) => set(k.with_value(|k| v["plainDataObj"][k.as_str()].clone())),
                            Err(e) => t.error(e),
                        }
                    });
                };
                view! { <Field label=label required=required><div class="row"><input class="input" placeholder=placeholder prop:value=move || text.get() on:input=move |e| set(json!(event_target_value(&e)))/>{move || hidden().then(|| view! { <button type="button" class="ib" title="Reveal" aria-label="Reveal" on:click=reveal>{icon("eye")}</button> })}</div></Field> }.into_any()
            }
            _ if p["rows"].is_number() => view! { <Field label=label required=required><textarea class="input" placeholder=placeholder prop:value=move || text.get() on:input=move |e| set(json!(event_target_value(&e)))></textarea></Field> }.into_any(),
            _ => view! { <Field label=label required=required><input class="input" placeholder=placeholder prop:value=move || text.get() on:input=move |e| set(json!(event_target_value(&e)))/></Field> }.into_any(),
        }
    };
    view! {
        <Dialog title=if editing { "Edit Credential" } else { "Add New Credential" } on_close=on_close footer=move || view! { <button class="btn text" on:click=move |_| on_close.run(())>"Cancel"</button><button class="btn primary" disabled=move || busy.get() || current.with(Option::is_none) || name.with(|n| n.trim().is_empty()) on:click=save>{if editing { "Save" } else { "Add" }}</button> }>
            {move || types.with(Option::is_none).then(loading)}
            {(!editing).then(|| view! { <Field label="Type" required=true><Combo value=kind options=options placeholder="Search a service" on_select=move |v: String| { kind.set(v); values.set(Map::new()); }/></Field> })}
            {move || current.get().map(|c| view! {
                {Some(s(&c, "description")).filter(|d| !d.is_empty()).map(|d| view! { <div class="alert info md" inner_html=description_html(&d)></div> })}
                <Field label="Credential Name" required=true><Text value=name placeholder="My key"/></Field>
                {c["inputs"].as_array().cloned().unwrap_or_default().into_iter().map(field).collect_view()}
            })}
            <Show when=move || kind.with(|k| k.contains("OAuth2"))>
                <Field label="OAuth Redirect URL" help="Declare this address at the provider."><div class="row"><input class="input mono" readonly prop:value=redirect_url()/>{copy_button(redirect_url, "Copy")}</div></Field>
                <div class="row between">
                    <span class=move || if connected.get() { "chip ok" } else { "chip" }>{move || if connected.get() { "Connected" } else { "Not connected" }}</span>
                    <button type="button" class="btn outline" disabled=move || busy.get() || name.with(|n| n.trim().is_empty()) on:click=authenticate>{icon("key")}"Authenticate"</button>
                </div>
            </Show>
            {move || page.get().map(|u| view! { <div class="alert info" role="status"><span>"Finish the authorization in the window of the provider. "<a href=u target="_blank" rel="external opener">"Open it again"</a></span></div> })}
        </Dialog>
    }
}
