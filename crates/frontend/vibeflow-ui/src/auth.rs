//! Session of the user, sign-in, registration and account pages.

use crate::pages::account::provider_label;
use crate::ui::{Field, Header, Opt, Password, Text, toasts};
use crate::{api, dom};
use leptos::ev::SubmitEvent;
use leptos::prelude::*;
use leptos_router::hooks::{use_navigate, use_query_map};
use serde_json::{Value, json};
use vibeflow_core::permissions::has_any;

thread_local! {
    static SESSION: std::cell::Cell<Option<Session>> = const { std::cell::Cell::new(None) };
}

#[derive(Clone, Copy)]
pub struct Session {
    pub user: RwSignal<Option<Value>>,
    pub dark: RwSignal<bool>,
}

impl Session {
    pub fn provide() {
        let s = Self {
            user: RwSignal::new(None),
            dark: RwSignal::new(dom::store_get("isDarkMode").as_deref() != Some("false")),
        };
        Effect::new(move |_| {
            let dark = s.dark.get();
            dom::store_set("isDarkMode", if dark { "true" } else { "false" });
            if let Some(e) = dom::document().document_element() {
                let _ = e.set_attribute("data-theme", if dark { "dark" } else { "light" });
            }
        });
        SESSION.with(|c| c.set(Some(s)));
    }
    fn with<T>(self, f: impl FnOnce(&Value) -> T) -> T {
        self.user
            .with_untracked(|u| f(u.as_ref().unwrap_or(&Value::Null)))
    }
    /// Permissions of the user, `None` for the owner of the organization, who has all of them.
    pub fn can_all(self) -> Option<Vec<String>> {
        self.with(|u| {
            (u["isOrganizationAdmin"] != true).then(|| {
                let l = u["permissions"].as_array().into_iter().flatten();
                l.filter_map(Value::as_str).map(str::to_string).collect()
            })
        })
    }
    /// One of the permissions of the comma separated list is granted; an empty list asks nothing.
    pub fn can(self, permissions: &str) -> bool {
        permissions.is_empty() || self.can_all().is_none_or(|l| has_any(&l, permissions))
    }
    pub fn id(self) -> Option<String> {
        self.with(|u| u["id"].as_str().map(str::to_string))
    }
    pub fn active_workspace(self) -> String {
        self.with(|u| u["activeWorkspaceId"].as_str().unwrap_or("").to_string())
    }
    /// Workspaces of the user; `shared` leaves the personal one out.
    pub fn workspaces(self, shared: bool) -> Vec<Opt> {
        self.with(|u| {
            let l = u["assignedWorkspaces"].as_array().into_iter().flatten();
            l.map(|w| {
                Opt::new(
                    w["id"].as_str().unwrap_or(""),
                    w["name"].as_str().unwrap_or(""),
                )
            })
            .filter(|o| !shared || o.label != "Personal Workspace")
            .collect()
        })
    }
    /// Reads the user again, after a change of their workspaces.
    pub fn refresh(self) {
        api::spawn(async move {
            if let Ok(u) = api::get("/user/me").await {
                self.user.set(Some(u));
            }
        });
    }
}

/// The user does not have the permission: the button is hidden. The server checks it again.
pub fn denied(permissions: &str) -> bool {
    !session().can(permissions)
}

pub fn session() -> Session {
    SESSION
        .with(std::cell::Cell::get)
        .expect("provided by the application")
}

/// Same rule as the server: the message names what is missing.
pub fn password_problem(p: &str) -> Option<&'static str> {
    if p.chars().count() < 8 {
        Some("Password must be at least 8 characters")
    } else if !p.chars().any(char::is_lowercase) {
        Some("Password must contain at least one lowercase letter")
    } else if !p.chars().any(char::is_uppercase) {
        Some("Password must contain at least one uppercase letter")
    } else if !p.chars().any(|c| c.is_ascii_digit()) {
        Some("Password must contain at least one digit")
    } else if !p.chars().any(|c| !c.is_alphanumeric()) {
        Some("Password must contain at least one special character")
    } else {
        None
    }
}

