//! Public account pages (verification, forgotten password, refusals) and the SSO configuration.

use crate::auth::{AuthForm, password_problem, session};
use crate::ui::{Field, Header, Loader, Password, Switch, Text, copy_button, icon, s, toasts};
use crate::{api, dom};
use leptos::prelude::*;
use leptos_router::hooks::{use_navigate, use_query_map};
use serde_json::{Value, json};

/// Parameter of the address of the page.
fn query(name: &'static str) -> String {
    use_query_map()
        .with_untracked(|q| q.get(name))
        .unwrap_or_default()
}

#[component]
fn Card(#[prop(into)] title: String, children: Children) -> impl IntoView {
    view! {
        <div class="auth"><form on:submit=move |e| e.prevent_default()>
            <div class="brand"><img src="/logo.png" alt=""/>"VibeFlow"</div>
            <h1>{title}</h1>
            {children()}
        </form></div>
    }
}

/// Page that only presents the token of a message to the server.
fn token_page(
    path: &'static str,
    title: &'static str,
    done: &'static str,
    failed: &'static str,
) -> impl IntoView {
    let result = RwSignal::new(None::<Result<(), String>>);
    let token = query("token");
    let nav = use_navigate();
    api::spawn(async move {
        let r = api::post(path, json!({"user": {"tempToken": token}})).await;
        let ok = r.is_ok();
        if result
            .try_set(Some(r.map(|_| ()).map_err(|e| e.message)))
            .is_some()
            || !ok
        {
            return;
        }
        session().user.set(None);
        // The message stays long enough to be read.
        dom::sleep(3000).await;
        if !result.is_disposed() {
            nav("/signin", Default::default());
        }
    });
    view! {
        <Card title="VibeFlow account">
            {move || match result.get() {
                None => view! { <div class="row" role="status"><span class="spin sm"></span>{title}</div> }.into_any(),
                Some(Ok(())) => view! { <div class="alert info" role="status">{done}</div> }.into_any(),
                Some(Err(e)) => view! { <div class="alert bad" role="alert"><span><b>{failed}</b><br/>{e}</span></div> }.into_any(),
            }}
            <a href="/signin">"Back to Login"</a>
        </Card>
    }
}

#[component]
pub fn Verify() -> impl IntoView {
    token_page(
        "/account/verify",
        "Verifying Email...",
        "Email Verified Successfully.",
        "Verification Failed.",
    )
}

#[component]
pub fn ConfirmEmailChange() -> impl IntoView {
    token_page(
        "/account/confirm-email-change",
        "Confirming Email Change...",
        "Email changed successfully. Sign in with your new address.",
        "Email Change Failed.",
    )
}

#[component]
pub fn ForgotPassword() -> impl IntoView {
    let email = RwSignal::new(String::new());
    let (error, busy, sent) = (
        RwSignal::new(String::new()),
        RwSignal::new(false),
        RwSignal::new(false),
    );
    let submit = Callback::new(move |()| {
        busy.set(true);
        error.set(String::new());
        api::spawn(async move {
            let body = json!({"user": {"email": email.get_untracked().trim()}});
            match api::post("/account/forgot-password", body).await {
                Ok(_) => {
                    sent.try_set(true);
                }
                Err(e) => {
                    error.try_set(e.message);
                }
            }
            busy.try_set(false);
        });
    });
    view! {
        <AuthForm title="Forgot Password?" action="Send Reset Password Instructions" error=error busy=busy on_submit=submit>
            <Field label="Email" required=true><Text value=email kind="email" name="username" placeholder="user@company.com"/></Field>
            <p class="small muted">"If you forgot the email you used for signing up, please contact your administrator."</p>
            {move || sent.get().then(|| view! { <div class="alert info" role="status">"If this address has an account, the instructions were sent to it."</div> })}
            <p class="row between small"><a href="/reset-password">"I have a reset token"</a><a href="/signin">"Back to Login"</a></p>
        </AuthForm>
    }
}

