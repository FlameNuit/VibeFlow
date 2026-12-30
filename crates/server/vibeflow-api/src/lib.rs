//! HTTP API of VibeFlow (`/api/v1`).

mod account;
pub mod auth;
mod browser;
mod chatbot;
mod cluster;
mod companions;
mod compat;
mod crud;
mod custom_tools;
mod datasets;
mod docstore;
pub mod error;
mod evaluations;
mod evaluators;
mod flows;
mod folders;
mod followups;
mod generator;
mod limits;
mod listener;
mod live;
mod marketplace;
mod mcp;
mod messages;
mod notes;
mod oauth2;
pub mod observe;
mod predict;
mod services;
mod side_panel;
mod skills;
mod sso;
pub mod state;
mod storage;
mod stt;
mod team;
mod transfer;
mod triggers;
mod tts;
mod uploads;
mod workspaces;

use auth::User;
pub use auth::set_password;
use axum::extract::{DefaultBodyLimit, Query as Params, Request, State};
use axum::http::{HeaderValue, Method, header};
use axum::middleware::{self, Next};
use axum::response::Response;
use axum::routing::{any, delete, get, patch, post, put};
use axum::{Json, Router};
pub use cluster::{leave, work};
use error::{ApiError, ApiResult};
use serde_json::{Value, json};
use state::AppState;
use tower_http::catch_panic::CatchPanicLayer;
use tower_http::cors::{AllowCredentials, AllowOrigin, CorsLayer};
use tower_http::normalize_path::NormalizePath;
pub use triggers::{run_due, spawn_scheduler};

/// Archives and exports are larger than the other requests.
const LARGE_BODY: usize = 60 * 1024 * 1024;

async fn version() -> Json<Value> {
    Json(json!({"version": env!("CARGO_PKG_VERSION")}))
}

async fn settings(State(s): State<AppState>) -> Json<Value> {
    Json(
        json!({"PLATFORM_TYPE": "open source", "deploymentMode": if s.cfg.deployment_mode == vibeflow_config::DeploymentMode::Local { "local" } else { "server" }, "smtp": s.cfg.smtp.is_some(), "queues": s.queue.as_ref().is_some_and(|q| q.cfg.dashboard)}),
    )
}

async fn login_activity(State(s): State<AppState>, user: User, Params(q): crud::Qs) -> ApiResult {
    user.need("loginActivity:view")?;
    let (page, limit) = crud::paging(&q)?;
    let query = vibeflow_db::Query::new().order("attemptedDateTime", true);
    let total =
        s.db.count(&vibeflow_db::schema::LOGIN_ACTIVITY, &query)
            .await?;
    let data =
        s.db.find(
            &vibeflow_db::schema::LOGIN_ACTIVITY,
            &query.page(page.or(Some(1)), limit.or(Some(50))),
        )
        .await?;
    Ok(Json(json!({"data": data, "total": total})))
}

/// Last lines of the newest server log.
async fn logs(State(s): State<AppState>, user: User) -> ApiResult {
    user.need("logs:view")?;
    // The log covers every workspace: never through an API key.
    if user.0.is_api_key_validated {
        return Err(ApiError::forbidden());
    }
    let newest = std::fs::read_dir(&s.cfg.log_path)
        .ok()
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().is_file())
        // A worker may write in the same folder.
        .filter(|e| !e.file_name().to_string_lossy().starts_with("worker"))
        .max_by_key(|e| e.metadata().and_then(|m| m.modified()).ok());
    let text = newest
        .and_then(|e| std::fs::read(e.path()).ok())
        .map(|b| String::from_utf8_lossy(&b).to_string())
        .unwrap_or_default();
    let lines: Vec<&str> = text.lines().collect();
    Ok(Json(
        json!({"lines": &lines[lines.len().saturating_sub(1000)..]}),
    ))
}

async fn not_available(_: User) -> ApiError {
    ApiError::forbidden()
}

async fn api_not_found() -> ApiError {
    ApiError::not_found("Not Found")
}

/// CSP directive built from `IFRAME_ORIGINS`.
pub fn frame_ancestors(cfg: &vibeflow_config::AppConfig) -> String {
    let origins: Vec<&str> = cfg
        .iframe_origins
        .split(',')
        .map(str::trim)
        .filter(|o| !o.is_empty())
        .collect();
    format!(
        "frame-ancestors {}",
        if origins.is_empty() {
            "'self'".into()
        } else {
            origins.join(" ")
        }
    )
}