#[component]
pub fn AuthForm(
    #[prop(into)] title: String,
    #[prop(into)] action: String,
    error: RwSignal<String>,
    busy: RwSignal<bool>,
    on_submit: Callback<()>,
    /// Shown under the button of the form.
    #[prop(optional, into)]
    after: ViewFn,
    children: Children,
) -> impl IntoView {
    view! {
        <div class="auth">
            <form on:submit=move |e: SubmitEvent| { e.prevent_default(); if !busy.get_untracked() { on_submit.run(()); } }>
                <div class="brand"><img src="/logo.png" alt=""/>"VibeFlow"</div>
                <h1>{title}</h1>
                {children()}
                {move || (!error.with(String::is_empty)).then(|| view! { <div class="alert bad" role="alert">{error.get()}</div> })}
                <button class="btn primary" type="submit" disabled=move || busy.get()>{action}</button>
                {move || after.run()}
            </form>
        </div>
    }
}

#[component]
pub fn SignIn() -> impl IntoView {
    let (email, password, error, busy) = (
        RwSignal::new(String::new()),
        RwSignal::new(String::new()),
        RwSignal::new(String::new()),
        RwSignal::new(false),
    );
    let query = use_query_map();
    // A refused sign-in of an identity provider comes back here.
    if let Some(e) = query.with_untracked(|q| q.get("error")) {
        error.set(e);
    }
    let providers = RwSignal::new(Vec::<String>::new());
    api::spawn(async move {
        if let Ok(v) = api::get("/loginmethod/default").await {
            let l = v["providers"].as_array().into_iter().flatten();
            providers.try_set(l.filter_map(|p| p.as_str().map(str::to_string)).collect());
        }
    });
    let sso = move || {
        providers.get().into_iter().map(|p| view! { <a class="btn outline" rel="external" href=format!("/api/v1/{p}/login")>{format!("Sign In With {}", provider_label(&p))}</a> }).collect_view()
    };
    let resend = move |_| {
        api::spawn(async move {
            let body = json!({"email": email.get_untracked()});
            match api::post("/account/resend-verification", body).await {
                Ok(_) => {
                    toasts().ok("Verification email sent. Check your inbox.");
                    error.try_set(String::new());
                }
                Err(e) => toasts().error(e),
            }
        });
    };
    let nav = use_navigate();
    let to_register = nav.clone();
    // A new installation starts with the creation of its account.
    api::spawn(async move {
        if let Ok(v) = api::post("/auth/resolve", json!({})).await
            && v["redirectUrl"] == "/organization-setup"
        {
            to_register("/register", Default::default());
        }
    });
    let submit = Callback::new(move |()| {
        busy.set(true);
        error.set(String::new());
        let next = query
            .with_untracked(|q| q.get("next"))
            .filter(|n| n.starts_with('/') && !n.starts_with("//"))
            .unwrap_or_else(|| "/".into());
        let nav = nav.clone();
        api::spawn(async move {
            match api::post(
                "/auth/login",
                json!({"email": email.get_untracked(), "password": password.get_untracked()}),
            )
            .await
            {
                Ok(u) => {
                    session().user.set(Some(u));
                    nav(&next, Default::default());
                }
                Err(e) => error.set(e.message),
            }
            busy.try_set(false);
        });
    });
    view! {
        <AuthForm after=sso title="Sign in" action="Login" error=error busy=busy on_submit=submit>
            <Field label="Email" required=true><Text value=email kind="email" name="username"/></Field>
            <Field label="Password" required=true><Password value=password on_input=move |v| password.set(v) autocomplete="current-password"/></Field>
            <p class="small"><a href="/forgot-password">"Forgot password?"</a></p>
            {move || error.with(|e| e == "User Email Unverified").then(|| view! { <button type="button" class="btn outline" on:click=resend>"Resend Verification Email"</button> })}
        </AuthForm>
    }
}

