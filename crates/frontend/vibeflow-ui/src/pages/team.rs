//! Roles, users, workspaces, invitations and sharing.

use crate::auth::session;
use crate::ui::{
    Dialog, Empty, Field, Header, Icon, Loader, Opt, Select, Text, confirm, copy_button, icon, s,
    toasts,
};
use crate::{api, dom};
use leptos::prelude::*;
use leptos_router::hooks::use_params_map;
use serde_json::{Value, json};

fn list(v: &Value) -> Vec<Value> {
    v.as_array().cloned().unwrap_or_default()
}

fn contains(v: String, q: &str) -> bool {
    v.to_lowercase().contains(q)
}

/// Asks, deletes, then shows the message and calls `done`.
fn remove(
    title: &str,
    text: String,
    action: &str,
    path: String,
    message: &'static str,
    done: impl Fn() + Copy + Send + Sync + 'static,
) {
    let t = toasts();
    confirm().ask(title, text, action, move || {
        let path = path.clone();
        api::spawn(async move {
            match api::delete(&path).await {
                Ok(_) => {
                    t.ok(message);
                    done();
                }
                Err(e) => t.error(e),
            }
        });
    });
}

/// Button that shows or hides the details of a row.
fn expander(open: RwSignal<bool>, label: &'static str) -> impl IntoView {
    view! { <button class="ib sm" title=label aria-label=label aria-expanded=move || open.get().to_string() on:click=move |_| open.update(|o| *o = !*o)><Icon name=Signal::derive(move || if open.get() { "down" } else { "right" })/></button> }
}