/// Frame and sniffing protection of every response.
async fn security_headers(State(s): State<AppState>, req: Request, next: Next) -> Response {
    let mut r = next.run(req).await;
    let h = r.headers_mut();
    h.entry(header::X_CONTENT_TYPE_OPTIONS)
        .or_insert(HeaderValue::from_static("nosniff"));
    h.entry(header::REFERRER_POLICY)
        .or_insert(HeaderValue::from_static("same-origin"));
    let frame = frame_ancestors(&s.cfg);
    if let Ok(v) = HeaderValue::from_str(&frame) {
        h.entry(header::CONTENT_SECURITY_POLICY).or_insert(v);
    }
    if frame == "frame-ancestors 'self'" {
        h.entry(header::X_FRAME_OPTIONS)
            .or_insert(HeaderValue::from_static("SAMEORIGIN"));
    }
    r
}

/// Routes that the chat widget calls from other sites, without a session. Each of them checks the allowed
/// domains of its agentflow: a site that is refused can then read why.
fn called_by_the_widget(path: &str) -> bool {
    let Some(p) = path.strip_prefix("/api/v1/") else {
        return false;
    };
    ["leads", "text-to-speech/generate", "text-to-speech/abort"].contains(&p)
        || [
            "prediction/",
            "public-chatbotConfig/",
            "chatflows-streaming/",
            "chatmessage/abort/",
            "feedback/",
            "attachments/",
        ]
        .iter()
        .any(|w| p.starts_with(w))
}

fn cors(s: &AppState) -> CorsLayer {
    let origins = s.cfg.cors_origins.clone();
    let any = origins.iter().any(|o| o == "*");
    let trusted = origins.clone();
    let allow = AllowOrigin::predicate(move |o, r| {
        let o = o.to_str().unwrap_or("null");
        o != "null" && (any || origins.iter().any(|a| a == o) || called_by_the_widget(r.uri.path()))
    });
    // Never combined with a wildcard, nor given to a site that only shows the widget.
    let credentials = s.cfg.cors_allow_credentials && !any;
    let credentials = AllowCredentials::predicate(move |o, _| {
        credentials && trusted.iter().any(|a| a.as_bytes() == o.as_bytes())
    });
    CorsLayer::new()
        .allow_origin(allow)
        .allow_methods([
            Method::GET,
            Method::POST,
            Method::PUT,
            Method::PATCH,
            Method::DELETE,
        ])
        .allow_headers([
            header::CONTENT_TYPE,
            header::AUTHORIZATION,
            header::HeaderName::from_static("x-request-from"),
        ])
        .allow_credentials(credentials)
}

const FLOW_EDIT: &str = "chatflows:create,chatflows:update,agentflows:create,agentflows:update";

