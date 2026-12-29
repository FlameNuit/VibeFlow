//! Jira tools: issues, comments and users, on Jira Cloud (API 3) or on a server of the
//! organization (Server and Data Center, API 2).

use crate::account::{AccountTool, Action, Arg, Service, kept};
use crate::{arg_list, arg_str};
use reqwest::{Method, Url};
use serde_json::{Map, Value, json};
use vibeflow_node_api::NodeError;
use vibeflow_node_api::runtime::ToolCallContext;

pub const JIRA: &str = "jiraTool";

const ISSUE: Arg = (
    "issueKey",
    "string",
    "Key of the issue, such as PROJ-123",
    true,
);
const COMMENT: Arg = ("commentId", "string", "Id of the comment", true);
const TEXT: Arg = (
    "text",
    "string",
    "Plain text of the comment. An empty line starts a new paragraph.",
    true,
);
const USER: Arg = (
    "accountId",
    "string",
    "Account ID of the user (Jira Cloud), or user name (Jira on a server)",
    true,
);
const ASSIGNEE: &str = "Account ID of the person (Jira Cloud) or user name (Jira on a server), given by search_users. -1: the default person of the project. none: nobody";
const PRIORITY: Arg = (
    "priority",
    "string",
    "Name of the priority, such as High",
    false,
);
const DESCRIPTION: Arg = (
    "description",
    "string",
    "Description, in plain text. An empty line starts a new paragraph.",
    false,
);
const LABELS: Arg = (
    "labels",
    "array",
    "Labels, without spaces. In a change, they replace the others.",
    false,
);
const MAX: Arg = (
    "maxResults",
    "integer",
    "Number of results, 1000 at most (default 50)",
    false,
);
const PAGE: Arg = (
    "page",
    "string",
    "nextPage of the previous answer, to read what follows",
    false,
);

const ISSUES: &[Action] = &[
    Action {
        action: "listIssues",
        function: "list_issues",
        description: "Searches issues, by project or with a JQL query. Give at least one of them.",
        args: &[
            ("projectKey", "string", "Key of the project", false),
            (
                "jql",
                "string",
                "JQL query, such as status = \"To Do\" ORDER BY created DESC",
                false,
            ),
            MAX,
            PAGE,
        ],
    },
    Action {
        action: "createIssue",
        function: "create_issue",
        description: "Creates an issue",
        args: &[
            ("projectKey", "string", "Key of the project", true),
            (
                "issueType",
                "string",
                "Type of the project: Bug, Task, Story...",
                true,
            ),
            ("summary", "string", "Title of the issue", true),
            DESCRIPTION,
            PRIORITY,
            ("assigneeAccountId", "string", ASSIGNEE, false),
            LABELS,
        ],
    },
    Action {
        action: "getIssue",
        function: "get_issue",
        description: "Reads an issue with its description",
        args: &[ISSUE],
    },
    Action {
        action: "updateIssue",
        function: "update_issue",
        description: "Changes an issue. Give only what changes. The status is changed by transition_issue.",
        args: &[
            ISSUE,
            ("summary", "string", "New title", false),
            DESCRIPTION,
            PRIORITY,
            ("assigneeAccountId", "string", ASSIGNEE, false),
            LABELS,
        ],
    },
    Action {
        action: "deleteIssue",
        function: "delete_issue",
        description: "Deletes an issue for good",
        args: &[
            ISSUE,
            (
                "deleteSubtasks",
                "boolean",
                "true: deletes its subtasks too. Otherwise Jira refuses to delete an issue that has some.",
                false,
            ),
        ],
    },
    Action {
        action: "assignIssue",
        function: "assign_issue",
        description: "Gives an issue to a person",
        args: &[ISSUE, ("assigneeAccountId", "string", ASSIGNEE, true)],
    },
    Action {
        action: "transitionIssue",
        function: "transition_issue",
        description: "Changes the status of an issue",
        args: &[
            ISSUE,
            (
                "transitionId",
                "string",
                "New status, or name or id of the transition. A wrong value gives the list of those that are possible.",
                true,
            ),
        ],
    },
];

