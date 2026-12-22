//! REST endpoints and MCP over HTTP on one port.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use axum::extract::{Request, State as Extract};
use axum::http::{header, StatusCode, Uri};
use axum::middleware::{from_fn_with_state, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use rmcp::transport::streamable_http_server::session::local::LocalSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};
use serde_json::{json, Value};

use crate::index::{ContentError, Excerpt, Index, DUPLICATE_THRESHOLD};
use crate::mcp::{hits_json, Source, Tools};
use crate::scopes::{parameters, ScopeMap};
use crate::service::{Service, State};
use crate::text::is_space;

/// Claude Code sessions stay open for days, so their MCP sessions must too.
const MCP_SESSION_IDLE: Duration = Duration::from_secs(7 * 24 * 60 * 60);

#[derive(Clone)]
struct App {
    service: Service,
    scopes: Arc<ScopeMap>,
}

/// Serve until the process is asked to stop, then save the index.
pub async fn serve(scopes: ScopeMap, host: &str, port: u16) -> Result<()> {
    let listener = tokio::net::TcpListener::bind((host, port))
        .await
        .with_context(|| format!("cannot listen on {host}:{port}"))?;
    let app = App {
        service: Service::default(),
        scopes: Arc::new(scopes),
    };
    log::info!("Serving REST + MCP on http://{}", listener.local_addr()?);
    for route in [
        "GET  /health",
        "GET  /content?path=...&snippet=...&query=...&context_lines=...",
        "GET  /search?q=...&top_k=5&scope=...",
        "GET  /duplicates?file=...&threshold=0.85&scope=...",
        "GET/POST /reindex",
        "MCP  /mcp  (streamable HTTP transport)",
    ] {
        log::info!("  {route}");
    }

    let loading = app.clone();
    tokio::spawn(async move {
        let service = loading.service.clone();
        let work = move || loading.service.load(&loading.scopes.union());
        if let Err(e) = tokio::task::spawn_blocking(work).await {
            service.fail(format!("loading the index panicked: {e}"));
        }
    });

    // Open MCP streams never end on their own, so there is no point in
    // waiting for them when stopping.
    let service = app.service.clone();
    tokio::select! {
        served = axum::serve(listener, router(app)) => served.context("the server failed")?,
        stopped = stop_signal() => stopped?,
    }
    log::info!("Stopping");
    tokio::task::spawn_blocking(move || service.save())
        .await
        .context("the last save failed")
}

/// Wait for SIGTERM or SIGINT.
pub async fn stop_signal() -> Result<()> {
    use tokio::signal::unix::{signal, SignalKind};
    let mut terminate = signal(SignalKind::terminate())?;
    let mut interrupt = signal(SignalKind::interrupt())?;
    tokio::select! {
        _ = terminate.recv() => {}
        _ = interrupt.recv() => {}
    }
    Ok(())
}

fn router(app: App) -> Router {
    let mut sessions = LocalSessionManager::default();
    sessions.session_config.keep_alive = Some(MCP_SESSION_IDLE);
    let source = Source::Http(app.service.clone(), app.scopes.clone());
    // The Python server accepts any host name, and remote clients rely on it.
    let config = StreamableHttpServerConfig::default().disable_allowed_hosts();
    let mcp = StreamableHttpService::new(
        move || Ok(Tools(source.clone())),
        Arc::new(sessions),
        config,
    );
    let mcp = Router::new()
        .route_service("/mcp", mcp)
        .layer(from_fn_with_state(app.clone(), require_scope));
    Router::new()
        .route("/health", get(health))
        .route("/search", get(search))
        .route("/duplicates", get(duplicates))
        .route("/content", get(content))
        .route("/reindex", get(reindex).post(reindex))
        .method_not_allowed_fallback(not_found)
        .with_state(app)
        .merge(mcp)
        .fallback(not_found)
}

async fn not_found() -> Response {
    (StatusCode::NOT_FOUND, "Not Found").into_response()
}

fn reply(status: StatusCode, body: Value) -> Response {
    (status, Json(body)).into_response()
}

fn bad_request(error: impl Into<Value>) -> Response {
    reply(StatusCode::BAD_REQUEST, json!({"error": error.into()}))
}

fn coded(status: StatusCode, code: &str, message: impl Into<String>) -> Response {
    reply(
        status,
        json!({"error": {"code": code, "message": message.into()}}),
    )
}

fn internal(error: &anyhow::Error) -> Response {
    log::error!("Request failed: {error:#}");
    reply(
        StatusCode::INTERNAL_SERVER_ERROR,
        json!({"error": format!("{error:#}")}),
    )
}

async fn require_scope(Extract(app): Extract<App>, request: Request, next: Next) -> Response {
    match app
        .scopes
        .resolve(request.uri().query().unwrap_or_default())
    {
        Ok(_) => next.run(request).await,
        Err(e) => bad_request(e.token()),
    }
}

/// The parameters of a request; the last one wins when a name is repeated.
struct Parameters(Vec<(String, String)>);

impl Parameters {
    fn of(uri: &Uri) -> Self {
        Self(parameters(uri.query().unwrap_or_default()).collect())
    }

    fn get(&self, name: &str) -> Option<&str> {
        self.0
            .iter()
            .rev()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    fn required(&self, name: &str) -> Option<String> {
        self.get(name)
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
    }

    fn number<T: std::str::FromStr>(&self, name: &str, default: T) -> Result<T> {
        self.get(name).map_or(Ok(default), |value| {
            value
                .trim_matches(is_space)
                .parse()
                .ok()
                .with_context(|| format!("invalid value for '{name}': {value:?}"))
        })
    }
}

impl App {
    fn scope(&self, uri: &Uri) -> Result<Vec<PathBuf>, Response> {
        self.scopes
            .resolve(uri.query().unwrap_or_default())
            .map_err(|e| bad_request(e.token()))
    }