fn api() -> Router<AppState> {
    let missing = crud::missing_id;
    // The original answers 412 to a route called without its identifier.
    let no_id =
        |permissions: &'static str| move |user: auth::User| compat::without_id(user, permissions);
    // `/<provider>/login` and `/<provider>/callback`
    let providers = sso::PROVIDERS.iter().fold(Router::new(), |r, p| {
        r.route(
            &format!("/{p}/login"),
            get(move |State(s), h| sso::login(s, h, p)),
        )
        .route(
            &format!("/{p}/callback"),
            get(move |State(s), h, q: crud::Qs| sso::callback(s, h, q, p)),
        )
    });
    // Areas that this edition does not offer.
    let closed = [
        "/files",
        "/nvidia-nim",
        // Billing: only for the hosted service of the original.
        "/account/billing",
        "/account/delete",
        "/organization/additional-seats-quantity",
        "/organization/additional-seats-proration",
        "/organization/update-additional-seats",
        "/organization/customer-default-source",
        "/organization/plan-proration",
        "/organization/update-subscription-plan",
    ]
    .iter()
    .fold(Router::new(), |r, p| {
        r.route(p, any(not_available))
            .route(&format!("{p}/{{*rest}}"), any(not_available))
    });
    Router::new()
        .merge(providers)
        .merge(closed)
        // system
        .route("/ping", get(|| async { "pong" }))
        .route("/version", get(version))
        .route("/settings", get(settings))
        .route("/admin/queues", get(cluster::queues))
        .route("/logs", get(logs))
        .route("/metrics", get(observe::prometheus))
        .route("/login-activity", get(login_activity))
        // authentication
        .route("/auth/resolve", post(auth::resolve))
        .route("/auth/login", post(auth::login))
        .route("/auth/refreshToken", post(auth::refresh))
        .route("/auth/permissions/{kind}", get(auth::permissions))
        .route("/auth/{kind}", get(auth::permissions))
        .route("/account/register", post(auth::register))
        .route("/account/logout", post(auth::logout))
        .route("/account/verify", post(account::verify))
        .route(
            "/account/resend-verification",
            post(account::resend_verification),
        )
        .route("/account/forgot-password", post(account::forgot_password))
        .route("/account/reset-password", post(account::reset_password))
        .route(
            "/account/confirm-email-change",
            post(account::confirm_email_change),
        )
        .route("/auth/sso-success", get(sso::success))
        .route(
            "/loginmethod",
            get(sso::index)
                .post(compat::login_method_create)
                .put(sso::save),
        )
        .route("/loginmethod/default", get(sso::available))
        .route("/loginmethod/test", post(sso::test))
        // organization
        .route("/account/invite", post(team::invite))
        .route(
            "/role",
            get(team::role_list)
                .post(team::role_create)
                .put(team::role_update)
                .delete(team::role_delete),
        )
        .route(
            "/organizationuser",
            get(team::user_list)
                .post(compat::organization_user_create)
                .put(team::user_status)
                .delete(team::user_remove),
        )
        .route(
            "/workspace",
            get(workspaces::list)
                .post(workspaces::create)
                .put(workspaces::update)
                .delete(no_id("workspace:delete")),
        )
        .route(
            "/workspace/shared",
            get(no_id("workspace:create")).post(no_id("workspace:create")),
        )
        .route("/workspace/switch", post(workspaces::switch))
        .route(
            "/workspace/shared/{id}",
            get(workspaces::shared).post(workspaces::share),
        )
        .route("/workspace/{id}", delete(workspaces::delete))
        .route(
            "/workspaceuser",
            get(workspaces::members)
                .post(compat::workspace_user_create)
                .put(workspaces::member_update)
                .delete(workspaces::member_remove),
        )
        .route("/user/me", get(auth::me).put(auth::update_me))
        .route(
            "/user",
            get(compat::user_get)
                .post(compat::user_create)
                .put(compat::user_update),
        )
        .route("/user/test", get(|| async { "OK" }))
        .route(
            "/organization",
            get(compat::organization_get)
                .post(not_available)
                .put(compat::organization_update),
        )
        .route("/organization/get-current-usage", get(compat::usage))
        .route("/audit", post(compat::login_activity))
        .route("/audit/login-activity", post(compat::login_activity))
        // agentflows
        .route(
            "/chatflows",
            get(flows::index)
                .post(flows::create)
                .put(no_id(FLOW_EDIT))
                .delete(no_id("chatflows:delete,agentflows:delete")),
        )
        .route(
            "/workflow-folders",
            get(folders::list).post(folders::create),
        )
        .route(
            "/workflow-folders/{id}",
            put(folders::update).delete(folders::delete),
        )
        .route("/chatflows/apikey", get(missing))
        .route(
            "/chatflows/{id}",
            get(flows::get).put(flows::update).delete(flows::delete),
        )
        .route("/chatflows/apikey/{key}", get(flows::by_api_key))
        .route(
            "/chatflows/has-changed/{id}/{date}",
            get(flows::has_changed),
        )
        .route(
            "/chatflows/{id}/webhook-secret",
            post(flows::webhook_secret_set).delete(flows::webhook_secret_clear),
        )
        .route(
            "/chatflows/{id}/schedule/status",
            get(triggers::schedule_status),
        )
        .route(
            "/chatflows/{id}/schedule/enabled",
            patch(triggers::schedule_enabled),
        )
        .route(
            "/chatflows/{id}/schedule/trigger-logs",
            get(triggers::schedule_logs).delete(triggers::schedule_logs_delete),
        )
        .route("/chatflows-streaming", get(missing))
        .route("/chatflows-uploads", get(missing))
        .route("/public-chatflows", get(missing))
        .route("/public-chatbotConfig", get(missing))
        .route("/public-executions", get(missing))
        .route("/flow-config", get(no_id("")))
        .route("/chatflows-streaming/{id}", get(flows::streaming))
        .route("/flow-config/{id}", get(flows::parameters))
        .route("/chatflows-uploads/{id}", get(flows::uploads))
        .route("/public-chatflows/{id}", get(flows::public))
        .route(
            "/public-chatbotConfig/{id}",
            get(flows::public_chatbot_config),
        )
        .route("/validation/{id}", get(flows::validate_saved))
        .route(
            "/agentflowv2-generator/validate",
            post(flows::validate_body),
        )
        .route("/agentflowv2-generator/generate", post(generator::generate))
        // catalogue
        .route("/nodes", get(marketplace::nodes))
        .route("/nodes/{name}", get(marketplace::node))
        .route(
            "/nodes/category/{name}",
            get(marketplace::nodes_by_category),
        )
        .route("/node-icon", get(missing))
        .route("/node-icon/{name}", get(compat::node_picture))
        .route("/node-config", post(compat::node_config))
        .route("/node-custom-function", post(compat::custom_function))
        .route("/fetch-links", get(compat::links))
        .route("/components-credentials-icon", get(missing))
        .route(
            "/components-credentials-icon/{name}",
            get(compat::credential_picture),
        )
        .route("/node-load-method", post(no_id(marketplace::FLOW_ANY)))
        .route("/node-load-method/{name}", post(marketplace::load_method))
        .route(
            "/components-credentials",
            get(marketplace::credential_types),
        )
        .route(
            "/components-credentials/{name}",
            get(marketplace::credential_type),
        )
        .route("/marketplaces", delete(no_id("templates:custom-delete")))
        .route("/marketplaces/templates", get(marketplace::templates))
        .route(
            "/marketplaces/custom",
            get(marketplace::custom_templates).post(marketplace::custom_template_save),
        )
        .route(
            "/marketplaces/custom/{id}",
            delete(marketplace::custom_template_delete),
        )
        // tools
        .route(
            "/tools",
            get(marketplace::tools_list)
                .post(marketplace::tool_create)
                .put(no_id("tools:update,tools:create"))
                .delete(no_id("tools:delete")),
        )
        .route("/tools/native", get(marketplace::native_tools))
        .route(
            "/tools/{id}",
            get(marketplace::tool_get)
                .put(marketplace::tool_update)
                .delete(marketplace::tool_delete),
        )
        // MCP
        .route("/mcp-servers/native", get(mcp::native))
        .route(
            "/custom-mcp-servers",
            get(mcp::servers).post(mcp::server_create),
        )
        .route(
            "/custom-mcp-servers/{id}",
            get(mcp::server_get)
                .put(mcp::server_update)
                .delete(mcp::server_delete),
        )
        .route("/custom-mcp-servers/{id}/tools", get(mcp::server_tools))
        .route(
            "/custom-mcp-servers/{id}/authorize",
            post(mcp::server_authorize),
        )
        .route(
            "/mcp-server/{id}",
            get(mcp::publication)
                .post(mcp::publish)
                .put(mcp::publish)
                .delete(mcp::unpublish),
        )
        .route("/mcp-server/{id}/refresh", post(mcp::new_token))
        .route(
            "/mcp/{id}",
            post(mcp::endpoint)
                .get(mcp::endpoint_other)
                .delete(mcp::endpoint_other),
        )
        // document stores
        .route(
            "/document-store/store",
            get(docstore::stores).post(docstore::store_create),
        )
        .route(
            "/document-store/store/{id}",
            get(docstore::store_get)
                .put(docstore::store_update)
                .delete(docstore::store_delete),
        )
        .route(
            "/document-store/components/{kind}",
            get(docstore::components),
        )
        .route(
            "/document-store/loader/preview",
            post(docstore::loader_preview).layer(DefaultBodyLimit::max(LARGE_BODY)),
        )
        .route(
            "/document-store/loader/save",
            post(docstore::loader_save).layer(DefaultBodyLimit::max(LARGE_BODY)),
        )
        .route(
            "/document-store/loader/process/{id}",
            post(docstore::loader_process),
        )
        .route(
            "/document-store/loader/{store}/{id}",
            delete(docstore::loader_delete),
        )
        .route(
            "/document-store/chunks/{store}/{file}/{page}",
            get(docstore::chunks)
                .put(docstore::chunk_update)
                .delete(docstore::chunk_delete),
        )
        .route(
            "/document-store/vectorstore/save",
            post(docstore::vector_save),
        )
        .route(
            "/document-store/vectorstore/update",
            post(docstore::vector_save),
        )
        .route(
            "/document-store/vectorstore/insert",
            post(docstore::vector_insert),
        )
        .route(
            "/document-store/vectorstore/test",
            post(docstore::vector_test),
        )
        .route(
            "/document-store/vectorstore/query",
            post(docstore::vector_query),
        )
        .route(
            "/document-store/vectorstore/{id}",
            delete(docstore::vector_delete),
        )
        .route(
            "/document-store/upsert/{id}",
            post(docstore::api_upsert).layer(DefaultBodyLimit::max(LARGE_BODY)),
        )
        .route("/document-store/upsert", post(no_id("")))
        .route("/document-store/refresh", post(no_id("")))
        .route(
            "/document-store/store-configs/{id}/{loader}",
            get(compat::store_configs),
        )
        .route(
            "/document-store/generate-tool-desc/{id}",
            post(compat::tool_description),
        )
        .route("/document-store/refresh/{id}", post(docstore::api_refresh))
        .route("/document-store/graph-engines", get(docstore::engines))
        .route(
            "/document-store/graph/{store}/build",
            post(docstore::graph_build),
        )
        .route(
            "/document-store/graph/{store}/test",
            post(docstore::test_connection),
        )
        .route(
            "/document-store/graph/{store}/subgraph",
            get(docstore::subgraph),
        )
        .route(
            "/document-store/graph/{store}/node/{node}",
            get(docstore::node),
        )
        .route(
            "/document-store/graph/{store}/search",
            get(docstore::search),
        )
        .route("/document-store/graph/{store}/stats", get(docstore::stats))
        .route(
            "/document-store/source/{store}/{source}/{action}",
            post(docstore::source_replay),
        )
        .route(
            "/document-store/source/{store}/{source}",
            delete(docstore::source_delete),
        )
        .route("/document-store/jobs", get(docstore::job_list))
        .route("/document-store/jobs/{id}", get(docstore::job_get))
        .route("/document-store/jobs/{id}/events", get(docstore::events))
        .route(
            "/document-store/jobs/{id}/{action}",
            post(docstore::control),
        )
        .route("/document-store/rag-test/{store}", post(docstore::rag_test))
        .route(
            "/upsert-history",
            get(no_id("")).patch(compat::history_delete),
        )
        .route("/upsert-history/{id}", get(docstore::history))
        // credentials, variables, API keys
        .route(
            "/credentials",
            get(crud::credentials_list)
                .post(crud::credential_create)
                .put(no_id("credentials:create,credentials:update"))
                .delete(no_id("credentials:delete")),
        )
        .route(
            "/credentials/{id}",
            get(crud::credential_get)
                .put(crud::credential_update)
                .delete(crud::credential_delete),
        )
        .route("/credentials/{id}/reveal", get(crud::credential_reveal))
        .route("/oauth2-credential/callback", get(oauth2::callback))
        .route("/oauth2-credential/authorize/{id}", post(oauth2::authorize))
        .route("/oauth2-credential/refresh/{id}", post(oauth2::refresh))
        .route(
            "/variables",
            get(crud::variables_list)
                .post(crud::variable_create)
                .put(no_id("variables:create,variables:update"))
                .delete(no_id("variables:delete")),
        )
        .route(
            "/variables/{id}",
            put(crud::variable_update).delete(crud::variable_delete),
        )
        .route(
            "/apikey",
            get(crud::apikeys_list)
                .post(crud::apikey_create)
                .put(no_id("apikeys:create,apikeys:update"))
                .delete(no_id("apikeys:delete")),
        )
        .route("/verify/apikey", get(missing))
        .route("/verify/apikey/{key}", get(compat::verify_key))
        .route(
            "/apikey/{id}",
            put(crud::apikey_update).delete(crud::apikey_delete),
        )
        // executions and messages
        .route(
            "/executions",
            get(crud::executions_list)
                .put(no_id("executions:update"))
                .delete(crud::executions_delete),
        )
        .route(
            "/executions/{id}",
            get(crud::execution_get)
                .put(crud::execution_update)
                .delete(crud::execution_delete),
        )
        .route("/public-executions/{id}", get(crud::execution_public))
        .route(
            "/chatmessage",
            get(no_id(""))
                .post(compat::message_create)
                .delete(no_id("")),
        )
        .route("/chatmessage/abort", put(missing))
        .route("/internal-chatmessage", get(no_id("")))
        .route("/stats", get(no_id("")))
        .route("/feedback", get(missing).post(missing).put(missing))
        .route("/prediction", post(missing))
        .route("/internal-prediction", post(no_id("")))
        .route(
            "/chatmessage/{id}",
            get(messages::messages)
                .post(compat::message_create)
                .delete(messages::messages_delete),
        )
        .route(
            "/internal-chatmessage/{id}",
            get(messages::internal_messages),
        )
        .route("/chatmessage/abort/{flow}/{chat}", put(predict::abort))
        .route("/stats/{id}", get(messages::flow_stats))
        .route(
            "/feedback/{id}",
            get(messages::feedback_list)
                .post(messages::feedback_create)
                .put(messages::feedback_update),
        )
        .route("/get-upload-file", get(storage::get_upload_file))
        .route("/attachments/{id}/{chat}", post(uploads::create))
        .route(
            "/openai-assistants-file/download",
            post(storage::annotated_file),
        )
        .route("/leads", get(missing).post(messages::lead_create))
        .route("/leads/{id}", get(messages::leads_list))
        // execution
        .route("/prediction/{id}", post(predict::external))
        .route("/internal-prediction/{id}", post(predict::internal))
        .route("/webhook/{id}", any(triggers::webhook))
        .route("/webhook-listener/{id}/register", post(listener::register))
        .route(
            "/webhook-listener/{id}/stream/{listener}",
            get(listener::stream),
        )
        .route(
            "/webhook-listener/{id}/listener/{listener}",
            delete(listener::remove),
        )
        // ChatBot
        .route("/chatbot/agentflows", get(chatbot::agentflows))
        .route(
            "/chatbot/sessions",
            get(chatbot::sessions).post(chatbot::session_create),
        )
        .route(
            "/chatbot/sessions/{id}",
            get(chatbot::session_get)
                .patch(chatbot::session_update)
                .delete(chatbot::session_delete),
        )
        .route(
            "/chatbot/sessions/{id}/messages",
            get(chatbot::messages).post(chatbot::send),
        )
        .route("/chatbot/sessions/{id}/attachments", post(chatbot::attach))
        .route(
            "/chatbot/sessions/{id}/attachments/{attachment}",
            get(chatbot::attachment),
        )
        .route("/chatbot/sessions/{id}/files", get(side_panel::files))
        .route(
            "/chatbot/sessions/{id}/files/preview",
            get(side_panel::file_preview),
        )
        .route(
            "/chatbot/sessions/{id}/files/page",
            get(side_panel::file_page),
        )
        .route("/chatbot/sessions/{id}/files/raw", get(side_panel::file_raw))
        .route(
            "/chatbot/sessions/{id}/browser",
            get(side_panel::browser_get).post(side_panel::browser_act),
        )
        .route(
            "/chatbot/sessions/{id}/browser/stream",
            get(side_panel::browser_stream),
        )
        .route("/chatbot/messages/{id}/retry", post(chatbot::retry))
        .route("/chatbot/executions/{id}/stream", get(chatbot::stream))
        .route("/chatbot/executions/{id}/cancel", post(chatbot::cancel))
        .route(
            "/chatbot/project-spaces",
            get(chatbot::spaces).post(chatbot::space_create),
        )
        .route(
            "/chatbot/project-spaces/{id}",
            patch(chatbot::space_update).delete(chatbot::space_delete),
        )
        .route("/chatbot/stt-engines", get(chatbot::stt_engines))
        // Text to Speech
        .route("/text-to-speech/generate", post(tts::generate))
        .route("/text-to-speech/abort", post(tts::abort))
        .route("/text-to-speech/voices", get(tts::voices_route))
        .route("/chatbot/transcribe", post(chatbot::transcribe))
        .route("/chatbot/monitoring", get(chatbot::monitoring))
        // notes
        // datasets, evaluators, evaluations
        .route("/datasets", get(datasets::list))
        .route(
            "/datasets/set",
            get(no_id("datasets:view"))
                .post(datasets::create)
                .put(no_id("datasets:create,datasets:update"))
                .delete(no_id("datasets:delete")),
        )
        .route(
            "/datasets/set/{id}",
            get(datasets::get)
                .post(datasets::create)
                .put(datasets::update)
                .delete(datasets::delete),
        )
        .route(
            "/datasets/rows",
            post(datasets::row_create)
                .put(no_id("datasets:create,datasets:update"))
                .patch(datasets::rows_delete)
                .delete(no_id("datasets:delete")),
        )
        .route(
            "/datasets/rows/{id}",
            post(datasets::row_create)
                .put(datasets::row_update)
                .delete(datasets::row_delete),
        )
        .route("/datasets/reorder", post(datasets::reorder))
        .route(
            "/evaluators",
            get(evaluators::list)
                .post(evaluators::create)
                .put(no_id("evaluators:create,evaluators:update"))
                .delete(no_id("evaluators:delete")),
        )
        .route(
            "/evaluators/{id}",
            get(evaluators::get)
                .post(evaluators::create)
                .put(evaluators::update)
                .delete(evaluators::delete),
        )
        .route(
            "/evaluations",
            get(evaluations::list)
                .post(evaluations::create)
                .patch(evaluations::delete_many),
        )
        .route(
            "/evaluations/{id}",
            get(evaluations::get).delete(evaluations::delete),
        )
        .route("/evaluations/models", get(evaluations::models))
        .route("/evaluations/is-outdated/{id}", get(evaluations::outdated))
        .route("/evaluations/run-again/{id}", post(evaluations::run_again))
        .route("/evaluations/versions/{id}", get(evaluations::versions))
        .route("/notes", delete(notes::remove))
        .route("/notes/tree", get(notes::tree))
        .route("/notes/file", get(notes::read).put(notes::write))
        .route("/notes/folder", post(notes::folder))
        .route("/notes/move", post(notes::rename))
        .route("/notes/search", get(notes::search))
        .route("/notes/asset", get(notes::asset))
        .route("/notes/prefs", get(notes::prefs).put(notes::prefs_save))
        // skills
        .route("/skills", get(skills::index))
        .route(
            "/skills/import",
            post(skills::import).layer(DefaultBodyLimit::max(LARGE_BODY)),
        )
        .route("/skills/restore-native", post(skills::restore))
        .route(
            "/skills/{id}",
            get(skills::get)
                .patch(skills::update)
                .delete(skills::remove),
        )
        .route("/skills/{id}/export", get(skills::export))
        // export and import
        .route("/export-import/export", post(transfer::export))
        .route("/export-import/chatflow-messages", post(messages::export))
        .route(
            "/export-import/import",
            post(transfer::import).layer(DefaultBodyLimit::max(LARGE_BODY)),
        )
        .fallback(api_not_found)
}