#[component]
pub fn ResetPassword() -> impl IntoView {
    let (email, token) = (RwSignal::new(String::new()), RwSignal::new(query("token")));
    let (password, again) = (RwSignal::new(String::new()), RwSignal::new(String::new()));
    let (error, busy) = (RwSignal::new(String::new()), RwSignal::new(false));
    let nav = use_navigate();
    let submit = Callback::new(move |()| {
        let p = password.get_untracked();
        if let Some(m) =
            password_problem(&p).or((p != again.get_untracked()).then_some("Passwords don't match"))
        {
            return error.set(m.into());
        }
        busy.set(true);
        error.set(String::new());
        let nav = nav.clone();
        api::spawn(async move {
            let body = json!({"user": {"email": email.get_untracked().trim(), "tempToken": token.get_untracked().trim(), "password": p}});
            match api::post("/account/reset-password", body).await {
                Ok(_) => {
                    session().user.set(None);
                    toasts().ok("Password reset successful");
                    nav("/signin", Default::default());
                }
                Err(e) => {
                    error.try_set(e.message);
                }
            }
            busy.try_set(false);
        });
    });
    view! {
        <AuthForm title="Reset Password" action="Update Password" error=error busy=busy on_submit=submit>
            <Field label="Email" required=true><Text value=email kind="email" name="username" placeholder="user@company.com"/></Field>
            <Field label="Reset Token" required=true help="Paste in the reset token."><Text value=token name="token"/></Field>
            <Field label="New Password" required=true help="At least 8 characters, with a lowercase and an uppercase letter, a digit and a special character."><Password value=password on_input=move |v| password.set(v)/></Field>
            <Field label="Confirm Password" required=true><Password value=again on_input=move |v| again.set(v)/></Field>
            <p class="small"><a href="/signin">"Back to Login"</a></p>
        </AuthForm>
    }
}

#[component]
pub fn Unauthorized() -> impl IntoView {
    view! {
        <Card title="403 Forbidden">
            <p>"You do not have permission to access this page."</p>
            <a class="btn primary" href="/">"Back to Home"</a>
        </Card>
    }
}

#[component]
pub fn RateLimited() -> impl IntoView {
    let wait = query("retryAfter").parse::<u32>().unwrap_or(60);
    view! {
        <Card title="429 Too Many Requests">
            <p>{format!("You have made too many requests in a short period of time. Please wait {wait}s before trying again.")}</p>
            <a class="btn primary" href="/">"Back to Home"</a>
        </Card>
    }
}

/// Return of the identity provider: the session is open, its profile is read once.
#[component]
pub fn SsoSuccess() -> impl IntoView {
    let error = RwSignal::new(false);
    let token = query("token");
    let nav = use_navigate();
    api::spawn(async move {
        match api::get(&format!("/auth/sso-success?token={}", api::enc(&token))).await {
            Ok(u) => {
                session().user.set(Some(u));
                let options = leptos_router::NavigateOptions {
                    replace: true,
                    ..Default::default()
                };
                nav("/", options);
            }
            Err(_) => {
                error.try_set(true);
            }
        }
    });
    view! {
        <Card title="Sign in">
            {move || if error.get() {
                view! { <div class="alert bad" role="alert">"This sign-in has expired. Try again."</div><a href="/signin">"Back to Login"</a> }.into_any()
            } else {
                view! { <div class="row" role="status"><span class="spin sm"></span>"Signing in…"</div> }.into_any()
            }}
        </Card>
    }
}

// ------------------------------------------------------------------ SSO configuration

/// `(name on the server, tab, name on the test button, first field)`
type Provider = (
    &'static str,
    &'static str,
    &'static str,
    Option<(&'static str, &'static str)>,
);
const PROVIDERS: [Provider; 4] = [
    (
        "azure",
        "Microsoft",
        "Azure",
        Some(("tenantID", "Tenant ID")),
    ),
    ("google", "Google", "Google", None),
    ("auth0", "Auth0", "Auth0", Some(("domain", "Auth0 Domain"))),
    ("github", "Github", "Github", None),
];

pub fn provider_label(name: &str) -> &'static str {
    PROVIDERS
        .iter()
        .find(|p| p.0 == name)
        .map(|p| p.1)
        .unwrap_or("SSO")
}

/// Element of a list of the answer whose `key` is `name`.
fn entry(d: &Option<Value>, list: &str, key: &str, name: &str) -> Value {
    d.as_ref()
        .and_then(|d| d[list].as_array())
        .and_then(|a| a.iter().find(|p| p[key] == name))
        .cloned()
        .unwrap_or(Value::Null)
}

