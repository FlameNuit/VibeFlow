//! What every agent of the ChatBot receives in addition to the tools of its node: the list of the
//! tasks of the conversation and, when it runs commands, the integrated browser.

use crate::state::{AppState, obj};
use async_trait::async_trait;
use serde_json::{Map, Value, json};
use std::sync::Arc;
use vibeflow_db::{Query, json_col, now_db, schema};
use vibeflow_node_api::NodeError;
use vibeflow_node_api::events::StreamEvent;
use vibeflow_node_api::runtime::{Companions, Tool, ToolCallContext};

const MAX_TASKS: usize = 60;
const MAX_TEXT: usize = 300;
const PENDING: &str = "pending";
const RUNNING: &str = "in_progress";
const DONE: &str = "completed";

const RULES: &str = "The tool `task_list` shows your work plan to the person.
- For a request that needs several steps, first break it down into tasks (and subtasks when useful), in the order in which they must be done, and send the whole list. A simple question or a single action needs no list.
- Start a task by giving it the status in_progress, and keep only one task in progress. Update the list as soon as something changes, not at the end.
- A task becomes completed only once you have checked its result (test run, file read again, page opened…): say in `verification` what you checked. If the check fails, the task stays in progress and you correct it.
- When you discover new work, add tasks. The list is about your plan: neither the background commands nor the other agents belong in it.";

struct TaskList {
    s: AppState,
    session: String,
}

fn text(v: &Value) -> String {
    let t = v.as_str().unwrap_or("").trim();
    t.chars().take(MAX_TEXT).collect()
}

/// Statuses written in the ways a model may write them.
fn status(v: &Value) -> Result<&'static str, String> {
    Ok(match v.as_str().unwrap_or("").to_lowercase().replace([' ', '-'], "_").as_str() {
        "" | "pending" | "todo" | "en_attente" => PENDING,
        "in_progress" | "running" | "doing" | "en_cours" => RUNNING,
        "completed" | "done" | "terminé" | "termine" => DONE,
        s => return Err(format!("Unknown status {s}: pending, in_progress or completed")),
    })
}

fn one(v: &Value, id: String, subtasks: Vec<Value>) -> Result<Value, String> {
    // A model may write a task as a simple text.
    let title = if v.is_string() { text(v) } else { text(&v["title"]) };
    if title.is_empty() {
        return Err(format!("The task {id} has no title"));
    }
    let status = status(&v["status"])?;
    let verification = text(&v["verification"]);
    if status == DONE && subtasks.is_empty() && verification.is_empty() {
        return Err(format!(
            "The task {id} \"{title}\" cannot be completed yet: check its result, then say in verification what you checked"
        ));
    }
    if status == DONE && subtasks.iter().any(|t| t["status"] != DONE) {
        return Err(format!(
            "The task {id} \"{title}\" still has subtasks to complete"
        ));
    }
    let mut out = json!({"id": id, "title": title, "status": status});
    if !verification.is_empty() {
        out["verification"] = json!(verification);
    }
    if !subtasks.is_empty() {
        out["subtasks"] = json!(subtasks);
    }
    Ok(out)
}

/// The list as it is kept, from what the model wrote.
fn read(v: &Value) -> Result<Vec<Value>, String> {
    // Some models write the list as a text.
    let parsed;
    let v = match v.as_str() {
        Some(t) => {
            parsed = serde_json::from_str::<Value>(t).unwrap_or_default();
            &parsed
        }
        None => v,
    };
    let tasks = v.as_array().ok_or("tasks must be a list")?;
    let mut count = 0;
    let mut out = vec![];
    for (i, t) in tasks.iter().enumerate() {
        let mut inside = vec![];
        for (j, sub) in t["subtasks"].as_array().into_iter().flatten().enumerate() {
            inside.push(one(sub, format!("{}.{}", i + 1, j + 1), vec![])?);
        }
        count += 1 + inside.len();
        out.push(one(t, (i + 1).to_string(), inside)?);
    }
    if count > MAX_TASKS {
        return Err(format!("At most {MAX_TASKS} tasks: group them"));
    }
    Ok(out)
}

