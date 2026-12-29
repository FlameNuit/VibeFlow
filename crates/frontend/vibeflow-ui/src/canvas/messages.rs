//! « View Messages » and « View Leads » of a saved agentflow.

use crate::auth::denied;
use crate::chat::PastMessage;
use crate::ui::{Dialog, Empty, Field, Loader, Pager, confirm, icon, s, toasts};
use crate::{api, dom};
use leptos::prelude::*;
use serde_json::{Value, json};
use wasm_bindgen::JsValue;

const PAGE: usize = 10;

/// `chatType`, name shown, chosen at the opening.
const SOURCES: &[(&str, &str, bool)] = &[
    ("INTERNAL", "UI", true),
    ("EXTERNAL", "API/Embed", true),
    ("CHATBOT", "ChatBot", true),
    ("MCP", "MCP", true),
    ("SCHEDULED", "Scheduled", true),
    ("WEBHOOK", "Webhook", true),
    ("EVALUATION", "Evaluations", false),
];
const RATINGS: &[(&str, &str, &str)] = &[
    ("THUMBS_UP", "Positive", "thumbup"),
    ("THUMBS_DOWN", "Negative", "thumbdown"),
];

fn source(kind: &str) -> &str {
    SOURCES
        .iter()
        .find(|x| x.0 == kind)
        .map_or("Unknown", |x| x.1)
}

/// Local day (`2026-12-23`) some days ago.
fn day(ago: f64) -> String {
    let d = js_sys::Date::new_0();
    let d = js_sys::Date::new(&JsValue::from_f64(d.get_time() - ago * 86_400_000.0));
    let (y, m, day) = (d.get_full_year(), d.get_month() + 1, d.get_date());
    format!("{y:04}-{m:02}-{day:02}")
}

/// Moment of a local day, as the server keeps the dates.
fn moment(day: &str, time: &str) -> Option<String> {
    let d = js_sys::Date::new(&JsValue::from_str(&format!("{day}T{time}")));
    (!d.get_time().is_nan())
        .then(|| d.to_iso_string().as_string())
        .flatten()
}

/// Conversations of a page of messages, which come the last one first.
fn conversations(rows: Vec<Value>) -> Vec<Vec<Value>> {
    let mut out: Vec<Vec<Value>> = vec![];
    for r in rows {
        match out.iter_mut().find(|c| c[0]["sessionId"] == r["sessionId"]) {
            Some(c) => c.push(r),
            None => out.push(vec![r]),
        }
    }
    out
}