#[component]
pub fn SsoConfig() -> impl IntoView {
    let tab = RwSignal::new(0usize);
    let l = Loader::new(|| "/loginmethod".into());
    let row = move |i: usize| {
        l.data
            .with(|d| entry(d, "providers", "name", PROVIDERS[i].0))
    };
    let callback = move |i: usize| {
        l.data.with(|d| {
            s(
                &entry(d, "callbacks", "providerName", PROVIDERS[i].0),
                "callbackURL",
            )
        })
    };
    view! {
        <Header title="Configure SSO" description="Sign-in with the accounts of an identity provider. Only people who already have an account here can enter.">{()}</Header>
        {move || l.state().unwrap_or_else(|| view! {
            <div class="tabs" role="tablist">
                {PROVIDERS.into_iter().enumerate().map(|(i, p)| { let on = row(i)["status"] == "enable"; view! {
                    <button role="tab" class:on=move || tab.get() == i aria-selected=move || (tab.get() == i).to_string() on:click=move |_| tab.set(i)>{p.1}{on.then(|| view! { <span class="dot" title="Enabled" aria-label="Enabled"></span> })}</button>
                } }).collect_view()}
            </div>
            {move || { let i = tab.get(); view! { <ProviderForm index=i row=row(i) callback=callback(i) on_saved=move |()| l.reload()/> } }}
        }.into_any())}
    }
}

#[component]
fn ProviderForm(
    index: usize,
    row: Value,
    callback: String,
    #[prop(into)] on_saved: Callback<()>,
) -> impl IntoView {
    // The server keeps the stored secret when it receives this text.
    const HIDDEN: &str = "********";
    let t = toasts();
    let (name, tab, short, extra) = PROVIDERS[index];
    let c = &row["config"];
    let first = RwSignal::new(extra.map(|e| s(c, e.0)).unwrap_or_default());
    let id = RwSignal::new(s(c, "clientID"));
    let known = if s(c, "clientID").is_empty() {
        ""
    } else {
        HIDDEN
    };
    let secret = RwSignal::new(known.to_string());
    let on = RwSignal::new(row["status"] == "enable");
    let busy = RwSignal::new(false);
    let config = move || {
        let mut c = json!({"clientID": id.get_untracked().trim(), "clientSecret": secret.get_untracked().trim()});
        if let Some((k, _)) = extra {
            c[k] = json!(first.get_untracked().trim());
        }
        c
    };
    let test = move |_| {
        busy.set(true);
        let body = json!({"providerName": name, "config": config()});
        api::spawn(async move {
            let failed = match api::post("/loginmethod/test", body).await {
                Ok(v) => s(&v, "error"),
                Err(e) => e.message,
            };
            if failed.is_empty() {
                t.ok(format!("{tab} SSO Configuration is Valid!"));
            } else {
                t.error(format!(
                    "Failed to verify {tab} SSO Configuration. {failed}"
                ));
            }
            busy.try_set(false);
        });
    };
    let save = move |_| {
        busy.set(true);
        let status = if on.get_untracked() {
            "enable"
        } else {
            "disable"
        };
        let body =
            json!({"providers": [{"providerName": name, "config": config(), "status": status}]});
        api::spawn(async move {
            match api::put("/loginmethod", body).await {
                Ok(_) => {
                    t.ok("SSO Configuration Updated!");
                    on_saved.run(());
                }
                Err(e) => t.error(format!("Failed to update SSO Configuration. {e}")),
            }
            busy.try_set(false);
        });
    };
    let copied = callback.clone();
    view! {
        <div class="card" style="max-width:640px">
            {extra.map(|(_, label)| view! { <Field label=label required=true><Text value=first/></Field> })}
            <Field label="Client ID" required=true><Text value=id/></Field>
            <Field label="Client Secret" required=true><Password value=secret on_input=move |v| secret.set(v) autocomplete="off"/></Field>
            <Field label="Callback URL" help="Declare this address at the provider."><div class="row"><input class="input mono" readonly prop:value=callback/>{copy_button(move || copied.clone(), "Copy")}</div></Field>
            <div class="row between"><b>"Enable SSO Login"</b><Switch checked=on label="Enable SSO Login" on_change=move |v| on.set(v)/></div>
            <div class="row end"><button class="btn outline" disabled=move || busy.get() on:click=test>{format!("Test {short} Configuration")}</button><button class="btn primary" disabled=move || busy.get() on:click=save>{icon("save")}"Save"</button></div>
        </div>
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn provider_names() {
        assert_eq!(super::provider_label("azure"), "Microsoft");
        assert_eq!(super::provider_label("other"), "SSO");
    }
}
