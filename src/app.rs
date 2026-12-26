//! HTTP + MCP router for claimd: /healthz, /openapi.json, /mcp and the /v1 REST API.

use crate::server::ClaimdServer;
use crate::store::Store;
use agent_infra_kit::args::{self, Args};
use agent_infra_kit::http;
use agent_infra_kit::mcp::RequestAuth;
use agent_infra_kit::openapi::build_openapi;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Json, Response};
use axum::routing::{any, get, post};
use axum::{middleware, Router};
use rmcp::transport::streamable_http_server::session::local::LocalSessionManager;
use rmcp::transport::streamable_http_server::StreamableHttpService;
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Instant;
use tower::Service;
use tower_http::limit::RequestBodyLimitLayer;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Clone)]
pub struct AppState {
    pub store: Arc<Store>,
    pub token: Arc<String>,
    pub started: Instant,
    pub openapi: Arc<Value>,
    pub mcp: StreamableHttpService<ClaimdServer, LocalSessionManager>,
}

/// Build the state (openapi document, MCP service) from the store and token.
pub fn build_state(store: Arc<Store>, token: String, public_base_url: &str) -> AppState {
    let server_store = store.clone();
    let mcp = StreamableHttpService::new(
        move || Ok(ClaimdServer::new(server_store.clone())),
        Arc::new(LocalSessionManager::default()),
        http::streamable_config(&[]),
    );
    let openapi = build_openapi(
        "claimd",
        VERSION,
        "Claim & lease broker for agents. MCP (Streamable HTTP, JSON-RPC 2.0) at POST /mcp; everything except GET /healthz requires a bearer token. The x-mcp-tools extension lists the MCP tools and their JSON Schemas.",
        public_base_url,
        &ClaimdServer::tool_defs(),
        api_paths(),
    );
    AppState {
        store,
        token: Arc::new(token),
        started: Instant::now(),
        openapi: Arc::new(openapi),
        mcp,
    }
}

/// Build the axum application.
pub fn build_router(state: AppState) -> Router {
    Router::new()
        .route("/healthz", get(healthz))
        .route("/openapi.json", get(openapi_handler))
        .route("/", get(root))
        .route("/mcp", any(mcp_handler))
        .route("/v1/leases", get(list_leases).post(create_lease))
        .route("/v1/leases/{id}", get(get_lease).delete(release_lease))
        .route("/v1/leases/{id}/renew", post(renew_lease))
        .layer(RequestBodyLimitLayer::new(1024 * 1024))
        .layer(middleware::from_fn(http::security_headers))
        .with_state(state)
}

fn api_paths() -> Value {
    json!({
        "/v1/leases": {
            "get": {
                "summary": "List leases (query: key, owner, key_prefix, active, limit)",
                "responses": {"200": {"description": "Lease list"}, "401": {"description": "Unauthorized"}}
            },
            "post": {
                "summary": "Claim a lease: {key, owner, reason?, mode?, ttl_seconds?}",
                "responses": {"200": {"description": "granted lease or conflicts"}, "400": {"description": "Invalid request"}, "401": {"description": "Unauthorized"}}
            }
        },
        "/v1/leases/{id}": {
            "get": {"summary": "Get one lease by id", "responses": {"200": {"description": "Lease"}, "404": {"description": "Not found"}}},
            "delete": {"summary": "Release a lease (?owner=…)", "responses": {"200": {"description": "Released"}, "400": {"description": "Invalid request"}}}
        },
        "/v1/leases/{id}/renew": {
            "post": {"summary": "Renew a lease: {owner, ttl_seconds?}", "responses": {"200": {"description": "Renewed"}, "400": {"description": "Invalid request"}}}
        }
    })
}

async fn healthz(State(st): State<AppState>) -> Json<Value> {
    Json(http::health_json(VERSION, st.started.elapsed()))
}

async fn openapi_handler(State(st): State<AppState>, headers: HeaderMap) -> Response {
    if !http::authorized(&headers, &st.token) {
        return http::unauthorized();
    }
    Json((*st.openapi).clone()).into_response()
}

async fn root(State(st): State<AppState>, headers: HeaderMap) -> Response {
    if !http::authorized(&headers, &st.token) {
        return http::unauthorized();
    }
    Json(json!({
        "service": "claimd",
        "version": VERSION,
        "description": "Claim & lease broker for agents",
        "docs": "https://github.com/niels-emmer/agent-infra-claimd/blob/main/API.md",
        "mcp": "/mcp",
        "openapi": "/openapi.json",
        "health": "/healthz"
    }))
    .into_response()
}