#[component]
pub fn MessagesDialog(flow: String, #[prop(into)] on_close: Callback<()>) -> impl IntoView {
    let t = toasts();
    let id = StoredValue::new(flow);
    let (from, to) = (RwSignal::new(day(30.0)), RwSignal::new(day(0.0)));
    let sources = RwSignal::new(
        (SOURCES.iter().filter(|x| x.2))
            .map(|x| x.0)
            .collect::<Vec<_>>(),
    );
    let ratings = RwSignal::new(Vec::<&'static str>::new());
    // Body of the export, and query of the other requests.
    let filters = Memo::new(move |_| {
        json!({
            "chatflowId": id.get_value(), "chatType": sources.get(), "feedbackType": ratings.get(),
            "startDate": moment(&from.get(), "00:00:00"), "endDate": moment(&to.get(), "23:59:59.999"),
        })
    });
    let query = Memo::new(move |_| {
        let f = filters.get();
        let mut q = format!("chatType={}", api::enc(&f["chatType"].to_string()));
        if f["feedbackType"].as_array().is_some_and(|l| !l.is_empty()) {
            q += &format!("&feedbackType={}", api::enc(&f["feedbackType"].to_string()));
        }
        for k in ["startDate", "endDate"] {
            if let Some(d) = f[k].as_str() {
                q += &format!("&{k}={}", api::enc(d));
            }
        }
        q
    });
    let page = RwSignal::new(1usize);
    Effect::new(move |_| {
        query.track();
        page.set(1);
    });
    let list = Loader::new(move || {
        let (id, page) = (id.get_value(), page.get());
        format!(
            "/chatmessage/{id}?{}&order=DESC&page={page}&limit={PAGE}",
            query.get()
        )
    });
    let stats = Loader::new(move || format!("/stats/{}?{}", id.get_value(), query.get()));
    let number = move |k: &'static str| {
        let d = stats.data;
        d.with(|d| d.as_ref().and_then(|d| d[k].as_u64()))
            .unwrap_or(0)
    };
    let shown = Memo::new(move |_| conversations(list.rows()));
    let selected = RwSignal::new(None::<String>);
    Effect::new(move |_| {
        let l = shown.get();
        let known =
            selected.with_untracked(|x| l.iter().any(|c| Some(s(&c[0], "sessionId")) == *x));
        if !known {
            selected.set(l.first().map(|c| s(&c[0], "sessionId")));
        }
    });
    let reload = move || {
        list.reload();
        stats.reload();
    };
    let remove = move |q: String| {
        api::spawn(async move {
            match api::delete(&format!("/chatmessage/{}?{q}", id.get_value())).await {
                Ok(_) => {
                    t.ok("Successfully deleted messages");
                    selected.try_set(None);
                    page.try_set(1);
                    reload();
                }
                Err(e) => t.error(e),
            }
        });
    };
    let clear = Callback::new(move |session: String| {
        confirm().ask(
            "Clear Message",
            "Delete every message of this session, with its feedback and its files? This action cannot be undone.",
            "Delete",
            move || remove(format!("sessionId={}&chatType={}", api::enc(&session), every_type())),
        );
    });
    let remove_all = move |_| {
        let (n, q) = (number("totalMessages"), query.get_untracked());
        confirm().ask(
            "Delete Messages",
            format!("Delete the {n} messages chosen by these filters, with their feedback and their files? This action cannot be undone."),
            "Delete",
            move || remove(q.clone()),
        );
    };
    let exporting = RwSignal::new(false);
    let export = move |_| {
        exporting.set(true);
        api::spawn(async move {
            let r = api::post("/export-import/chatflow-messages", filters.get_untracked()).await;
            exporting.try_set(false);
            match r {
                Ok(v) => {
                    dom::download_json(&format!("{}-Message.json", id.get_value()), &v);
                    t.ok("Messages exported successfully");
                }
                Err(e) => t.error(format!("Failed to export messages: {e}")),
            }
        });
    };
    let flip = |l: RwSignal<Vec<&'static str>>, k: &'static str, least: usize| {
        l.update(|l| {
            if !l.contains(&k) {
                l.push(k);
            } else if l.len() > least {
                l.retain(|x| *x != k);
            }
        })
    };
    let none = move || number("totalMessages") == 0;
    let share = move || match number("totalFeedback") {
        0 => "0%".to_string(),
        n => format!(
            "{:.0}%",
            number("positiveFeedback") as f64 * 100.0 / n as f64
        ),
    };
    let card = |title: &'static str, value: Signal<String>| {
        view! { <div class="arr stat"><span class="small muted">{title}</span><b>{move || value.get()}</b></div> }
    };
    let count = move |k: &'static str| Signal::derive(move || number(k).to_string());
    let session = move |c: &Vec<Value>| {
        let (last, key) = (c[0].clone(), StoredValue::new(s(&c[0], "sessionId")));
        let asked = c.iter().rev().find(|m| m["role"] == "userMessage");
        let asked = asked.map(|m| s(m, "content")).filter(|q| !q.is_empty());
        let who = c.iter().map(|m| s(m, "leadEmail")).find(|e| !e.is_empty());
        let n = c.len();
        view! {
            <button class="opt" class:on=move || key.with_value(|k| selected.with(|x| x.as_ref() == Some(k))) on:click=move |_| selected.set(Some(key.get_value()))>
                <span class="grow" style="min-width:0">
                    <b class="ellipsis" style="display:block">{asked.unwrap_or_else(|| "No question".into())}</b>
                    <span class="small muted ellipsis" style="display:block">{dom::date(&last["createdDate"])}{who.map(|w| format!(" · {w}"))}</span>
                    <span class="row wrap" style="gap:5px;margin-top:3px"><span class="chip">{source(&s(&last, "chatType")).to_string()}</span><span class="small muted">{format!("{n} message{}", if n > 1 { "s" } else { "" })}</span></span>
                </span>
            </button>
        }
    };
    view! {
        <Dialog title="View Messages" size="full" on_close=on_close>
            <div class="row wrap" style="align-items:flex-end;gap:14px">
                <Field label="From Date"><input class="input" type="date" max=move || to.get() prop:value=move || from.get() on:change=move |e| from.set(event_target_value(&e))/></Field>
                <Field label="To Date"><input class="input" type="date" min=move || from.get() prop:value=move || to.get() on:change=move |e| to.set(event_target_value(&e))/></Field>
                <div class="field"><span class="lbl">"Source"</span><div class="row wrap" role="group" aria-label="Source">{SOURCES.iter().map(|&(k, label, _)| view! { <button class="chip pick" class:off=move || sources.with(|l| !l.contains(&k)) aria-pressed=move || sources.with(|l| l.contains(&k)).to_string() on:click=move |_| flip(sources, k, 1)>{label}</button> }).collect_view()}</div></div>
                <div class="field"><span class="lbl">"Feedback"</span><div class="row wrap" role="group" aria-label="Feedback">{RATINGS.iter().map(|&(k, label, ic)| view! { <button class="chip pick" class:off=move || ratings.with(|l| !l.contains(&k)) aria-pressed=move || ratings.with(|l| l.contains(&k)).to_string() on:click=move |_| flip(ratings, k, 0)>{icon(ic)}{label}</button> }).collect_view()}</div></div>
                <span class="grow"></span>
                <button class="btn outline" hidden=denied("workspace:export") disabled=move || none() || exporting.get() on:click=export>{icon("download")}"Export to JSON"</button>
                <button class="ib danger" hidden=denied("agentflows:create,agentflows:update") title="Delete Messages" aria-label="Delete Messages" disabled=none on:click=remove_all>{icon("trash")}</button>
            </div>
            {move || stats.error.get().map(|e| view! { <div class="alert bad">{e}</div> })}
            <div class="stats">
                {card("Total Sessions", count("totalSessions"))}{card("Total Messages", count("totalMessages"))}{card("Total Feedback Received", count("totalFeedback"))}{card("Positive Feedback", Signal::derive(share))}
            </div>
            {move || list.state().unwrap_or_else(|| {
                if shown.with(Vec::is_empty) {
                    return view! { <Empty icon_name="chat" text="No Messages"/> }.into_any();
                }
                view! {
                    <div class="sections talk">
                        <nav aria-label="Sessions">
                            {move || shown.with(|l| l.iter().map(session).collect_view())}
                            <Pager page=page total=Signal::derive(move || number("totalSessions") as usize) size=PAGE/>
                        </nav>
                        <div class="body">{move || selected.get().map(|x| view! { <Conversation flow=id.get_value() session=x on_clear=clear/> })}</div>
                    </div>
                }.into_any()
            })}
        </Dialog>
    }
}