/// Two-column details under a row.
fn details(columns: usize, heads: [&'static str; 2], rows: Vec<(String, String)>) -> impl IntoView {
    let empty = rows.is_empty();
    view! {
        <tr><td></td><td colspan=columns>
            {if empty { view! { <span class="muted">"None"</span> }.into_any() } else { view! {
                <table class="tight"><thead><tr>{heads.map(|h| view! { <th>{h}</th> }).collect_view()}</tr></thead><tbody>
                    {rows.into_iter().map(|(a, b)| view! { <tr><td>{a}</td><td>{b}</td></tr> }).collect_view()}
                </tbody></table> }.into_any() }}
        </td></tr>
    }
}

fn state_chip(status: &str) -> impl IntoView + use<> {
    let (class, label) = match status {
        "active" => ("chip ok", "Active"),
        "invited" => ("chip warn", "Invited"),
        _ => ("chip bad", "Inactive"),
    };
    view! { <span class=class>{label}</span> }
}

fn last_login(v: &Value) -> String {
    if s(v, "lastLogin").is_empty() {
        "Never".into()
    } else {
        dom::date(&v["lastLogin"])
    }
}

// ------------------------------------------------------------------ roles

#[component]
pub fn Roles() -> impl IntoView {
    let search = RwSignal::new(String::new());
    let dialog = RwSignal::new(None::<(Value, bool)>);
    let l = Loader::new(|| "/role".into());
    let manage = session().can("roles:manage");
    let row = move |r: Value| {
        let open = RwSignal::new(false);
        let used = r["userCount"].as_u64().unwrap_or(0);
        let (a, b, c) = (r.clone(), r.clone(), r.clone());
        let users: Vec<(String, String)> = list(&r["assignedUsers"])
            .iter()
            .map(|u| (s(&u["user"], "email"), s(u, "workspace")))
            .collect();
        let delete_title = if used > 0 {
            "Remove users with the role from Workspace first"
        } else {
            "Delete"
        };
        view! {
            <tr><td>{expander(open, "Assigned users")}</td><td><b>{s(&r, "name")}</b></td><td>{s(&r, "description")}</td><td>{used}</td><td>{r["permissionCount"].as_u64().unwrap_or(0)}</td>
            <td class="act">
                <button class="ib sm" title="View" aria-label="View" on:click=move |_| dialog.set(Some((a.clone(), true)))>{icon("eye")}</button>
                {manage.then(|| view! {
                    <button class="ib sm" title="Edit" aria-label="Edit" on:click=move |_| dialog.set(Some((b.clone(), false)))>{icon("edit")}</button>
                    <button class="ib sm danger" title=delete_title aria-label="Delete" disabled={used > 0} on:click=move |_| remove("Delete", format!("Delete role {}?", s(&c, "name")), "Delete", format!("/role?id={}", s(&c, "id")), "Role deleted", move || l.reload())>{icon("trash")}</button>
                })}
            </td></tr>
            {move || open.get().then(|| details(5, ["User", "Workspace"], users.clone()))}
        }
    };
    view! {
        <Header title="Roles" description="Permissions given to the users in a workspace" search=search>
            {manage.then(|| view! { <button class="btn primary" on:click=move |_| dialog.set(Some((json!({}), false)))>{icon("plus")}"Add Role"</button> })}
        </Header>
        {move || l.state().unwrap_or_else(|| {
            let q = search.get().to_lowercase();
            let rows: Vec<Value> = l.rows().into_iter().filter(|r| contains(s(r, "name"), &q) || contains(s(r, "description"), &q)).collect();
            if rows.is_empty() {
                return view! { <Empty icon_name="key" text="No Roles Yet"/> }.into_any();
            }
            view! { <div class="tw"><table><thead><tr><th></th><th>"Name"</th><th>"Description"</th><th>"Assigned Users"</th><th>"Permissions"</th><th></th></tr></thead><tbody>{rows.into_iter().map(row).collect_view()}</tbody></table></div> }.into_any()
        })}
        {move || dialog.get().map(|(r, readonly)| view! { <RoleDialog role=r readonly=readonly on_close=move |saved: bool| { dialog.set(None); if saved { l.reload(); } }/> })}
    }
}

/// Permissions that open the pages of a category: any other permission of it needs them.
fn views(category: &str, keys: &[String]) -> Vec<String> {
    let main: &[&str] = if category == "templates" {
        &["templates:marketplace", "templates:custom"]
    } else {
        &[]
    };
    keys.iter()
        .filter(|k| main.contains(&k.as_str()) || k.ends_with(":view"))
        .cloned()
        .collect()
}

fn category_title(c: &str) -> String {
    if c == "apikeys" {
        return "API Keys".into();
    }
    let mut out = String::new();
    for (i, ch) in c.chars().enumerate() {
        if i == 0 {
            out.extend(ch.to_uppercase());
        } else {
            if ch.is_uppercase() {
                out.push(' ');
            }
            out.push(ch);
        }
    }
    out
}

#[component]
fn RoleDialog(
    role: Value,
    readonly: bool,
    #[prop(into)] on_close: Callback<bool>,
) -> impl IntoView {
    let t = toasts();
    let id = StoredValue::new(s(&role, "id"));
    let new = id.with_value(String::is_empty);
    let (name, description) = (
        RwSignal::new(s(&role, "name")),
        RwSignal::new(s(&role, "description")),
    );
    let chosen = RwSignal::new(
        list(&crate::ui::parsed(&role["permissions"]))
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect::<Vec<String>>(),
    );
    let busy = RwSignal::new(false);
    let l = Loader::new(|| "/auth/permissions/ROLE".into());
    let spaces = move || name.with(|n| n.trim().contains(char::is_whitespace));
    let save = move |_| {
        busy.set(true);
        let body = json!({"id": id.get_value(), "name": name.get_untracked().trim(), "description": description.get_untracked(), "permissions": chosen.get_untracked()});
        api::spawn(async move {
            let r = if new {
                api::post("/role", body).await
            } else {
                api::put("/role", body).await
            };
            busy.try_set(false);
            match r {
                Ok(_) => {
                    t.ok(if new {
                        "New Role Created!"
                    } else {
                        "Role Updated Successfully"
                    });
                    on_close.run(true);
                }
                Err(e) => t.error(e),
            }
        });
    };
    let group = move |(category, items): (String, Value)| {
        let items = list(&items);
        let keys: Vec<String> = items.iter().map(|p| s(p, "key")).collect();
        let main = StoredValue::new(views(&category, &keys));
        // Only what the user has can be given.
        let given = session().can_all();
        let free: Vec<String> = keys
            .iter()
            .filter(|k| given.as_ref().is_none_or(|g| g.contains(k)))
            .cloned()
            .collect();
        let keys = StoredValue::new(keys);
        let free = StoredValue::new(free);
        let count = move || {
            chosen.with(|c| keys.with_value(|k| k.iter().filter(|k| c.contains(k)).count()))
        };
        let all = move || chosen.with(|c| free.with_value(|f| f.iter().all(|k| c.contains(k))));
        let select_all = move |_| {
            let on = !all();
            chosen.update(|c| {
                free.with_value(|f| {
                    c.retain(|k| !f.contains(k));
                    if on {
                        c.extend(f.iter().cloned());
                    }
                });
            });
        };
        let check = move |p: Value| {
            let k = StoredValue::new(s(&p, "key"));
            let is_main = main.with_value(|m| k.with_value(|k| m.contains(k)));
            let allowed = free.with_value(|f| k.with_value(|k| f.contains(k)));
            // Kept checked while another permission of the category needs it.
            let needed = move || {
                is_main
                    && chosen.with(|c| {
                        keys.with_value(|l| {
                            main.with_value(|m| l.iter().any(|x| !m.contains(x) && c.contains(x)))
                        })
                    })
            };
            let toggle = move |_| {
                let k = k.get_value();
                chosen.update(|c| {
                    if c.contains(&k) {
                        c.retain(|x| *x != k);
                        return;
                    }
                    c.push(k);
                    if !is_main {
                        main.with_value(|m| {
                            for v in m {
                                if !c.contains(v) && free.with_value(|f| f.contains(v)) {
                                    c.push(v.clone());
                                }
                            }
                        });
                    }
                })
            };
            let admin = p["administrative"] == true;
            view! { <label class="chk"><input type="checkbox" prop:checked=move || chosen.with(|c| k.with_value(|k| c.contains(k))) disabled=move || readonly || !allowed || (needed() && chosen.with(|c| k.with_value(|k| c.contains(k)))) on:change=toggle/><span>{s(&p, "value")}{admin.then(|| view! { <span class="small muted">" — Administrative privilege"</span> })}</span></label> }
        };
        let total = keys.with_value(Vec::len);
        view! {
            <details class="acc" open={readonly && count() > 0}><summary>{category_title(&category)}" "<span class="small muted">{move || format!("{} / {total}", count())}</span></summary>
                <div style="gap:7px">
                    {(!readonly).then(|| view! { <label class="chk"><input type="checkbox" prop:checked=all on:change=select_all/><b>"Select All"</b></label> })}
                    {items.into_iter().map(check).collect_view()}
                </div>
            </details>
        }
    };
    let title = match (readonly, new) {
        (true, _) => "View Role",
        (_, true) => "Create New Role",
        _ => "Edit Role",
    };
    let footer = move || {
        view! {
            <button class="btn text" on:click=move |_| on_close.run(false)>{if readonly { "Close" } else { "Cancel" }}</button>
            {(!readonly).then(|| view! { <button class="btn primary" disabled=move || busy.get() || spaces() || name.with(|n| n.trim().is_empty()) || chosen.with(Vec::is_empty) on:click=save>{if new { "Create Role" } else { "Update Role" }}</button> })}
        }
    };
    view! {
        <Dialog title=title on_close=move |()| on_close.run(false) footer=footer>
            {if new {
                view! {
                    <Field label="Role Name" required=true><Text value=name/></Field>
                    {move || spaces().then(|| view! { <span class="small err">"Role Name cannot contain spaces."</span> })}
                }.into_any()
            } else {
                view! { <div><div class="lbl">"Role Name"</div><b>{name.get_untracked()}</b></div> }.into_any()
            }}
            {if readonly {
                view! { <p class="muted">{description.get_untracked()}</p> }.into_any()
            } else {
                view! { <Field label="Role Description"><Text value=description/></Field> }.into_any()
            }}
            <div class="lbl">"Permissions"</div>
            {move || l.state().unwrap_or_else(|| {
                let groups = l.data.get().and_then(|d| d.as_object().cloned()).unwrap_or_default();
                groups.into_iter().map(group).collect_view().into_any()
            })}
        </Dialog>
    }
}

// ------------------------------------------------------------------ users

#[component]
pub fn Users() -> impl IntoView {
    let search = RwSignal::new(String::new());
    let invite = RwSignal::new(None::<String>);
    let edit = RwSignal::new(None::<Value>);
    let l = Loader::new(|| "/organizationuser".into());
    let me = session().id();
    let manage = session().can("users:manage");
    let can_invite = manage || session().can("workspace:add-user");
    let row = move |r: Value| {
        let open = RwSignal::new(false);
        let (a, b) = (r.clone(), r.clone());
        let roles: Vec<(String, String)> = list(&r["assignedRoles"])
            .iter()
            .map(|x| (s(x, "workspace"), s(x, "role")))
            .collect();
        let owner = r["isOrgOwner"] == true;
        let status = s(&r, "status");
        let invited = status == "invited";
        let email = StoredValue::new(s(&r["user"], "email"));
        let id = s(&r, "userId");
        let editable = manage && !owner && me.as_deref() != Some(id.as_str());
        let count = roles.len();
        view! {
            <tr><td>{expander(open, "Assigned roles")}</td>
            <td><div class="row wrap"><b>{email.get_value()}</b>{owner.then(|| view! { <span class="chip">"ORGANIZATION OWNER"</span> })}</div>{(!invited).then(|| view! { <div class="small muted">{s(&r["user"], "name")}</div> })}</td>
            <td>{count}</td><td>{state_chip(&status)}</td><td>{last_login(&r)}</td>
            <td class="act">
                {(invited && can_invite).then(|| view! { <button class="ib sm" title="Invite again" aria-label="Invite again" on:click=move |_| invite.set(Some(email.get_value()))>{icon("send")}</button> })}
                {editable.then(|| view! {
                    {(!invited).then(|| view! { <button class="ib sm" title="Edit" aria-label="Edit" on:click=move |_| edit.set(Some(a.clone()))>{icon("edit")}</button> })}
                    <button class="ib sm danger" title="Remove" aria-label="Remove" on:click=move |_| remove_user(&b, move || l.reload())>{icon("trash")}</button>
                })}
            </td></tr>
            {move || open.get().then(|| details(5, ["Workspace", "Role"], roles.clone()))}
        }
    };
    let row = StoredValue::new(row);
    view! {
        <Header title="User Management" description="People who can sign in to this server" search=search>
            {can_invite.then(|| view! { <button class="btn primary" on:click=move |_| invite.set(Some(String::new()))>{icon("plus")}"Invite User"</button> })}
        </Header>
        {move || l.state().unwrap_or_else(|| {
            let q = search.get().to_lowercase();
            let rows: Vec<Value> = l.rows().into_iter().filter(|r| contains(s(&r["user"], "name"), &q) || contains(s(&r["user"], "email"), &q)).collect();
            if rows.is_empty() {
                return view! { <Empty icon_name="users" text="No Users Yet"/> }.into_any();
            }
            view! { <div class="tw"><table><thead><tr><th></th><th>"Email / Name"</th><th>"Assigned Roles"</th><th>"Status"</th><th>"Last Login"</th><th></th></tr></thead><tbody>{rows.into_iter().map(|r| row.with_value(|f| f(r))).collect_view()}</tbody></table></div> }.into_any()
        })}
        {move || invite.get().map(|email| view! { <InviteDialog email=email on_close=move |sent: bool| { invite.set(None); if sent { l.reload(); } }/> })}
        {move || edit.get().map(|u| view! { <UserDialog user=u on_close=move |saved: bool| { edit.set(None); if saved { l.reload(); } }/> })}
    }
}

fn remove_user(u: &Value, done: impl Fn() + Copy + Send + Sync + 'static) {
    let email = s(&u["user"], "email");
    let text = if s(u, "status") == "invited" {
        format!("Cancel the invitation of {email}? The link that was sent stops working.")
    } else if u["hasPersonalWorkspace"] == true {
        format!(
            "Remove {email} from the organization? This person loses every shared workspace but keeps a personal workspace and can still sign in. To block the account, choose Edit, then Inactive."
        )
    } else {
        format!("Remove {email} from the organization? This person can no longer sign in.")
    };
    remove(
        "Remove User",
        text,
        "Remove",
        format!("/organizationuser?userId={}", s(u, "userId")),
        "User removed from organization successfully",
        done,
    );
}

#[component]
fn UserDialog(user: Value, #[prop(into)] on_close: Callback<bool>) -> impl IntoView {
    let t = toasts();
    let id = StoredValue::new(s(&user, "userId"));
    let status = RwSignal::new(s(&user, "status"));
    let options = Signal::derive(|| {
        vec![
            Opt::new("active", "Active"),
            Opt::new("disable", "Inactive"),
        ]
    });
    let save = move |_| {
        let body = json!({"userId": id.get_value(), "status": status.get_untracked()});
        api::spawn(async move {
            match api::put("/organizationuser", body).await {
                Ok(_) => {
                    t.ok("User Details Updated");
                    on_close.run(true);
                }
                Err(e) => t.error(e),
            }
        });
    };
    view! {
        <Dialog title="Edit User" size="sm" on_close=move |()| on_close.run(false) footer=move || view! { <button class="btn text" on:click=move |_| on_close.run(false)>"Cancel"</button><button class="btn primary" on:click=save>"Save"</button> }>
            <p><b>{s(&user["user"], "email")}</b><br/><span class="muted">{s(&user["user"], "name")}</span></p>
            <Field label="Account Status" required=true help="An inactive user is signed out at once and cannot sign in, not even to a personal workspace."><Select value=status options=options label="Account Status" on_change=move |v| status.set(v)/></Field>
        </Dialog>
    }
}

// ------------------------------------------------------------------ invitations

/// `workspace` fixes the workspace; otherwise it is chosen among those of the user.
#[component]
fn InviteDialog(
    #[prop(optional)] email: String,
    #[prop(optional)] workspace: Option<(String, String)>,
    #[prop(into)] on_close: Callback<bool>,
) -> impl IntoView {
    let t = toasts();
    let again = !email.is_empty();
    let emails = RwSignal::new(if again { vec![email] } else { vec![] });
    let typed = RwSignal::new(String::new());
    let fixed = workspace.is_some();
    let spaces = StoredValue::new(match workspace {
        Some((id, name)) => vec![Opt::new(id, name)],
        None => session().workspaces(true),
    });
    let first = session().active_workspace();
    let (ws, role) = (
        RwSignal::new(spaces.with_value(|l| {
            l.iter()
                .find(|o| o.name == first)
                .or(l.first())
                .map(|o| o.name.clone())
                .unwrap_or_default()
        })),
        RwSignal::new(String::new()),
    );
    let personal = RwSignal::new(false);
    let busy = RwSignal::new(false);
    let results = RwSignal::new(Vec::<(String, Result<String, String>)>::new());
    let sent = StoredValue::new(false);
    let l = Loader::new(|| "/role?assignable=true".into());
    let roles = Signal::derive(move || {
        std::iter::once(Opt::new("", "Select a role"))
            .chain(l.rows().iter().map(|r| Opt::new(s(r, "id"), s(r, "name"))))
            .collect::<Vec<_>>()
    });
    // Addresses end with Enter, a comma, a semicolon or a space.
    let take = move || {
        // The field also loses the focus when the dialog closes: its signals are then gone.
        let Some(text) = typed.try_get_untracked() else {
            return;
        };
        let parts: Vec<String> = text
            .split([',', ';', ' ', '\n', '\t'])
            .map(|p| p.trim().to_lowercase())
            .filter(|p| !p.is_empty())
            .collect();
        emails.update(|l| {
            for p in parts {
                if !l.contains(&p) {
                    l.push(p);
                }
            }
        });
        typed.set(String::new());
    };
    let send = move |_| {
        take();
        busy.set(true);
        let (ws, role, personal) = (
            ws.get_untracked(),
            role.get_untracked(),
            personal.get_untracked(),
        );
        api::spawn(async move {
            let mut out = vec![];
            let (mut shown, mut mailed) = (false, false);
            for e in emails.get_untracked() {
                let body = json!({"user": {"email": e}, "workspace": {"id": ws}, "role": {"id": role}, "personalWorkspace": personal});
                out.push(match api::post("/account/invite", body).await {
                    Ok(r) => {
                        sent.try_set_value(true);
                        let link = s(&r, "inviteLink");
                        shown |= !link.is_empty();
                        mailed |= r["emailSent"] == true;
                        (e, Ok(link))
                    }
                    Err(x) => {
                        shown = true;
                        (e, Err(x.message))
                    }
                });
            }
            if busy.try_set(false).is_some() {
                return;
            }
            if shown {
                results.set(out);
            } else {
                t.ok(if mailed {
                    "Invite sent successfully"
                } else {
                    "User added to the workspace"
                });
                on_close.run(true);
            }
        });
    };
    let close = move |_| on_close.run(sent.get_value());
    // `Dialog` draws its footer once: the part that changes follows the results itself.
    let buttons = move || {
        if results.with(Vec::is_empty) {
            view! {
                <button class="btn text" on:click=close>"Cancel"</button>
                <button class="btn primary" disabled=move || busy.get() || (emails.with(Vec::is_empty) && typed.with(|t| t.trim().is_empty())) || role.with(String::is_empty) || ws.with(String::is_empty) on:click=send>{move || if busy.get() { "Sending..." } else { "Send Invite" }}</button>
            }.into_any()
        } else {
            view! { <button class="btn primary" on:click=close>"Done"</button> }.into_any()
        }
    };
    let footer = move || view! { {buttons} };
    let form = move || {
        view! {
            <div class="field"><span class="lbl">"Select Users"<span class="req">" *"</span></span>
                <div class="row wrap">{move || emails.get().into_iter().map(|e| { let x = e.clone(); view! { <span class="chip">{e}{(!again).then(|| { let x = x.clone(); view! { <button type="button" class="ib sm" aria-label=format!("Remove {x}") on:click=move |_| emails.update(|l| l.retain(|y| *y != x))>{icon("x")}</button> } })}</span> } }).collect_view()}</div>
                {(!again).then(|| view! { <input class="input" type="email" multiple aria-label="Email addresses" placeholder="name@example.com, then Enter" prop:value=move || typed.get() on:input=move |e| { let v = event_target_value(&e); let done = v.contains([',', ';', ' ']); typed.set(v); if done { take(); } } on:blur=move |_| take()
                    on:keydown=move |e| if matches!(e.key().as_str(), "Enter" | "," | ";" | " ") { e.prevent_default(); take(); }/> })}
            </div>
            {if fixed {
                view! { <div><div class="lbl">"Workspace"</div><b>{spaces.with_value(|l| l[0].label.clone())}</b></div> }.into_any()
            } else {
                view! { <Field label="Workspace" required=true><Select value=ws options=Signal::derive(move || spaces.get_value()) label="Workspace" on_change=move |v| ws.set(v)/></Field> }.into_any()
            }}
            <Field label="Role to Assign" required=true help="Roles are created in the Roles page. The role member only reads."><Select value=role options=roles label="Role to Assign" on_change=move |v| role.set(v)/></Field>
            <label class="chk"><input type="checkbox" prop:checked=move || personal.get() on:change=move |_| personal.update(|p| *p = !*p)/><span>"Also give a personal workspace"<br/><span class="small muted">"A private workspace where this person can create everything."</span></span></label>
            <div class="alert"><span>"Somebody who can create or run agentflows can run commands on this computer, through the tools of the agents. Invite only people you trust."</span></div>
        }
    };
    let outcome = move || {
        let l = results.get();
        let links = l
            .iter()
            .any(|(_, r)| r.as_ref().is_ok_and(|x| !x.is_empty()));
        let local = l.iter().any(|(_, r)| {
            r.as_ref()
                .is_ok_and(|x| x.contains("://127.0.0.1") || x.contains("://localhost"))
        });
        view! {
            {links.then(|| view! { <div class="alert info"><span>"This server does not send e-mails. Copy each link and give it to the person yourself: it opens the account, works once and is not shown again."</span></div> })}
            {local.then(|| view! { <div class="alert"><span>"These links only open on this computer. To give access from other computers, run VibeFlow as a web server and set APP_URL to its public address."</span></div> })}
            {l.into_iter().map(|(email, r)| view! {
                <div><b>{email}</b>{match r {
                    Ok(link) if link.is_empty() => view! { <div class="small">"Added to the workspace"</div> }.into_any(),
                    Ok(link) => { let x = link.clone(); view! { <div class="row"><input class="input mono" readonly aria-label="Invitation link" prop:value=link/>{copy_button(move || x.clone(), "Copy")}</div> }.into_any() }
                    Err(e) => view! { <div class="small err">{e}</div> }.into_any(),
                }}</div>
            }).collect_view()}
        }
    };
    view! {
        <Dialog title=if again { "Invite Again" } else { "Invite Users" } on_close=move |()| on_close.run(sent.get_value()) footer=footer>
            {move || if results.with(Vec::is_empty) { form().into_any() } else { outcome().into_any() }}
        </Dialog>
    }
}

// ------------------------------------------------------------------ workspaces

#[component]
pub fn Workspaces() -> impl IntoView {
    let search = RwSignal::new(String::new());
    let dialog = RwSignal::new(None::<Value>);
    let l = Loader::new(|| "/workspace".into());
    let u = session();
    let done = move || {
        l.reload();
        // The list of the header changes too.
        u.refresh();
    };
    let row = move |r: Value| {
        let (a, b) = (r.clone(), r.clone());
        let current = s(&r, "id") == u.active_workspace();
        let default = r["isOrgDefault"] == true;
        let removable = r["canDelete"] == true;
        let why = if default {
            "The Default Workspace cannot be deleted"
        } else if current {
            "Switch to another workspace before deleting this one"
        } else if !removable {
            "Remove the other users from the workspace first"
        } else {
            "Delete"
        };
        view! {
            <tr><td><div class="row wrap"><a href=format!("/workspace-users/{}", s(&r, "id"))><b>{s(&r, "name")}</b></a>{current.then(|| view! { <span class="chip ok">"Current"</span> })}</div></td><td>{s(&r, "description")}</td><td>{r["userCount"].as_u64().unwrap_or(0)}</td><td>{dom::date(&r["updatedDate"])}</td>
            <td class="act">
                <a class="ib sm" title="Workspace Users" aria-label="Workspace Users" href=format!("/workspace-users/{}", s(&r, "id"))>{icon("users")}</a>
                {u.can("workspace:update").then(|| view! { <button class="ib sm" title="Edit" aria-label="Edit" on:click=move |_| dialog.set(Some(a.clone()))>{icon("edit")}</button> })}
                {u.can("workspace:delete").then(|| view! { <button class="ib sm danger" title=why aria-label="Delete" disabled=!removable on:click=move |_| remove("Delete Workspace", format!("Delete workspace {} with everything it contains: agentflows, conversations, executions, credentials, tools, document stores, notes and skills? This cannot be undone.", s(&b, "name")), "Delete", format!("/workspace/{}", s(&b, "id")), "Workspace deleted", done)>{icon("trash")}</button> })}
            </td></tr>
        }
    };
    view! {
        <Header title="Workspaces" description="Separate areas with their own agentflows, credentials and users" search=search>
            {u.can("workspace:create").then(|| view! { <button class="btn primary" on:click=move |_| dialog.set(Some(json!({})))>{icon("plus")}"Add New"</button> })}
        </Header>
        {move || l.state().unwrap_or_else(|| {
            let q = search.get().to_lowercase();
            let rows: Vec<Value> = l.rows().into_iter().filter(|r| contains(s(r, "name"), &q)).collect();
            if rows.is_empty() {
                return view! { <Empty icon_name="users" text="No Workspaces Yet"/> }.into_any();
            }
            view! { <div class="tw"><table><thead><tr><th>"Name"</th><th>"Description"</th><th>"Users"</th><th>"Last Updated"</th><th></th></tr></thead><tbody>{rows.into_iter().map(row).collect_view()}</tbody></table></div> }.into_any()
        })}
        {move || dialog.get().map(|w| view! { <WorkspaceDialog workspace=w on_close=move |saved: bool| { dialog.set(None); if saved { done(); } }/> })}
    }
}

#[component]
fn WorkspaceDialog(workspace: Value, #[prop(into)] on_close: Callback<bool>) -> impl IntoView {
    let t = toasts();
    let id = StoredValue::new(s(&workspace, "id"));
    let new = id.with_value(String::is_empty);
    let fixed = workspace["isOrgDefault"] == true;
    let (name, description) = (
        RwSignal::new(s(&workspace, "name")),
        RwSignal::new(s(&workspace, "description")),
    );
    let busy = RwSignal::new(false);
    let save = move |_| {
        busy.set(true);
        let body = json!({"id": id.get_value(), "name": name.get_untracked().trim(), "description": description.get_untracked()});
        api::spawn(async move {
            let r = if new {
                api::post("/workspace", body).await
            } else {
                api::put("/workspace", body).await
            };
            busy.try_set(false);
            match r {
                Ok(_) => {
                    t.ok(if new {
                        "New Workspace added"
                    } else {
                        "Workspace saved"
                    });
                    on_close.run(true);
                }
                Err(e) => t.error(e),
            }
        });
    };
    view! {
        <Dialog title=if new { "Add Workspace" } else { "Edit Workspace" } size="sm" on_close=move |()| on_close.run(false) footer=move || view! { <button class="btn text" on:click=move |_| on_close.run(false)>"Cancel"</button><button class="btn primary" disabled=move || busy.get() || name.with(|n| n.trim().is_empty()) on:click=save>{if new { "Add" } else { "Save" }}</button> }>
            {if fixed {
                view! { <div><div class="lbl">"Name"</div><b>{name.get_untracked()}</b></div> }.into_any()
            } else {
                view! { <Field label="Name" required=true><Text value=name/></Field> }.into_any()
            }}
            <Field label="Description"><Text value=description/></Field>
        </Dialog>
    }
}

#[component]
pub fn WorkspaceUsers() -> impl IntoView {
    let params = use_params_map();
    let id = Memo::new(move |_| params.with(|p| p.get("id").unwrap_or_default()));
    let search = RwSignal::new(String::new());
    let add = RwSignal::new(false);
    let edit = RwSignal::new(None::<Value>);
    let l = Loader::new(move || format!("/workspaceuser?workspaceId={}", api::enc(&id.get())));
    let get = move |k: &'static str| {
        l.data
            .with(|d| d.as_ref().map(|d| d[k].clone()).unwrap_or_default())
    };
    let row = move |r: Value, can_add: bool, can_remove: bool| {
        let (a, b) = (r.clone(), r.clone());
        let editable = r["editable"] == true;
        let owner = r["isOrgOwner"] == true;
        view! {
            <tr><td><div class="row wrap"><b>{s(&r["user"], "email")}</b>{owner.then(|| view! { <span class="chip">"ORGANIZATION OWNER"</span> })}</div><div class="small muted">{s(&r["user"], "name")}</div></td>
            <td>{s(&r["role"], "name")}</td><td>{state_chip(&s(&r, "status"))}</td><td>{last_login(&r)}</td>
            <td class="act">
                {(editable && can_add).then(|| view! { <button class="ib sm" title="Change Role" aria-label="Change Role" on:click=move |_| edit.set(Some(a.clone()))>{icon("edit")}</button> })}
                {(editable && can_remove).then(|| view! { <button class="ib sm danger" title="Remove" aria-label="Remove" on:click=move |_| remove("Remove User", format!("Remove {} from this workspace?", s(&b["user"], "email")), "Remove", format!("/workspaceuser?workspaceId={}&userId={}", s(&b, "workspaceId"), s(&b, "userId")), "User removed from workspace", move || l.reload())>{icon("trash")}</button> })}
            </td></tr>
        }
    };
    view! {
        <p><a href="/workspaces">"← Workspaces"</a></p>
        {move || { let w = get("workspace"); let can = get("permissions")["add"] == true; view! {
            <Header title=if w.is_null() { "Workspace Users".to_string() } else { format!("{}: Workspace Users", s(&w, "name")) } description=s(&w, "description") search=search>
                {can.then(|| view! { <button class="btn primary" on:click=move |_| add.set(true)>{icon("plus")}"Add User"</button> })}
            </Header>
        } }}
        {move || l.state().unwrap_or_else(|| {
            let q = search.get().to_lowercase();
            let p = get("permissions");
            let rows: Vec<Value> = list(&get("members")).into_iter().filter(|r| contains(s(&r["user"], "name"), &q) || contains(s(&r["user"], "email"), &q)).collect();
            if rows.is_empty() {
                return view! { <Empty icon_name="users" text="No Assigned Users Yet"/> }.into_any();
            }
            view! { <div class="tw"><table><thead><tr><th>"Email / Name"</th><th>"Role"</th><th>"Status"</th><th>"Last Login"</th><th></th></tr></thead><tbody>{rows.into_iter().map(|r| row(r, p["add"] == true, p["remove"] == true)).collect_view()}</tbody></table></div> }.into_any()
        })}
        {move || add.get().then(|| { let w = l.data.with_untracked(|d| d.as_ref().map(|d| d["workspace"].clone()).unwrap_or_default()); view! { <InviteDialog workspace=(s(&w, "id"), s(&w, "name")) on_close=move |sent: bool| { add.set(false); if sent { l.reload(); } }/> } })}
        {move || edit.get().map(|m| view! { <MemberDialog member=m on_close=move |saved: bool| { edit.set(None); if saved { l.reload(); } }/> })}
    }
}