    fn index(&self) -> Result<Arc<Index>, Response> {
        match self.service.state() {
            State::Ready(index) => Ok(index),
            _ => Err((
                StatusCode::SERVICE_UNAVAILABLE,
                [(header::RETRY_AFTER, "5")],
                Json(json!({"error": "indexing in progress", "ready": false})),
            )
                .into_response()),
        }
    }
}

/// Run blocking work away from the threads that serve connections.
async fn blocking(work: impl FnOnce() -> Result<Response> + Send + 'static) -> Response {
    match tokio::task::spawn_blocking(work).await {
        Ok(Ok(response)) => response,
        Ok(Err(e)) => internal(&e),
        Err(e) => internal(&e.into()),
    }
}

async fn health(Extract(app): Extract<App>) -> Response {
    let paths: Vec<String> = app
        .scopes
        .union()
        .iter()
        .map(|p| p.display().to_string())
        .collect();
    match app.service.state() {
        State::Ready(index) => reply(
            StatusCode::OK,
            json!({"status": "ok", "ready": true, "paths": paths, "indexed_files": index.len()}),
        ),
        State::Indexing => reply(
            StatusCode::OK,
            json!({"status": "indexing", "ready": false, "paths": paths}),
        ),
        State::Failed(error) => reply(
            StatusCode::INTERNAL_SERVER_ERROR,
            json!({"status": "error", "ready": false, "error": error, "paths": paths}),
        ),
    }
}

async fn search(Extract(app): Extract<App>, uri: Uri) -> Response {
    let given = Parameters::of(&uri);
    let Some(query) = given.required("q") else {
        return bad_request("Missing 'q' parameter");
    };
    let (scope, index) = match app.scope(&uri).and_then(|scope| Ok((scope, app.index()?))) {
        Ok(found) => found,
        Err(refusal) => return refusal,
    };
    blocking(move || {
        let hits = index.search(&query, given.number("top_k", 5)?, Some(&scope))?;
        Ok(reply(
            StatusCode::OK,
            json!({"query": query, "results": hits_json(&hits), "count": hits.len()}),
        ))
    })
    .await
}

async fn duplicates(Extract(app): Extract<App>, uri: Uri) -> Response {
    let given = Parameters::of(&uri);
    let Some(file) = given.required("file") else {
        return bad_request("Missing 'file' parameter");
    };
    let (scope, index) = match app.scope(&uri).and_then(|scope| Ok((scope, app.index()?))) {
        Ok(found) => found,
        Err(refusal) => return refusal,
    };
    blocking(move || {
        let threshold = given.number("threshold", DUPLICATE_THRESHOLD)?;
        Ok(match index.duplicates(file.as_ref(), threshold, Some(&scope))? {
            Ok(hits) => reply(
                StatusCode::OK,
                json!({"file": file, "threshold": threshold, "duplicates": hits_json(&hits), "count": hits.len()}),
            ),
            Err(message) => bad_request(message),
        })
    })
    .await
}

async fn content(Extract(app): Extract<App>, uri: Uri) -> Response {
    let given = Parameters::of(&uri);
    let Some(path) = given.required("path") else {
        return coded(
            StatusCode::BAD_REQUEST,
            "MISSING_PATH",
            "Missing 'path' parameter",
        );
    };
    let (scope, index) = match app.scope(&uri).and_then(|scope| Ok((scope, app.index()?))) {
        Ok(found) => found,
        Err(refusal) => return refusal,
    };
    let Ok(context_lines) = given.number("context_lines", 20) else {
        return coded(
            StatusCode::BAD_REQUEST,
            "INVALID_CONTEXT_LINES",
            "Invalid 'context_lines' parameter",
        );
    };
    let excerpt = Excerpt {
        snippet: given
            .get("snippet")
            .is_some_and(|v| v.eq_ignore_ascii_case("true")),
        query: given.get("query").map(str::to_owned),
        context_lines,
    };
    blocking(move || {
        Ok(match index.content(&path, &excerpt, Some(&scope)) {
            Ok(c) => reply(
                StatusCode::OK,
                json!({"path": c.path, "content": c.content, "mode": c.mode}),
            ),
            Err(ContentError::OutsideRoots) => coded(
                StatusCode::BAD_REQUEST,
                "PATH_OUTSIDE_ROOTS",
                "path not in indexed roots",
            ),
            Err(ContentError::NotFound) => coded(
                StatusCode::NOT_FOUND,
                "FILE_NOT_FOUND",
                format!("file not found: {path}"),
            ),
            Err(ContentError::Unreadable) => coded(
                StatusCode::UNPROCESSABLE_ENTITY,
                "UNREADABLE_FILE",
                format!("could not read file: {path}"),
            ),
        })
    })
    .await
}

async fn reindex(Extract(app): Extract<App>) -> Response {
    let index = match app.index() {
        Ok(index) => index,
        Err(refusal) => return refusal,
    };
    blocking(move || {
        Ok(if index.rebuild() {
            reply(
                StatusCode::OK,
                json!({"status": "ok", "message": "Reindex complete", "indexed_files": index.len()}),
            )
        } else {
            coded(
                StatusCode::CONFLICT,
                "REINDEX_IN_PROGRESS",
                "Another index rebuild is already in progress; retry once it completes",
            )
        })
    })
    .await
}