async fn mcp_handler(
    State(st): State<AppState>,
    headers: HeaderMap,
    mut req: axum::extract::Request,
) -> Response {
    if !http::authorized(&headers, &st.token) {
        return http::unauthorized();
    }
    req.extensions_mut()
        .insert(RequestAuth("default".to_string()));
    let mut service = st.mcp.clone();
    match service.call(req).await {
        Ok(resp) => resp.into_response(),
        Err(err) => {
            tracing::error!(%err, "mcp service error");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": "internal error"})),
            )
                .into_response()
        }
    }
}

fn json_or_error(result: anyhow::Result<Value>) -> Response {
    match result {
        Ok(value) => (StatusCode::OK, Json(value)).into_response(),
        Err(err) => (
            StatusCode::BAD_REQUEST,
            Json(json!({"error": err.to_string()})),
        )
            .into_response(),
    }
}

fn bad_request(message: &str) -> Response {
    (StatusCode::BAD_REQUEST, Json(json!({"error": message}))).into_response()
}

fn args_from_body(body: &Value) -> Result<Args, Response> {
    body.as_object()
        .cloned()
        .ok_or_else(|| bad_request("request body must be a JSON object"))
}

fn to_anyhow(e: String) -> anyhow::Error {
    anyhow::anyhow!(e)
}

async fn create_lease(
    State(st): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    if !http::authorized(&headers, &st.token) {
        return http::unauthorized();
    }
    let args = match args_from_body(&body) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    let result = (|| -> anyhow::Result<Value> {
        let key = args::require_str(&args, "key").map_err(to_anyhow)?;
        let owner = args::require_str(&args, "owner").map_err(to_anyhow)?;
        let reason = args::opt_str(&args, "reason").map_err(to_anyhow)?;
        let mode = args::opt_str(&args, "mode").map_err(to_anyhow)?;
        let ttl = args::opt_u64(&args, "ttl_seconds")
            .map_err(to_anyhow)?
            .map(|v| v as i64);
        st.store.claim(
            &key,
            &owner,
            reason.as_deref(),
            mode.as_deref().unwrap_or("exclusive"),
            ttl,
        )
    })();
    json_or_error(result)
}

#[derive(Deserialize)]
struct ReleaseQuery {
    owner: String,
}

async fn release_lease(
    State(st): State<AppState>,
    Path(id): Path<String>,
    Query(q): Query<ReleaseQuery>,
    headers: HeaderMap,
) -> Response {
    if !http::authorized(&headers, &st.token) {
        return http::unauthorized();
    }
    json_or_error(st.store.release(&id, &q.owner))
}

async fn renew_lease(
    State(st): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    if !http::authorized(&headers, &st.token) {
        return http::unauthorized();
    }
    let args = match args_from_body(&body) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    let result = (|| -> anyhow::Result<Value> {
        let owner = args::require_str(&args, "owner").map_err(to_anyhow)?;
        let ttl = args::opt_u64(&args, "ttl_seconds")
            .map_err(to_anyhow)?
            .map(|v| v as i64);
        st.store.renew(&id, &owner, ttl)
    })();
    json_or_error(result)
}

async fn get_lease(
    State(st): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    if !http::authorized(&headers, &st.token) {
        return http::unauthorized();
    }
    match st.store.get(&id) {
        Ok(Some(value)) => (StatusCode::OK, Json(value)).into_response(),
        Ok(None) => (
            StatusCode::NOT_FOUND,
            Json(json!({"error": "lease not found"})),
        )
            .into_response(),
        Err(err) => {
            tracing::error!(%err, "get_lease failed");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": "internal error"})),
            )
                .into_response()
        }
    }
}

#[derive(Deserialize)]
struct ListQuery {
    key: Option<String>,
    owner: Option<String>,
    key_prefix: Option<String>,
    active: Option<bool>,
    limit: Option<u64>,
}

async fn list_leases(
    State(st): State<AppState>,
    Query(q): Query<ListQuery>,
    headers: HeaderMap,
) -> Response {
    if !http::authorized(&headers, &st.token) {
        return http::unauthorized();
    }
    // `?key=<exact>` is a convenience view (same as `who`).
    if let Some(key) = q.key.as_deref() {
        return json_or_error(st.store.who(key));
    }
    let active_only = q.active.unwrap_or(true);
    json_or_error(st.store.list(
        q.owner.as_deref(),
        q.key_prefix.as_deref(),
        active_only,
        q.limit,
    ))
}