/// Complete application; `ui` answers every path outside of `/api/v1`.
pub fn router(state: AppState, ui: Router<AppState>) -> Router {
    // Inside `nest_service`, the path is corrected before the choice of the route: like the original,
    // a last `/` changes nothing.
    let api = api()
        .route_layer(middleware::from_fn(observe::route_name))
        .with_state(state.clone());
    Router::new()
        .nest_service("/api/v1", NormalizePath::trim_trailing_slash(api))
        .merge(ui)
        .layer(DefaultBodyLimit::max(
            state.cfg.file_size_limit_bytes.max(16 * 1024 * 1024),
        ))
        .layer(middleware::from_fn_with_state(state.clone(), auth::gateway))
        .layer(cors(&state))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            security_headers,
        ))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            observe::http_metrics,
        ))
        .layer(CatchPanicLayer::new())
        .with_state(state)
}

/// Content that must exist in every workspace when the server starts.
pub async fn prepare_workspaces(s: &AppState) {
    // One server at a time: the default agentflow is created once.
    let _turn = match s.exclusive("workspaces").await {
        Ok(t) => t,
        Err(e) => return tracing::error!("workspaces not prepared: {e}"),
    };
    let workspaces = match s
        .db
        .find(&vibeflow_db::schema::WORKSPACE, &vibeflow_db::Query::new())
        .await
    {
        Ok(w) => w,
        Err(e) => return tracing::error!("workspaces not readable: {e}"),
    };
    for w in workspaces {
        if let Err(e) = marketplace::seed_default_flow(s, vibeflow_db::str_col(&w, "id")).await {
            tracing::warn!("default agentflow not created: {e}");
        }
    }
}