const COMMENTS: &[Action] = &[
    Action {
        action: "listComments",
        function: "list_comments",
        description: "Reads the comments of an issue, the oldest first",
        args: &[ISSUE, MAX, PAGE],
    },
    Action {
        action: "createComment",
        function: "create_comment",
        description: "Adds a comment to an issue",
        args: &[
            ISSUE,
            TEXT,
            (
                "visibilityType",
                "string",
                "To limit who reads it: role or group",
                false,
            ),
            (
                "visibilityValue",
                "string",
                "Name of this role or group",
                false,
            ),
        ],
    },
    Action {
        action: "getComment",
        function: "get_comment",
        description: "Reads a comment",
        args: &[ISSUE, COMMENT],
    },
    Action {
        action: "updateComment",
        function: "update_comment",
        description: "Replaces the text of a comment",
        args: &[ISSUE, COMMENT, TEXT],
    },
    Action {
        action: "deleteComment",
        function: "delete_comment",
        description: "Deletes a comment for good",
        args: &[ISSUE, COMMENT],
    },
];

const USERS: &[Action] = &[
    Action {
        action: "searchUsers",
        function: "search_users",
        description: "Searches users by name or email address",
        args: &[
            (
                "query",
                "string",
                "Beginning of the name or of the email address",
                true,
            ),
            MAX,
            PAGE,
        ],
    },
    Action {
        action: "getUser",
        function: "get_user",
        description: "Reads a user",
        args: &[USER],
    },
    Action {
        action: "createUser",
        function: "create_user",
        description: "Invites a user (Jira Cloud) or creates one (Jira on a server). For administrators.",
        args: &[
            ("emailAddress", "string", "Email address", true),
            (
                "displayName",
                "string",
                "Full name. Required on a server; on Jira Cloud the person chooses it.",
                false,
            ),
            (
                "username",
                "string",
                "User name, on a server only. Empty: the email address.",
                false,
            ),
            (
                "products",
                "string",
                "Jira Cloud only: products that the user may open, comma-separated, such as jira-software. They may be paid. Empty: none.",
                false,
            ),
        ],
    },
    Action {
        action: "updateUser",
        function: "update_user",
        description: "Changes the name or the email address of a user. On a server only: Jira Cloud does not allow it.",
        args: &[
            USER,
            ("emailAddress", "string", "New email address", false),
            ("displayName", "string", "New full name", false),
        ],
    },
    Action {
        action: "deleteUser",
        function: "delete_user",
        description: "Removes a user from Jira. For administrators.",
        args: &[USER],
    },
];

pub(crate) static SERVICE: Service = Service {
    node: JIRA,
    label: "Jira",
    host: "Jira",
    base: |_, config| host(&arg_str(&Value::Object(config.clone()), "jiraHost")),
    type_input: "jiraType",
    kinds: &[
        ("issues", "issueActions", ISSUES),
        ("comments", "commentActions", COMMENTS),
        ("users", "userActions", USERS),
    ],
    input: |action, arg| {
        let comment = action.ends_with("Comment") || action.ends_with("Comments");
        let user = action.ends_with("User") || action.ends_with("Users");
        match arg {
            "issueKey" if comment => "commentIssueKey",
            "maxResults" if user => "userMaxResults",
            "maxResults" if action == "listIssues" => "issueMaxResults",
            "summary" => "issueSummary",
            "description" => "issueDescription",
            "priority" => "issuePriority",
            "jql" => "jqlQuery",
            "text" => "commentText",
            "query" => "userQuery",
            "accountId" => "userAccountId",
            "emailAddress" => "userEmail",
            "displayName" => "userDisplayName",
            "projectKey" | "issueType" | "issueKey" | "assigneeAccountId" | "transitionId"
            | "commentId" => arg,
            // Only the model gives the others.
            _ => "",
        }
        .into()
    },
};

