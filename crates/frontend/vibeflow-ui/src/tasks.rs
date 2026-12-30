//! List of the tasks of a conversation, kept up to date by the agent.

use crate::auth::denied;
use crate::ui::{icon, s};
use leptos::prelude::*;
use serde_json::Value;

/// (completed, total), the tasks with subtasks being counted through them.
pub fn progress(list: &Value) -> (usize, usize) {
    let mut out = (0, 0);
    for t in list["tasks"].as_array().into_iter().flatten() {
        let subs = t["subtasks"].as_array().filter(|s| !s.is_empty());
        let one = std::slice::from_ref(t);
        for x in subs.map_or(one, Vec::as_slice) {
            out.1 += 1;
            out.0 += usize::from(x["status"] == "completed");
        }
    }
    out
}

/// Task that is being done, the most precise one.
fn current(list: &Value) -> Option<String> {
    let now = |t: &&Value| t["status"] == "in_progress";
    let t = list["tasks"].as_array()?.iter().find(now)?;
    let sub = t["subtasks"].as_array().and_then(|l| l.iter().find(now));
    Some(s(sub.unwrap_or(t), "title"))
}

fn line(t: &Value, sub: bool) -> impl IntoView + use<> {
    let (class, mark, label) = match t["status"].as_str() {
        Some("completed") => ("done", icon("check").into_any(), "Completed"),
        Some("in_progress") => ("now", view! { <span class="spin sm"></span> }.into_any(), "In progress"),
        _ => ("wait", view! { <span class="ring"></span> }.into_any(), "Pending"),
    };
    let check = s(t, "verification");
    view! {
        <li class=format!("{class}{}", if sub { " sub" } else { "" })>
            <span class="mark" aria-hidden="true">{mark}</span>
            <span class="grow"><span class="t">{s(t, "title")}</span>{(!check.is_empty()).then(|| view! { <span class="small muted">"Checked: "{check}</span> })}</span>
            <span class="small st">{label}</span>
        </li>
    }
}

#[component]
pub fn TaskList(
    list: RwSignal<Value>,
    #[prop(into)] busy: Signal<bool>,
    #[prop(into)] on_resume: Callback<()>,
    #[prop(into)] on_clear: Callback<()>,
) -> impl IntoView {
    let open = RwSignal::new(true);
    let count = Memo::new(move |_| list.with(progress));
    let over = move || { let (a, b) = count.get(); a == b };
    view! {
        <Show when=move || { count.get().1 != 0 }>
            <section class="tasks" class:busy=move || busy.get() aria-label="Task list">
                <div class="row">
                    <button class="head" aria-expanded=move || open.get().to_string() on:click=move |_| open.update(|o| *o = !*o)>
                        {icon("checklist")}<b>"Task list"</b>
                        <span class="small muted grow ellipsis">{move || if open.get() { None } else { list.with(current) }}</span>
                        <span class="small" role="status">{move || { let (a, b) = count.get(); format!("{a} / {b}") }}</span>
                        {move || icon(if open.get() { "down" } else { "up" })}
                    </button>
                    <Show when=move || !over() && !busy.get()><button hidden=denied("chatbot:use") class="btn primary sm" title="Go on with the first task that is not completed" on:click=move |_| on_resume.run(())>{icon("play")}"Resume"</button></Show>
                    <Show when=move || !busy.get()><button hidden=denied("chatbot:use") class="ib sm" title="Remove the list" aria-label="Remove the list" on:click=move |_| on_clear.run(())>{icon("x")}</button></Show>
                </div>
                <div class="meter"><i style=move || { let (a, b) = count.get(); format!("width:{}%", a * 100 / b.max(1)) }></i></div>
                <Show when=move || open.get()><ol>{move || list.with(|l| l["tasks"].as_array().into_iter().flatten().map(|t| view! {
                    {line(t, false)}{t["subtasks"].as_array().into_iter().flatten().map(|x| line(x, true)).collect_view()}
                }).collect_view())}</ol></Show>
            </section>
        </Show>
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn progress_counts_the_subtasks() {
        let l = json!({"tasks": [
            {"title": "a", "status": "completed"},
            {"title": "b", "status": "in_progress", "subtasks": [{"title": "c", "status": "completed"}, {"title": "d", "status": "in_progress"}]},
            {"title": "e", "status": "pending"},
        ]});
        assert_eq!(progress(&l), (2, 4));
        assert_eq!(current(&l).as_deref(), Some("d"));
        assert_eq!((progress(&Value::Null), current(&Value::Null)), ((0, 0), None));
    }
}