#[component]
fn MemberDialog(member: Value, #[prop(into)] on_close: Callback<bool>) -> impl IntoView {
    let t = toasts();
    let role = RwSignal::new(s(&member, "roleId"));
    let l = Loader::new(|| "/role?assignable=true".into());
    let options = Signal::derive(move || {
        l.rows()
            .iter()
            .map(|r| Opt::new(s(r, "id"), s(r, "name")))
            .collect::<Vec<_>>()
    });
    let email = s(&member["user"], "email");
    let member = StoredValue::new(member);
    let save = move |_| {
        let m = member.get_value();
        let body = json!({"workspaceId": m["workspaceId"], "userId": m["userId"], "roleId": role.get_untracked()});
        api::spawn(async move {
            match api::put("/workspaceuser", body).await {
                Ok(_) => {
                    t.ok("Workspace User Details Updated");
                    on_close.run(true);
                }
                Err(e) => t.error(e),
            }
        });
    };
    view! {
        <Dialog title="Change Role" size="sm" on_close=move |()| on_close.run(false) footer=move || view! { <button class="btn text" on:click=move |_| on_close.run(false)>"Cancel"</button><button class="btn primary" disabled=move || l.data.with(Option::is_none) on:click=save>"Save"</button> }>
            <p><b>{email}</b></p>
            <Field label="New Role to Assign" required=true><Select value=role options=options label="New Role to Assign" on_change=move |v| role.set(v)/></Field>
        </Dialog>
    }
}

