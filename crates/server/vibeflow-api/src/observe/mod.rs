//! Metrics of the server (Prometheus, OpenTelemetry) and traces of the agentflows sent to the
//! analytics services.

pub mod metrics;
pub mod otlp;
pub mod trace;
pub mod tracers;

use crate::auth::User;
use crate::error::ApiError;
use crate::state::AppState;
use axum::extract::{MatchedPath, Request, State};
use axum::http::{Method, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

const VERSION: &str = env!("CARGO_PKG_VERSION");
const METRICS_SERVICE: &str = "opentelemetry.proto.collector.metrics.v1.MetricsService/Export";

/// Whether the settings ask for metrics that this server can give.
pub fn metrics_on(cfg: &vibeflow_config::AppConfig) -> bool {
    cfg.enable_metrics
        && match cfg.metrics_provider.as_str() {
            "prometheus" => true,
            "open_telemetry" => cfg.metrics_otel_endpoint.is_some(),
            _ => false,
        }
}

/// Route of the request, written by [`route_name`] once the router has chosen it.
#[derive(Clone)]
struct RouteName(String);

/// Inner layer: passes the route of the router (`/api/v1/chatflows/{id}`) to [`http_metrics`].
pub async fn route_name(req: Request, next: Next) -> Response {
    let route = req
        .extensions()
        .get::<MatchedPath>()
        .map(|m| m.as_str().to_string());
    let mut resp = next.run(req).await;
    if let Some(r) = route {
        resp.extensions_mut().insert(RouteName(r));
    }
    resp
}

/// Counter of a successful or failed creation, from its route.
fn creation(method: &Method, route: &str) -> Option<&'static str> {
    if method != Method::POST {
        return None;
    }
    Some(match route {
        "/api/v1/chatflows" => "agentflow_created",
        "/api/v1/tools" => "tool_created",
        "/api/v1/custom-mcp-servers" => "custom_mcp_server_created",
        "/api/v1/document-store/vectorstore/insert" | "/api/v1/document-store/upsert/{id}" => {
            "vector_upserted"
        }
        _ => return None,
    })
}

/// Label of a request answered before the router chose a route.
fn unrouted(status: u16) -> &'static str {
    match status {
        // Refused by the gateway (account, permission, rate limit) before routing.
        401 | 403 | 429 => "refused",
        _ => "unmatched",
    }
}

/// Outer layer: counts every API request, refused ones included, and the creations.
pub async fn http_metrics(State(s): State<AppState>, req: Request, next: Next) -> Response {
    let path = req.uri().path();
    if !s.metrics.on || !path.starts_with("/api/") || path == "/api/v1/metrics" {
        return next.run(req).await;
    }
    let method = req.method().clone();
    let started = Instant::now();
    let resp = next.run(req).await;
    let ms = started.elapsed().as_secs_f64() * 1000.0;
    // Routes rather than addresses: one series per route, whatever the identifiers.
    let status = resp.status();
    let route = match resp.extensions().get::<RouteName>() {
        Some(r) => r.0.clone(),
        None => unrouted(status.as_u16()).to_string(),
    };
    s.metrics
        .request(method.as_str(), &route, status.as_u16(), ms);
    if let Some(counter) = creation(&method, &route) {
        s.metrics.count(counter, status.is_success());
    }
    resp
}

async fn snapshot(s: &AppState) -> metrics::Snapshot {
    let process = if s.cfg.metrics_include_node_metrics {
        let state = s.clone();
        tokio::task::spawn_blocking(move || metrics::process(&state.system))
            .await
            .ok()
            .flatten()
    } else {
        None
    };
    s.metrics.snapshot(process)
}

/// `GET /api/v1/metrics`: the Prometheus text format, for any signed-in user or API key.
pub async fn prometheus(State(s): State<AppState>, _user: User) -> Result<Response, ApiError> {
    if !s.metrics.on || s.cfg.metrics_provider != "prometheus" {
        return Err(ApiError::not_found("Not Found"));
    }
    let text = metrics::prometheus(&snapshot(&s).await, &s.cfg.metrics_service_name, VERSION);
    Ok((
        [(
            header::CONTENT_TYPE,
            "text/plain; version=0.0.4; charset=utf-8",
        )],
        text,
    )
        .into_response())
}

/// Reports the metrics settings and, for OpenTelemetry, sends the values every 5 seconds.
pub fn start(s: &AppState, stop: CancellationToken) {
    let cfg = &s.cfg;
    if !cfg.enable_metrics {
        return;
    }
    match cfg.metrics_provider.as_str() {
        "prometheus" => tracing::info!("Metrics: Prometheus, GET /api/v1/metrics"),
        "open_telemetry" => match cfg.metrics_otel_endpoint.clone() {
            None => tracing::error!(
                "Metrics are off: METRICS_OPEN_TELEMETRY_METRIC_ENDPOINT is required by open_telemetry"
            ),
            Some(url) => {
                tracing::info!(
                    "Metrics: OpenTelemetry ({}) to {url}",
                    cfg.metrics_otel_protocol
                );
                tokio::spawn(otel_loop(s.clone(), url, stop));
            }
        },
        p => tracing::error!(
            "Metrics are off: unknown METRICS_PROVIDER '{p}' (prometheus or open_telemetry)"
        ),
    }
}

/// One OpenTelemetry export of the current values.
pub async fn export_metrics(s: &AppState, url: &str) -> Result<(), String> {
    let snap = snapshot(s).await;
    let series = otlp::series(&snap, VERSION);
    let resource = otlp::service_resource(&s.cfg.metrics_service_name, VERSION);
    let (start, now) = (s.metrics.started_nanos, metrics::now_nanos());
    let protocol = otlp::Protocol::parse(&s.cfg.metrics_otel_protocol);
    let body = match protocol {
        otlp::Protocol::Json => otlp::metrics_json(&resource, &series, start, now)
            .to_string()
            .into_bytes(),
        _ => otlp::metrics_proto(&resource, &series, start, now),
    };
    otlp::send(url, protocol, METRICS_SERVICE, &[], body).await
}

async fn otel_loop(s: AppState, url: String, stop: CancellationToken) {
    let mut failing = false;
    loop {
        tokio::select! {
            () = stop.cancelled() => return,
            () = tokio::time::sleep(Duration::from_secs(5)) => {}
        }
        match export_metrics(&s, &url).await {
            Ok(()) => {
                if failing || s.cfg.metrics_otel_debug {
                    tracing::info!("Metrics sent to {url}");
                }
                failing = false;
            }
            // Once per failure, not every 5 seconds.
            Err(e) if !failing || s.cfg.metrics_otel_debug => {
                tracing::warn!("Metrics not sent: {e}");
                failing = true;
            }
            Err(_) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn creations_are_known_by_their_route() {
        assert_eq!(
            creation(&Method::POST, "/api/v1/tools"),
            Some("tool_created")
        );
        assert_eq!(
            creation(&Method::POST, "/api/v1/document-store/upsert/{id}"),
            Some("vector_upserted")
        );
        assert_eq!(creation(&Method::PUT, "/api/v1/tools"), None);
        assert_eq!(creation(&Method::POST, "/api/v1/tools/{id}"), None);
    }

    #[test]
    fn refused_requests_have_their_own_label() {
        assert_eq!(unrouted(401), "refused");
        assert_eq!(unrouted(429), "refused");
        assert_eq!(unrouted(404), "unmatched");
    }
}