/// Changes some tasks, by identifier.
fn update(tasks: &mut [Value], changes: &Value) -> Result<(), String> {
    for c in changes.as_array().into_iter().flatten() {
        let id = c["id"].as_str().map_or_else(|| c["id"].to_string(), str::to_string);
        let (first, second) = id.split_once('.').map_or((id.as_str(), None), |(a, b)| (a, Some(b)));
        let missing = || format!("There is no task {id}");
        let at = |n: &str| n.parse::<usize>().ok()?.checked_sub(1);
        let parent = at(first).and_then(|i| tasks.get_mut(i)).ok_or_else(missing)?;
        let change = |t: &mut Value| -> Result<(), String> {
            for k in ["title", "status", "verification"] {
                if !c[k].is_null() {
                    t[k] = c[k].clone();
                }
            }
            let subtasks = t["subtasks"].as_array().cloned().unwrap_or_default();
            *t = one(t, id.clone(), subtasks)?;
            Ok(())
        };
        match second {
            None => change(parent)?,
            Some(n) => {
                let sub = at(n).and_then(|i| parent["subtasks"].get_mut(i)).ok_or_else(missing)?;
                change(sub)?;
                let all = parent["subtasks"].as_array().cloned().unwrap_or_default();
                if parent["status"] == DONE && all.iter().any(|t| t["status"] != DONE) {
                    parent["status"] = json!(RUNNING);
                } else if parent["status"] == PENDING && all.iter().any(|t| t["status"] != PENDING) {
                    parent["status"] = json!(RUNNING);
                }
            }
        }
    }
    Ok(())
}

fn as_text(tasks: &[Value]) -> String {
    let line = |t: &Value, margin: &str| {
        let mark = match t["status"].as_str() {
            Some(DONE) => "[x]",
            Some(RUNNING) => "[>]",
            _ => "[ ]",
        };
        format!(
            "{margin}{mark} {} {}",
            t["id"].as_str().unwrap_or(""),
            t["title"].as_str().unwrap_or("")
        )
    };
    let mut out = vec![];
    for t in tasks {
        out.push(line(t, ""));
        for s in t["subtasks"].as_array().into_iter().flatten() {
            out.push(line(s, "  "));
        }
    }
    out.join("\n")
}

fn finished(tasks: &[Value]) -> bool {
    tasks.iter().all(|t| t["status"] == DONE)
}

/// List of a session: `{tasks, updatedAt}`.
pub fn tasks_of(session: &Map<String, Value>) -> Value {
    json_col(session, "tasks").unwrap_or(Value::Null)
}

#[async_trait]
impl Tool for TaskList {
    fn name(&self) -> String {
        "task_list".into()
    }
    fn description(&self) -> String {
        "Shows and updates the plan of your work in the conversation. Send `tasks` for the whole list, in order, or `updates` to change some tasks by id. A task is completed only with a verification.".into()
    }
    fn schema(&self) -> Value {
        let status = json!({"type": "string", "enum": [PENDING, RUNNING, DONE]});
        let check = json!({"type": "string", "description": "What was checked, required to complete the task"});
        json!({"type": "object", "properties": {
            "tasks": {"type": "array", "description": "Whole list, in place of the current one", "items": {"type": "object", "properties": {
                "title": {"type": "string"}, "status": status, "verification": check,
                "subtasks": {"type": "array", "items": {"type": "object", "properties": {"title": {"type": "string"}, "status": status, "verification": check}, "required": ["title", "status"]}}
            }, "required": ["title", "status"]}},
            "updates": {"type": "array", "description": "Changes, by id such as 2 or 2.1", "items": {"type": "object", "properties": {
                "id": {"type": "string"}, "title": {"type": "string"}, "status": status, "verification": check
            }, "required": ["id"]}}
        }})
    }
    async fn call(&self, args: Value, ctx: &ToolCallContext) -> Result<String, NodeError> {
        let msg = |e: &dyn std::fmt::Display| NodeError::Message(e.to_string());
        let row = self.s.db.get(&schema::CHATBOT_SESSION, &self.session).await;
        let row = row.map_err(|e| msg(&e))?.unwrap_or_default();
        let mut tasks = match args.get("tasks").filter(|t| !t.is_null()) {
            Some(t) => read(t).map_err(NodeError::Message)?,
            None => tasks_of(&row)["tasks"].as_array().cloned().unwrap_or_default(),
        };
        update(&mut tasks, &args["updates"]).map_err(NodeError::Message)?;
        let list = json!({"tasks": tasks, "updatedAt": now_db()});
        let kept = obj([("tasks", json!(list.to_string()))]);
        let saved = self.s.db.update(&schema::CHATBOT_SESSION, &self.session, kept);
        saved.await.map_err(|e| msg(&e))?;
        ctx.emit(StreamEvent::new("taskList", list));
        Ok(if tasks.is_empty() {
            "The list is empty".into()
        } else {
            as_text(&tasks)
        })
    }
}