fn hosted(url: &Url) -> bool {
    let h = url.host_str().unwrap_or("");
    h.ends_with(".atlassian.net") || h == "api.atlassian.com"
}

/// Address of Jira. A page of Jira Cloud copied from the browser is accepted.
fn host(given: &str) -> String {
    let given = given.trim().trim_end_matches('/');
    let full = if given.is_empty() || given.contains("://") {
        given.to_string()
    } else {
        format!("https://{given}")
    };
    match Url::parse(&full) {
        Ok(u) if u.host_str().is_some_and(|h| h.ends_with(".atlassian.net")) => {
            u.origin().ascii_serialization()
        }
        _ => full,
    }
}

/// Whether Jira is hosted by Atlassian: the two do not take the same values.
async fn cloud(t: &AccountTool, ctx: &ToolCallContext) -> Result<bool, NodeError> {
    let ask = async || {
        if Url::parse(&t.base).is_ok_and(|u| hosted(&u)) {
            return Ok(true);
        }
        let v = t.get(&["rest", "api", "2", "serverInfo"], &[], ctx).await?;
        if v["version"].is_null() {
            return Err(t.error("the host does not answer like Jira: check its address"));
        }
        Ok(v["deploymentType"] == "Cloud")
    };
    t.cloud.get_or_try_init(ask).await.copied()
}

/// Plain text in the format of Jira Cloud.
fn document(text: &str) -> Value {
    let text = text.replace("\r\n", "\n");
    let paragraphs: Vec<Value> = text
        .split("\n\n")
        .map(|p| p.trim_matches('\n'))
        .filter(|p| !p.trim().is_empty())
        .map(|p| {
            let mut line: Vec<Value> = vec![];
            for (i, l) in p.lines().enumerate() {
                if i > 0 {
                    line.push(json!({"type": "hardBreak"}));
                }
                // An empty text is refused.
                if !l.is_empty() {
                    line.push(json!({"type": "text", "text": l}));
                }
            }
            json!({"type": "paragraph", "content": line})
        })
        .collect();
    json!({"type": "doc", "version": 1, "content": paragraphs})
}

/// The query and its order. The order is only looked for outside the quotes.
fn ordered(jql: &str) -> Result<(&str, &str), &'static str> {
    let (mut quote, mut escaped, mut depth) = (None, false, 0i32);
    let mut order = None;
    let mut before = ' ';
    for (i, c) in jql.char_indices() {
        match quote {
            Some(_) if escaped => escaped = false,
            Some(_) if c == '\\' => escaped = true,
            Some(q) if c == q => quote = None,
            Some(_) => {}
            None => match c {
                '"' | '\'' => quote = Some(c),
                '(' => depth += 1,
                ')' => depth -= 1,
                'o' | 'O' if depth == 0 && !before.is_alphanumeric() => {
                    let mut words = jql[i..].split_whitespace();
                    let two = [words.next(), words.next()];
                    if two[0].is_some_and(|w| w.eq_ignore_ascii_case("order"))
                        && two[1].is_some_and(|w| w.eq_ignore_ascii_case("by"))
                    {
                        order = Some(i);
                    }
                }
                _ => {}
            },
        }
        if depth < 0 {
            break;
        }
        before = c;
    }
    if quote.is_some() || depth != 0 {
        return Err("a quote or a parenthesis of the JQL query is not closed");
    }
    let (q, o) = jql.split_at(order.unwrap_or(jql.len()));
    Ok((q.trim(), o.trim()))
}

/// Query of a search: the project and the conditions, then the order.
fn search(project: &str, jql: &str) -> Result<String, &'static str> {
    let (conditions, order) = ordered(jql.trim())?;
    let project = project.trim();
    let quoted = project.replace('\\', "\\\\").replace('"', "\\\"");
    let q = match (project.is_empty(), conditions.is_empty()) {
        (true, true) => return Err("give a project or a condition in the JQL query"),
        (true, false) => conditions.to_string(),
        (false, true) => format!("project = \"{quoted}\""),
        (false, false) => format!("project = \"{quoted}\" AND ({conditions})"),
    };
    let order = if order.is_empty() {
        "ORDER BY created DESC"
    } else {
        order
    };
    Ok(format!("{q} {order}"))
}