/// Workspace of the session, in the header. Shown when there is a choice.
#[component]
pub fn WorkspaceSwitcher() -> impl IntoView {
    let u = session();
    let open = RwSignal::new(false);
    let busy = RwSignal::new(false);
    let choose = move |id: String| {
        open.set(false);
        if id == u.active_workspace() {
            return;
        }
        busy.set(true);
        api::spawn(async move {
            let path = format!("/workspace/switch?id={}", api::enc(&id));
            match api::post(&path, Value::Null).await {
                // Everything on the screen belongs to the previous workspace.
                Ok(_) => {
                    let _ = dom::window().location().set_href("/");
                }
                Err(e) => {
                    busy.try_set(false);
                    toasts().error(e);
                }
            }
        });
    };
    move || {
        let l = u.user.with(|_| u.workspaces(false));
        (l.len() > 1).then(|| {
            let now = u.active_workspace();
            let name = l.iter().find(|o| o.name == now).map(|o| o.label.clone()).unwrap_or_default();
            view! {
                <div style="position:relative;min-width:0">
                    <button class="btn outline" style="max-width:min(240px,40vw)" aria-haspopup="menu" aria-label=format!("Workspace: {name}") disabled=move || busy.get() on:click=move |_| open.update(|o| *o = !*o)><span class="ellipsis">{name.clone()}</span>{icon("down")}</button>
                    {move || { let l = l.clone(); let now = now.clone(); open.get().then(|| view! {
                        <div style="position:fixed;inset:0;z-index:50" on:click=move |_| open.set(false)></div>
                        <div class="menu" style="right:0;top:46px;width:260px" role="menu">
                            <div class="small muted" style="padding:6px 10px">"Switch Workspace"</div>
                            {l.into_iter().map(|o| { let on = o.name == now; let id = o.name.clone(); view! {
                                <button class="opt row" role="menuitemradio" aria-checked=on.to_string() on:click=move |_| choose(id.clone())><span class="grow ellipsis">{o.label}</span>{on.then(|| icon("check"))}</button>
                            } }).collect_view()}
                        </div>
                    }) }}
                </div>
            }
        })
    }
}

