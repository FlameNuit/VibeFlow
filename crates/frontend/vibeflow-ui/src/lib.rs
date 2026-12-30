//! VibeFlow web interface, and the chat widget that other sites show (`widget`).

mod api;
mod audio;
mod auth;
mod canvas;
mod chat;
mod dom;
mod folders;
mod html;
mod layout;
mod look;
mod pages;
mod tasks;
mod ui;
mod voice;
pub mod widget;

use layout::{Guard, Home, Shell};
use leptos::prelude::*;
use leptos_router::components::{Redirect, Route, Router, Routes};
use leptos_router::path;
use pages::*;
use ui::{Confirm, ConfirmHost, ToastHost, Toasts};

/// Page with the header and the side bar.
macro_rules! page {
    ($v:expr) => {
        || view! { <Guard><Shell>{$v}</Shell></Guard> }
    };
}

#[component]
fn App() -> impl IntoView {
    Toasts::provide();
    Confirm::provide();
    auth::Session::provide();
    view! {
        <Router>
            <Routes fallback=|| view! { <div class="auth"><form><h1>"Page not found"</h1><a href="/">"Back to VibeFlow"</a></form></div> }>
                <Route path=path!("/") view=|| view! { <Guard><Home/></Guard> }/>
                <Route path=path!("/signin") view=auth::SignIn/>
                <Route path=path!("/login") view=|| view! { <Redirect path="/signin"/> }/>
                <Route path=path!("/register") view=auth::Register/>
                <Route path=path!("/verify") view=account::Verify/>
                <Route path=path!("/confirm-email-change") view=account::ConfirmEmailChange/>
                <Route path=path!("/forgot-password") view=account::ForgotPassword/>
                <Route path=path!("/reset-password") view=account::ResetPassword/>
                <Route path=path!("/unauthorized") view=account::Unauthorized/>
                <Route path=path!("/rate-limited") view=account::RateLimited/>
                <Route path=path!("/sso-success") view=account::SsoSuccess/>
                <Route path=path!("/sso-config") view=page!(account::SsoConfig())/>
                <Route path=path!("/chatbot") view=page!(chatbot::ChatBot())/>
                <Route path=path!("/chatbot/s/:session") view=page!(chatbot::ChatBot())/>
                <Route path=path!("/chatbot/:id") view=chat::PublicChat/>
                <Route path=path!("/agentflows") view=page!(agentflows::Agentflows())/>
                <Route path=path!("/executions") view=page!(executions::Executions())/>
                <Route path=path!("/execution/:id") view=executions::PublicExecution/>
                <Route path=path!("/marketplaces") view=page!(marketplaces::Marketplaces())/>
                <Route path=path!("/tools") view=page!(tools::Tools())/>
                <Route path=path!("/document-stores") view=page!(docstores::Stores())/>
                <Route path=path!("/document-stores/chunks/:id/:file") view=page!(docstores::Chunks())/>
                <Route path=path!("/document-stores/vector/:id") view=page!(docstores::VectorPage())/>
                <Route path=path!("/document-stores/query/:id") view=page!(docstores::QueryPage())/>
                <Route path=path!("/document-stores/:id/:name") view=page!(docstores::LoaderPage())/>
                <Route path=path!("/document-stores/:id") view=page!(docstores::Detail())/>
                <Route path=path!("/credentials") view=page!(credentials::Credentials())/>
                <Route path=path!("/variables") view=page!(simple::Variables())/>
                <Route path=path!("/apikey") view=page!(simple::ApiKeys())/>
                <Route path=path!("/notes") view=page!(notes::Notes())/>
                <Route path=path!("/notes/*path") view=page!(notes::Notes())/>
                <Route path=path!("/datasets") view=page!(datasets::Datasets())/>
                <Route path=path!("/dataset_rows/:id") view=page!(datasets::DatasetRows())/>
                <Route path=path!("/evaluators") view=page!(evaluators::Evaluators())/>
                <Route path=path!("/evaluations") view=page!(evaluations::Evaluations())/>
                <Route path=path!("/evaluation_results/:id") view=page!(evaluations::EvaluationResult())/>
                <Route path=path!("/login-activity") view=page!(simple::LoginActivity())/>
                <Route path=path!("/roles") view=page!(team::Roles())/>
                <Route path=path!("/users") view=page!(team::Users())/>
                <Route path=path!("/workspaces") view=page!(team::Workspaces())/>
                <Route path=path!("/workspace-users/:id") view=page!(team::WorkspaceUsers())/>
                <Route path=path!("/logs") view=page!(simple::Logs())/>
                <Route path=path!("/admin/queues") view=page!(simple::Queues())/>
                <Route path=path!("/account") view=page!(auth::Account())/>
                <Route path=path!("/v2/agentcanvas") view=|| view! { <Guard><canvas::CanvasPage/></Guard> }/>
                <Route path=path!("/v2/agentcanvas/:id") view=|| view! { <Guard><canvas::CanvasPage/></Guard> }/>
                <Route path=path!("/v2/marketplace/:id") view=|| view! { <Guard><canvas::TemplatePage/></Guard> }/>
            </Routes>
        </Router>
        <ConfirmHost/>
        <ToastHost/>
    }
}

/// Starts the application in the page.
pub fn start() {
    console_error_panic_hook::set_once();
    mount_to_body(App);
}