/// Tools and instructions of an agent of the ChatBot; nothing for the other runs.
pub async fn of(
    s: &AppState,
    workspace: &str,
    ctx: &ToolCallContext,
    chosen: &[String],
) -> Result<Companions, NodeError> {
    let mut out = Companions::default();
    // The models that use no tool may refuse a request that has some.
    if chosen.is_empty() {
        return Ok(out);
    }
    let q = Query::new()
        .eq("id", ctx.chat_id.as_str())
        .eq("workspace_id", workspace);
    let session = s.db.find_one(&schema::CHATBOT_SESSION, &q).await;
    let Some(session) = session.map_err(|e| NodeError::Message(e.to_string()))? else {
        return Ok(out);
    };
    out.tools.push(Arc::new(TaskList {
        s: s.clone(),
        session: ctx.chat_id.clone(),
    }));
    out.instructions = RULES.into();
    let list = tasks_of(&session);
    let tasks = list["tasks"].as_array().cloned().unwrap_or_default();
    if !finished(&tasks) {
        out.instructions += &format!(
            "\n\nCurrent list of this conversation, whose work was interrupted or is not finished:\n{}\nIf the request goes on with this work, resume at the first task that is not completed, after a look at the real state of the work. If it is about something else, leave the list or send a new one.",
            as_text(&tasks)
        );
    }
    let has = |n: &str| chosen.iter().any(|c| c == n);
    let browses = has(vibeflow_tools_native::PLAYWRIGHT) || has(vibeflow_tools_native::DEVTOOLS);
    if has("bashTool") && !browses && vibeflow_browser::installed().is_some() {
        out.tools
            .extend(vibeflow_tools_native::browser_companions(&s.tool_env));
        out.instructions += "\n\nThe tools `browser_*` drive the integrated browser that the person sees beside the conversation. When you start a web application, open it there and check that it works.";
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_task_is_completed_only_after_a_check() {
        let e = read(&json!([{"title": "A", "status": "completed"}])).unwrap_err();
        assert!(e.contains("verification"), "{e}");
        let e = read(&json!([{"title": "A", "status": "completed", "subtasks": [{"title": "B", "status": "pending"}]}])).unwrap_err();
        assert!(e.contains("subtasks"), "{e}");
        assert!(read(&json!([{"status": "pending"}])).is_err());
        assert!(read(&json!([{"title": "A", "status": "later"}])).is_err());

        let mut t = read(&json!([
            {"title": "A", "status": "completed", "verification": "tests pass"},
            {"title": "B", "status": "pending", "subtasks": [{"title": "C", "status": "pending"}, "D"]},
        ]))
        .unwrap();
        assert_eq!(as_text(&t), "[x] 1 A\n[ ] 2 B\n  [ ] 2.1 C\n  [ ] 2.2 D");
        update(&mut t, &json!([{"id": "2.1", "status": "in_progress"}])).unwrap();
        assert_eq!(t[1]["status"], RUNNING);
        assert!(update(&mut t, &json!([{"id": "2.1", "status": "completed"}])).is_err());
        assert!(update(&mut t, &json!([{"id": 9, "status": "pending"}])).is_err());
        let all = json!([{"id": "2.1", "status": "completed", "verification": "read"}, {"id": "2.2", "status": "completed", "verification": "read"}, {"id": 2, "status": "completed"}]);
        update(&mut t, &all).unwrap();
        assert!(finished(&t));
    }
}