/// Chooses the workspaces that can use an item.
#[component]
pub fn ShareDialog(
    id: String,
    #[prop(into)] name: String,
    /// `credential` or `custom_template`.
    kind: &'static str,
    #[prop(into)] on_close: Callback<()>,
) -> impl IntoView {
    let t = toasts();
    let id = StoredValue::new(id);
    let chosen = RwSignal::new(Vec::<String>::new());
    let path = move || format!("/workspace/shared/{}", id.get_value());
    let l = Loader::new(move || format!("{}?itemType={kind}", path()));
    Effect::new(move |_| {
        chosen.set(
            l.rows()
                .iter()
                .filter(|r| r["shared"] == true)
                .map(|r| s(r, "workspaceId"))
                .collect(),
        )
    });
    let save = move |_| {
        let body = json!({"itemType": kind, "workspaceIds": chosen.get_untracked()});
        api::spawn(async move {
            match api::post(&path(), body).await {
                Ok(_) => {
                    t.ok("Items Shared Successfully");
                    on_close.run(());
                }
                Err(e) => t.error(e),
            }
        });
    };
    let help = if kind == "credential" {
        "The users of the chosen workspaces can use this credential in their agentflows. They can neither open, change nor delete it."
    } else {
        "The users of the chosen workspaces can use this template. They cannot delete it."
    };
    view! {
        <Dialog title=format!("Share {name}") on_close=on_close footer=move || view! { <button class="btn text" on:click=move |_| on_close.run(())>"Cancel"</button><button class="btn primary" disabled=move || l.rows().is_empty() on:click=save>"Share"</button> }>
            <p class="muted">{help}</p>
            {move || l.state().unwrap_or_else(|| {
                let rows = l.rows();
                if rows.is_empty() {
                    return view! { <p>"There is no other workspace to share with."</p> }.into_any();
                }
                rows.into_iter().map(|r| {
                    let w = StoredValue::new(s(&r, "workspaceId"));
                    let on = move || chosen.with(|c| w.with_value(|w| c.contains(w)));
                    let toggle = move |_| chosen.update(|c| { let w = w.get_value(); if c.contains(&w) { c.retain(|x| *x != w) } else { c.push(w) } });
                    view! { <label class="chk"><input type="checkbox" prop:checked=on on:change=toggle/>{s(&r, "workspaceName")}</label> }
                }).collect_view().into_any()
            })}
        </Dialog>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn permissions_that_open_the_pages() {
        let k = |l: &[&str]| l.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let tools = k(&["tools:view", "tools:create"]);
        assert_eq!(views("tools", &tools), k(&["tools:view"]));
        let t = k(&[
            "templates:marketplace",
            "templates:custom",
            "templates:custom-delete",
        ]);
        assert_eq!(views("templates", &t), t[..2]);
        assert!(views("admin", &k(&["users:manage"])).is_empty());
        assert_eq!(category_title("documentStores"), "Document Stores");
    }
}