fn person(v: &Value) -> Value {
    let id = match &v["accountId"] {
        Value::Null => &v["name"],
        id => id,
    };
    kept(
        json!({"accountId": id, "name": v["displayName"], "email": v["emailAddress"],
        "active": v["active"], "type": v["accountType"]}),
    )
}

/// Short value of a field that a team added: a text, a number, or the name of a choice.
fn short(v: &Value) -> Value {
    match v {
        Value::String(_) | Value::Number(_) => v.clone(),
        Value::Array(a) => json!(
            a.iter()
                .map(short)
                .filter(|v| !v.is_null())
                .collect::<Vec<_>>()
        ),
        Value::Object(m) if m.get("type").is_some_and(|t| t == "doc") => {
            json!(vibeflow_rag::jira_text(v))
        }
        Value::Object(m) => ["value", "displayName", "name"]
            .iter()
            .find_map(|k| m.get(*k).filter(|v| v.is_string()).cloned())
            .unwrap_or_default(),
        _ => Value::Null,
    }
}

fn link(t: &AccountTool, key: &Value) -> Value {
    match key.as_str() {
        // This address only serves the programs.
        Some(k) if !t.base.contains("//api.atlassian.com") => {
            json!(format!("{}/browse/{k}", t.base))
        }
        _ => Value::Null,
    }
}

const FIELDS: &str = "summary,issuetype,status,priority,project,assignee,reporter,labels,parent,resolution,duedate,created,updated";

fn issue(t: &AccountTool, i: &Value) -> Value {
    let f = &i["fields"];
    let who = |k: &str| match &f[k] {
        Value::Null => Value::Null,
        p => person(p),
    };
    let mut others = Map::new();
    for (k, v) in f.as_object().into_iter().flatten() {
        if k.starts_with("customfield_") {
            let name = i["names"][k].as_str().unwrap_or(k);
            others.insert(name.into(), short(v));
        }
    }
    let text = vibeflow_rag::jira_text(&f["description"]);
    kept(
        json!({"key": i["key"], "url": link(t, &i["key"]), "summary": f["summary"], "type": f["issuetype"]["name"],
        "status": f["status"]["name"], "priority": f["priority"]["name"], "project": f["project"]["key"],
        "assignee": who("assignee"), "reporter": who("reporter"), "labels": f["labels"], "parent": f["parent"]["key"],
        "resolution": f["resolution"]["name"], "dueDate": f["duedate"], "created": f["created"], "updated": f["updated"],
        "description": text, "otherFields": kept(Value::Object(others))}),
    )
}

fn comment(c: &Value) -> Value {
    kept(
        json!({"id": c["id"], "author": person(&c["author"]), "text": vibeflow_rag::jira_text(&c["body"]),
        "created": c["created"], "updated": c["updated"], "visibility": c["visibility"]["value"]}),
    )
}

/// Reads a list page by page. `field` holds the rows, when the answer is not the list itself. The
/// second value tells where to go on.
async fn pages(
    t: &AccountTool,
    path: &[&str],
    query: &[(&str, String)],
    field: &str,
    args: &Value,
    ctx: &ToolCallContext,
) -> Result<(Vec<Value>, Option<String>), NodeError> {
    let max = t.max_results(args);
    let by_token = path.last() == Some(&"jql");
    let mut page = arg_str(args, "page").trim().to_string();
    let mut rows: Vec<Value> = vec![];
    loop {
        let from = match page.parse::<usize>() {
            Ok(n) => n,
            Err(_) if by_token || page.is_empty() => 0,
            Err(_) => return Err(t.error("page must be the nextPage of the previous answer")),
        };
        let asked = (max - rows.len()).min(100);
        let mut q = query.to_vec();
        q.push(("maxResults", asked.to_string()));
        if !page.is_empty() {
            let name = if by_token { "nextPageToken" } else { "startAt" };
            q.push((name, page.clone()));
        }
        let v = t.get(path, &q, ctx).await?;
        let list = if field.is_empty() { &v } else { &v[field] };
        let list = list.as_array().cloned().unwrap_or_default();
        let (n, at) = (list.len(), from + list.len());
        rows.extend(list);
        let next = if by_token {
            v["nextPageToken"].as_str().map(String::from)
        } else {
            let more = v["total"].as_u64().map_or(n >= asked, |t| (at as u64) < t);
            more.then(|| at.to_string())
        };
        match next {
            Some(p) if n > 0 && rows.len() < max => page = p,
            next => return Ok((rows, next.filter(|_| n > 0))),
        }
    }
}