#[component]
pub fn Register() -> impl IntoView {
    let (name, email, password, again) = (
        RwSignal::new(String::new()),
        RwSignal::new(String::new()),
        RwSignal::new(String::new()),
        RwSignal::new(String::new()),
    );
    let (error, busy) = (RwSignal::new(String::new()), RwSignal::new(false));
    let nav = use_navigate();
    let s = session();
    // The link of an invitation.
    let token = StoredValue::new(
        use_query_map()
            .with_untracked(|q| q.get("token"))
            .unwrap_or_default(),
    );
    let invited = token.with_value(|t| !t.is_empty());
    let submit = Callback::new(move |()| {
        let p = password.get_untracked();
        if let Some(m) = password_problem(&p)
            .or((p != again.get_untracked()).then_some("Passwords do not match"))
        {
            return error.set(m.into());
        }
        busy.set(true);
        error.set(String::new());
        let nav = nav.clone();
        api::spawn(async move {
            match api::post("/account/register", json!({"user": {"name": name.get_untracked(), "email": email.get_untracked(), "credential": p, "tempToken": token.get_value()}})).await {
                Ok(u) => {
                    s.user.set(Some(u));
                    nav("/", Default::default());
                }
                Err(e) => error.set(e.message),
            }
            busy.try_set(false);
        });
    });
    view! {
        <AuthForm title=if invited { "Accept the invitation" } else { "Setup account" } action="Create account" error=error busy=busy on_submit=submit>
            <p class="muted">{if invited { "Use the e-mail address to which the invitation was sent." } else { "The account stays on this server. It protects your agentflows and credentials." }}</p>
            <Field label=if invited { "Name" } else { "Administrator name" } required=true><Text value=name name="name"/></Field>
            <Field label=if invited { "Email" } else { "Administrator email" } required=true><Text value=email kind="email" name="username"/></Field>
            <Field label="Password" required=true help="At least 8 characters, with a lowercase and an uppercase letter, a digit and a special character."><Password value=password on_input=move |v| password.set(v)/></Field>
            <Field label="Confirm password" required=true><Password value=again on_input=move |v| again.set(v)/></Field>
        </AuthForm>
    }
}

#[component]
pub fn Account() -> impl IntoView {
    let s = session();
    let user = s.user.get_untracked().unwrap_or_default();
    let name = RwSignal::new(user["name"].as_str().unwrap_or("").to_string());
    let email = RwSignal::new(user["email"].as_str().unwrap_or("").to_string());
    let (old, new, again) = (
        RwSignal::new(String::new()),
        RwSignal::new(String::new()),
        RwSignal::new(String::new()),
    );
    let t = toasts();
    let save = move |body: Value, message: &'static str| {
        api::spawn(async move {
            match api::put("/user/me", body).await {
                Ok(u) => {
                    if u["emailChangePending"] == true {
                        t.warn(format!(
                            "Open the link sent to {} to use the address {}",
                            u["email"].as_str().unwrap_or(""),
                            u["pendingEmail"].as_str().unwrap_or("")
                        ));
                    }
                    email.set(u["email"].as_str().unwrap_or("").to_string());
                    s.user.set(Some(u));
                    for f in [old, new, again] {
                        f.set(String::new());
                    }
                    t.ok(message);
                }
                Err(e) => t.error(e),
            }
        });
    };
    let change = move |_| {
        let p = new.get_untracked();
        match password_problem(&p)
            .or((p != again.get_untracked()).then_some("Passwords do not match"))
        {
            Some(m) => t.error(m),
            None => save(
                json!({"oldPassword": old.get_untracked(), "newPassword": p, "confirmPassword": p}),
                "Password updated",
            ),
        }
    };
    view! {
        <Header title="Account Settings"/>
        <div class="col" style="max-width:560px;gap:20px">
            <div class="card">
                <h2>"Profile"</h2>
                <Field label="Name" required=true><Text value=name/></Field>
                <Field label="Email" required=true help="When the server can send e-mails, the change is confirmed from the current address."><Text value=email kind="email"/></Field>
                <div class="row end"><button class="btn primary" on:click=move |_| save(json!({"name": name.get_untracked(), "email": email.get_untracked()}), "Profile updated")>"Save"</button></div>
            </div>
            <div class="card">
                <h2>"Security"</h2>
                <Field label="Current password" required=true><Password value=old on_input=move |v| old.set(v) autocomplete="current-password"/></Field>
                <Field label="New password" required=true><Password value=new on_input=move |v| new.set(v)/></Field>
                <Field label="Confirm new password" required=true><Password value=again on_input=move |v| again.set(v)/></Field>
                <div class="row end"><button class="btn primary" on:click=change>"Change password"</button></div>
            </div>
        </div>
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn password_rules() {
        assert!(super::password_problem("Abcdef1!").is_none());
        for bad in ["Ab1!", "abcdef1!", "ABCDEF1!", "Abcdefg!", "Abcdefg1"] {
            assert!(super::password_problem(bad).is_some(), "{bad}");
        }
    }
}