/// Every source, evaluations included, as a query value.
fn every_type() -> String {
    let l: Vec<&str> = SOURCES.iter().map(|x| x.0).collect();
    api::enc(&json!(l).to_string())
}

/// Whole conversation of a session, with the trace of its answers.
#[component]
fn Conversation(flow: String, session: String, on_clear: Callback<String>) -> impl IntoView {
    let (id, key) = (StoredValue::new(flow), StoredValue::new(session));
    let l = Loader::new(move || {
        format!(
            "/chatmessage/{}?sessionId={}&chatType={}&order=ASC&trace=true",
            id.get_value(),
            api::enc(&key.get_value()),
            every_type()
        )
    });
    view! {
        <div class="row"><span class="grow small muted ellipsis">"Session Id: "<span class="mono">{key.get_value()}</span></span>
            <button class="btn text sm err" hidden=denied("agentflows:create,agentflows:update") on:click=move |_| on_clear.run(key.get_value())>{icon("trash")}"Clear Message"</button></div>
        {move || l.state().unwrap_or_else(|| view! { <div class="col">{l.rows().into_iter().map(|m| view! { <PastMessage row=m flow=id.get_value()/> }).collect_view()}</div> }.into_any())}
    }
}

#[component]
pub fn LeadsDialog(flow: String, #[prop(into)] on_close: Callback<()>) -> impl IntoView {
    let id = StoredValue::new(flow);
    let l = Loader::new(move || format!("/leads/{}", id.get_value()));
    let search = RwSignal::new(String::new());
    let found = Memo::new(move |_| {
        let q = search.get().trim().to_lowercase();
        let has = |r: &Value| {
            let mut keys = ["name", "email", "phone"].iter();
            q.is_empty() || keys.any(|k| s(r, k).to_lowercase().contains(&q))
        };
        l.rows().into_iter().filter(has).collect::<Vec<_>>()
    });
    let export = move |_| {
        let rows = found.get_untracked();
        dom::download_json(&format!("{}-leads.json", id.get_value()), &json!(rows));
    };
    view! {
        <Dialog title="View Leads" size="lg" on_close=on_close>
            <div class="row"><input class="input search" type="search" placeholder="Search Name or Email or Phone" aria-label="Search" prop:value=move || search.get() on:input=move |e| search.set(event_target_value(&e))/><span class="grow"></span>
                <button class="btn outline" disabled=move || found.with(Vec::is_empty) on:click=export>{icon("download")}"Export"</button></div>
            {move || l.state().unwrap_or_else(|| {
                let rows = found.get();
                if rows.is_empty() {
                    return view! { <Empty icon_name="users" text="No Leads"/> }.into_any();
                }
                view! { <div class="tw"><table>
                    <thead><tr><th>"Name"</th><th>"Email Address"</th><th>"Phone"</th><th>"Created Date"</th></tr></thead>
                    <tbody>{rows.into_iter().map(|r| view! { <tr><td>{s(&r, "name")}</td><td>{s(&r, "email")}</td><td>{s(&r, "phone")}</td><td>{dom::date(&r["createdDate"])}</td></tr> }).collect_view()}</tbody>
                </table></div> }.into_any()
            })}
        </Dialog>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_are_grouped_by_session() {
        let m = |s: &str, c: &str| json!({"sessionId": s, "content": c});
        let l = conversations(vec![m("b", "4"), m("a", "3"), m("b", "2"), m("a", "1")]);
        let l: Vec<Vec<String>> = (l.iter())
            .map(|c| c.iter().map(|m| s(m, "content")).collect())
            .collect();
        assert_eq!(l, [["4", "2"], ["3", "1"]]);
        assert_eq!((source("EXTERNAL"), source("x")), ("API/Embed", "Unknown"));
    }
}