pub(crate) async fn run(
    t: &AccountTool,
    args: &Value,
    ctx: &ToolCallContext,
) -> Result<Value, NodeError> {
    let cloud = cloud(t, ctx).await?;
    let api = if cloud { "3" } else { "2" };
    let arg = |k: &str| arg_str(args, k).trim().to_string();
    let rich = |text: &str| if cloud { document(text) } else { json!(text) };
    let who = |id: &str| match (id, cloud) {
        ("none", _) => Value::Null,
        (id, true) => json!({"accountId": id}),
        (id, false) => json!({"name": id}),
    };
    let key = arg("issueKey");
    let (at, note) = (["rest", "api", api, "issue", &key], arg("commentId"));
    let under = |more: &[&'static str]| -> Vec<&str> {
        at.iter().copied().chain(more.iter().copied()).collect()
    };
    let user = |id: String| [(if cloud { "accountId" } else { "username" }, id)];
    let users = ["rest", "api", api, "user"];

    // Fields of an issue, for a creation or a change.
    let mut fields = Map::new();
    for name in ["summary", "description", "priority", "assigneeAccountId"] {
        let v = arg(name);
        if v.is_empty() {
            continue;
        }
        let (field, v) = match name {
            "summary" => (name, json!(v)),
            "description" => (name, rich(&v)),
            "priority" => (name, json!({"name": v})),
            _ => ("assignee", who(&v)),
        };
        fields.insert(field.into(), v);
    }
    let labels: Vec<String> = arg_list(args, "labels")
        .iter()
        .flat_map(|l| l.split(','))
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect();
    if !labels.is_empty() {
        fields.insert("labels".into(), json!(labels));
    }

    match t.action.action {
        "listIssues" => {
            let jql = search(&arg("projectKey"), &arg("jql")).map_err(|e| t.error(e))?;
            let q = [("jql", jql), ("fields", FIELDS.to_string())];
            let path: &[&str] = if cloud {
                &["rest", "api", "3", "search", "jql"]
            } else {
                &["rest", "api", "2", "search"]
            };
            let (rows, next) = pages(t, path, &q, "issues", args, ctx).await?;
            let rows: Vec<Value> = rows.iter().map(|i| issue(t, i)).collect();
            Ok(json!({"count": rows.len(), "issues": rows, "nextPage": next}))
        }
        "createIssue" => {
            fields.insert("project".into(), json!({"key": arg("projectKey")}));
            fields.insert("issuetype".into(), json!({"name": arg("issueType")}));
            let body = json!({"fields": fields});
            let v = t.send(Method::POST, &at[..4], Some(body), ctx).await?;
            Ok(kept(
                json!({"key": v["key"], "url": link(t, &v["key"]), "created": true}),
            ))
        }
        "getIssue" => {
            let v = t.get(&at, &[("expand", "names".to_string())], ctx).await?;
            Ok(issue(t, &v))
        }
        "updateIssue" => {
            if fields.is_empty() {
                return Err(t.error("give at least one value to change"));
            }
            let body = json!({"fields": fields});
            t.send(Method::PUT, &at, Some(body), ctx).await?;
            Ok(json!({"key": key, "updated": true}))
        }
        "deleteIssue" => {
            let all = (arg("deleteSubtasks") == "true").to_string();
            let url = t.url(&at, &[("deleteSubtasks", all)])?;
            t.request(Method::DELETE, url, None, ctx).await?;
            Ok(json!({"key": key, "deleted": true}))
        }
        "assignIssue" => {
            let to = arg("assigneeAccountId");
            let body = match (to.as_str(), cloud) {
                ("none", true) => json!({"accountId": null}),
                ("none", false) => json!({"name": null}),
                (id, _) => who(id),
            };
            t.send(Method::PUT, &under(&["assignee"]), Some(body), ctx)
                .await?;
            Ok(json!({"key": key, "assignee": to}))
        }
        "transitionIssue" => {
            let path = under(&["transitions"]);
            let v = t.get(&path, &[], ctx).await?;
            let all: Vec<&Value> = v["transitions"].as_array().into_iter().flatten().collect();
            let wanted = arg("transitionId").to_lowercase();
            let is = |v: &Value| v.as_str().is_some_and(|s| s.to_lowercase() == wanted);
            // The id first, then the name of the transition, then the status.
            let found = all
                .iter()
                .find(|x| is(&x["id"]))
                .or_else(|| all.iter().find(|x| is(&x["name"])))
                .or_else(|| all.iter().find(|x| is(&x["to"]["name"])));
            let Some(x) = found else {
                let possible: Vec<String> = all
                    .iter()
                    .map(|x| {
                        let s = |v: &Value| v.as_str().unwrap_or("?").to_string();
                        format!(
                            "{} ({} → {})",
                            s(&x["id"]),
                            s(&x["name"]),
                            s(&x["to"]["name"])
                        )
                    })
                    .collect();
                let possible = if possible.is_empty() {
                    "none for this account".into()
                } else {
                    possible.join(", ")
                };
                return Err(t.error(format!(
                    "{key} has no transition '{}'. Possible: {possible}",
                    arg("transitionId")
                )));
            };
            let body = json!({"transition": {"id": x["id"]}});
            t.send(Method::POST, &path, Some(body), ctx).await?;
            Ok(json!({"key": key, "status": x["to"]["name"]}))
        }
        "listComments" => {
            let path = under(&["comment"]);
            let (rows, next) = pages(t, &path, &[], "comments", args, ctx).await?;
            let rows: Vec<Value> = rows.iter().map(comment).collect();
            Ok(json!({"count": rows.len(), "comments": rows, "nextPage": next}))
        }
        "createComment" => {
            let mut body = json!({"body": rich(&arg("text"))});
            let (kind, value) = (arg("visibilityType"), arg("visibilityValue"));
            match (kind.as_str(), value.as_str()) {
                ("", "") => {}
                // A comment that should be private is never published for everybody.
                ("role" | "group", v) if !v.is_empty() => {
                    body["visibility"] = json!({"type": kind, "value": value});
                }
                _ => {
                    return Err(t.error(
                        "visibilityType is role or group, and visibilityValue is its name",
                    ));
                }
            }
            let v = t
                .send(Method::POST, &under(&["comment"]), Some(body), ctx)
                .await?;
            Ok(comment(&v))
        }
        "getComment" | "updateComment" | "deleteComment" => {
            let mut path = under(&["comment"]);
            path.push(&note);
            match t.action.action {
                "getComment" => Ok(comment(&t.get(&path, &[], ctx).await?)),
                "updateComment" => {
                    let body = json!({"body": rich(&arg("text"))});
                    let v = t.send(Method::PUT, &path, Some(body), ctx).await?;
                    Ok(comment(&v))
                }
                _ => {
                    t.send(Method::DELETE, &path, None, ctx).await?;
                    Ok(json!({"id": note, "deleted": true}))
                }
            }
        }
        "searchUsers" => {
            let q = [(if cloud { "query" } else { "username" }, arg("query"))];
            let path = ["rest", "api", api, "user", "search"];
            let (rows, next) = pages(t, &path, &q, "", args, ctx).await?;
            let rows: Vec<Value> = rows.iter().map(person).collect();
            Ok(json!({"count": rows.len(), "users": rows, "nextPage": next}))
        }
        "getUser" => Ok(person(&t.get(&users, &user(arg("accountId")), ctx).await?)),
        "createUser" => {
            let (email, name, full) = (arg("emailAddress"), arg("username"), arg("displayName"));
            let body = if cloud {
                let products = arg("products");
                let products: Vec<&str> = products
                    .split(',')
                    .map(str::trim)
                    .filter(|p| !p.is_empty())
                    .collect();
                json!({"emailAddress": email, "products": products})
            } else if full.is_empty() {
                return Err(t.error("displayName is required"));
            } else {
                let name = if name.is_empty() { &email } else { &name };
                json!({"name": name, "emailAddress": email, "displayName": full})
            };
            Ok(person(
                &t.send(Method::POST, &users, Some(body), ctx).await?,
            ))
        }
        "updateUser" => {
            if cloud {
                return Err(t.error("Jira Cloud does not let a program change a user: the person does it in their Atlassian account, or an administrator in admin.atlassian.com"));
            }
            let body = kept(
                json!({"emailAddress": arg("emailAddress"), "displayName": arg("displayName")}),
            );
            if body == json!({}) {
                return Err(t.error("give at least one value to change"));
            }
            let url = t.url(&users, &user(arg("accountId")))?;
            Ok(person(
                &t.request(Method::PUT, url, Some(&body), ctx).await?,
            ))
        }
        _ => {
            let id = arg("accountId");
            let url = t.url(&users, &user(id.clone()))?;
            t.request(Method::DELETE, url, None, ctx).await?;
            Ok(json!({"accountId": id, "deleted": true}))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosts() {
        for (given, base) in [
            ("https://a.atlassian.net/", "https://a.atlassian.net"),
            (
                "a.atlassian.net/jira/software/projects/MER",
                "https://a.atlassian.net",
            ),
            (
                "https://api.atlassian.com/ex/jira/42",
                "https://api.atlassian.com/ex/jira/42",
            ),
            ("http://intranet:8080/jira/", "http://intranet:8080/jira"),
            ("", ""),
        ] {
            assert_eq!(host(given), base);
        }
        let known = |u: &str| hosted(&Url::parse(u).unwrap());
        assert!(known("https://a.atlassian.net") && !known("https://atlassian.net.example.com"));
    }

    #[test]
    fn queries() {
        let ok = |p: &str, q: &str| search(p, q).unwrap();
        assert_eq!(ok("MER", ""), "project = \"MER\" ORDER BY created DESC");
        assert_eq!(
            ok(
                "M\"R",
                "status = Done OR text ~ \"order by (x\" order  by key ASC"
            ),
            "project = \"M\\\"R\" AND (status = Done OR text ~ \"order by (x\") order  by key ASC"
        );
        assert_eq!(
            ok("", "text ~ \"l'été \\\" )\""),
            "text ~ \"l'été \\\" )\" ORDER BY created DESC"
        );
        // Without a condition, Jira Cloud refuses the search. The project cannot be left.
        for (p, q) in [
            ("", " order by key"),
            ("MER", "a = 1) OR (b = 2"),
            ("MER", "a = \"1"),
        ] {
            assert!(search(p, q).is_err(), "{q}");
        }
    }

    #[test]
    fn texts() {
        let d = document("Un\r\ndeux\n\n\n\nTrois\n");
        assert_eq!(
            d["content"],
            json!([
                {"type": "paragraph", "content": [{"type": "text", "text": "Un"}, {"type": "hardBreak"}, {"type": "text", "text": "deux"}]},
                {"type": "paragraph", "content": [{"type": "text", "text": "Trois"}]}
            ])
        );
        assert_eq!(vibeflow_rag::jira_text(&d), "Un\ndeux\n\nTrois");
    }
}
