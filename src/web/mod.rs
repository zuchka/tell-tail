//! Single optional authenticated ephemeral Web UI (`--web`).
//!
//! Security improvements over Tell-Tail v0.7:
//! - Binds ephemeral `127.0.0.1:0` (never hardcoded unauthenticated `:61193`).
//! - Random 256-bit per-launch token exchanged once on `/auth?t=...` into an
//!   `HttpOnly; SameSite=Strict` session cookie (constant-time verified on every route).
//! - Exact `Host` & `Origin` defense against DNS rebinding and CSRF.
//! - Strictly read-only: ZERO arbitrary file-add or mutating HTTP endpoints.
//! - True push SSE via `tokio::sync::broadcast` wrapped in salvaged `ProgressIo`
//!   (zero 200ms polling; 20s SSE keepalive heartbeat only).

pub mod socket;

use crate::{
    platform,
    store::{QueryFilter, Store, event_matches_cwd_prefix},
    web::socket::ProgressIo,
};
use axum::{
    Json, Router,
    body::Body,
    extract::{Path, Query, Request, State},
    http::{HeaderValue, Method, StatusCode, header},
    middleware::{self, Next},
    response::{
        IntoResponse, Redirect, Response,
        sse::{Event as SseEvent, KeepAlive, Sse},
    },
    routing::get,
};
use futures_util::stream;
use hyper::server::conn::http1;
use hyper_util::{
    rt::{TokioIo, TokioTimer},
    service::TowerToHyperService,
};
use serde::Deserialize;
use std::{
    convert::Infallible,
    io,
    net::{Ipv4Addr, SocketAddr},
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::{
    net::TcpListener,
    sync::{Semaphore, watch},
};

const INDEX_HTML: &str = include_str!("../../web/index.html");
const APP_MJS: &str = include_str!("../../web/app.mjs");
const STYLE_CSS: &str = include_str!("../../web/style.css");
const LOGO_SVG: &str = include_str!("../../web/logo.svg");
const FAVICON_SVG: &str = include_str!("../../web/favicon.svg");

const MAX_CONNECTIONS: usize = 32;
const MAX_SSE_STREAMS: usize = 8;
const WRITE_PROGRESS_TIMEOUT: Duration = Duration::from_secs(5);
const LAUNCH_TOKEN_TTL: Duration = Duration::from_secs(30);
const CSP_HEADER: &str = "default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; img-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'";

struct LaunchToken {
    secret: String,
    expires_at: Instant,
    launcher_file: Option<PathBuf>,
}

impl LaunchToken {
    fn cleanup_launcher(&mut self) {
        if let Some(path) = self.launcher_file.take() {
            let _ = std::fs::remove_file(path);
        }
    }
}

pub struct WebServerLaunch {
    pub auth_url: String,
    pub launcher_file: Option<PathBuf>,
    pub handle: tokio::task::JoinHandle<()>,
}

#[derive(Clone)]
struct AppState {
    store: Arc<Store>,
    default_project_id: Option<String>,
    default_project_path_prefix: Option<String>,
    default_theme: Option<&'static str>,
    host: String,
    launch_token: Arc<Mutex<Option<LaunchToken>>>,
    session_cookie: String,
    sse_permits: Arc<Semaphore>,
}

fn random_hex_256() -> io::Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| io::Error::other(format!("getrandom failed: {e}")))?;
    let mut out = String::with_capacity(64);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(out, "{b:02x}");
    }
    Ok(out)
}

fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// Write an owner-only `0600` ephemeral HTML meta-refresh redirect file so
/// launching the browser via `open` / `xdg-open` never leaks the auth secret in `ps aux`.
pub fn write_private_launch_html(auth_url: &str) -> io::Result<PathBuf> {
    use std::io::Write;
    let html = format!(
        "<!doctype html><meta charset=\"utf-8\"><meta http-equiv=\"refresh\" content=\"0;url={auth_url}\"><title>Opening Tell-Tail…</title>"
    );
    let mut tmp = tempfile::Builder::new()
        .prefix("tt-open-")
        .suffix(".html")
        .tempfile()?;
    tmp.write_all(html.as_bytes())?;
    tmp.flush()?;
    let (_, path) = tmp.keep().map_err(|e| e.error)?;
    platform::set_private_file_mode(&path)?;
    Ok(path)
}

pub async fn spawn_web_server(
    store: Arc<Store>,
    default_project_id: Option<String>,
    default_project_path_prefix: Option<String>,
    default_theme: Option<&'static str>,
    create_launcher: bool,
    mut shutdown: watch::Receiver<bool>,
) -> io::Result<WebServerLaunch> {
    let listener = TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0))).await?;
    let addr = listener.local_addr()?;
    let host = format!("127.0.0.1:{}", addr.port());
    let launch_secret = random_hex_256()?;
    let session_cookie = random_hex_256()?;
    let auth_url = format!("http://{host}/auth?t={launch_secret}");
    let launcher_file = if create_launcher {
        write_private_launch_html(&auth_url).ok()
    } else {
        None
    };

    let launch_token = Arc::new(Mutex::new(Some(LaunchToken {
        secret: launch_secret,
        expires_at: Instant::now() + LAUNCH_TOKEN_TTL,
        launcher_file: launcher_file.clone(),
    })));
    let token_for_cleanup = launch_token.clone();
    let token_for_ttl = launch_token.clone();
    let mut ttl_shutdown = shutdown.clone();
    tokio::spawn(async move {
        tokio::select! {
            _ = ttl_shutdown.changed() => {}
            _ = tokio::time::sleep(LAUNCH_TOKEN_TTL) => {}
        }
        if let Some(mut tok) = token_for_ttl.lock().unwrap().take() {
            tok.cleanup_launcher();
        }
    });

    let state = AppState {
        store,
        default_project_id,
        default_project_path_prefix,
        default_theme,
        host,
        launch_token,
        session_cookie,
        sse_permits: Arc::new(Semaphore::new(MAX_SSE_STREAMS)),
    };

    let router = build_router(state);

    let handle = tokio::spawn(async move {
        let permits = Arc::new(Semaphore::new(MAX_CONNECTIONS));
        loop {
            tokio::select! {
                _ = shutdown.changed() => {
                    if *shutdown.borrow() {
                        break;
                    }
                }
                accepted = listener.accept() => {
                    let Ok((stream, _)) = accepted else { break; };
                    let Ok(permit) = permits.clone().try_acquire_owned() else {
                        continue;
                    };
                    let svc = TowerToHyperService::new(router.clone());
                    tokio::spawn(async move {
                        let _permit = permit;
                        let io = TokioIo::new(ProgressIo::new(stream, WRITE_PROGRESS_TIMEOUT));
                        let _ = http1::Builder::new()
                            .timer(TokioTimer::new())
                            .keep_alive(true)
                            .header_read_timeout(Duration::from_secs(5))
                            .max_headers(32)
                            .serve_connection(io, svc)
                            .await;
                    });
                }
            }
        }
        // Always clean up any unredeemed ephemeral redirect file on shutdown.
        if let Some(mut tok) = token_for_cleanup.lock().unwrap().take() {
            tok.cleanup_launcher();
        }
    });

    Ok(WebServerLaunch {
        auth_url,
        launcher_file,
        handle,
    })
}

fn build_router(state: AppState) -> Router {
    Router::new()
        .route("/auth", get(handle_auth))
        .route("/", get(handle_index))
        .route("/app.mjs", get(handle_app_js))
        .route("/style.css", get(handle_style_css))
        .route("/logo.svg", get(handle_logo_svg))
        .route("/favicon.svg", get(handle_favicon_svg))
        .route("/api/health", get(handle_health))
        .route("/api/sources", get(handle_sources))
        .route("/api/query", get(handle_query))
        .route("/api/event/{seq}", get(handle_detail))
        .route("/api/events", get(handle_sse))
        .layer(middleware::from_fn_with_state(state.clone(), security_gate))
        .with_state(state)
}

async fn security_gate(State(app): State<AppState>, req: Request<Body>, next: Next) -> Response {
    // Strictly read-only HTTP surface.
    if req.method() != Method::GET {
        return with_security_headers((StatusCode::METHOD_NOT_ALLOWED, "GET only").into_response());
    }

    // Exact Host check defends against DNS rebinding.
    let hosts: Vec<_> = req.headers().get_all(header::HOST).iter().collect();
    if hosts.len() != 1 || hosts[0].to_str().ok() != Some(app.host.as_str()) {
        return with_security_headers((StatusCode::FORBIDDEN, "invalid host").into_response());
    }

    // Exact Origin check (when present) defends against cross-origin browser requests.
    let expected_origin = format!("http://{}", app.host);
    let origins: Vec<_> = req.headers().get_all(header::ORIGIN).iter().collect();
    if !origins.is_empty()
        && (origins.len() != 1 || origins[0].to_str().ok() != Some(expected_origin.as_str()))
    {
        return with_security_headers((StatusCode::FORBIDDEN, "invalid origin").into_response());
    }

    // Every route except `/auth` requires the authenticated HttpOnly session cookie.
    if req.uri().path() != "/auth" && !has_valid_session_cookie(&req, &app.session_cookie) {
        return with_security_headers(
            (
                StatusCode::UNAUTHORIZED,
                "authentication required — open the launch URL printed by `tt`",
            )
                .into_response(),
        );
    }

    with_security_headers(next.run(req).await)
}

fn has_valid_session_cookie(req: &Request<Body>, expected: &str) -> bool {
    cookie_header_matches(req.headers(), expected)
}

fn cookie_header_matches(headers: &axum::http::HeaderMap, expected: &str) -> bool {
    for hdr in headers.get_all(header::COOKIE) {
        if let Ok(s) = hdr.to_str() {
            for part in s.split(';') {
                let part = part.trim();
                if let Some(val) = part.strip_prefix("tt_session=")
                    && ct_eq(val.as_bytes(), expected.as_bytes())
                {
                    return true;
                }
            }
        }
    }
    false
}

fn with_security_headers(mut resp: Response) -> Response {
    let h = resp.headers_mut();
    h.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(CSP_HEADER),
    );
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    h.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    resp
}

#[derive(Deserialize)]
struct AuthQuery {
    t: Option<String>,
}

async fn handle_auth(
    State(app): State<AppState>,
    Query(q): Query<AuthQuery>,
    headers: axum::http::HeaderMap,
) -> Response {
    if cookie_header_matches(&headers, &app.session_cookie) {
        return Redirect::to("/").into_response();
    }
    let Some(token) = q.t else {
        return (StatusCode::UNAUTHORIZED, "missing launch token").into_response();
    };
    enum AuthCheck {
        Valid,
        Expired,
        Invalid,
    }
    let check = {
        let mut guard = app.launch_token.lock().unwrap();
        match guard.as_ref() {
            Some(tok) if Instant::now() > tok.expires_at => {
                if let Some(mut expired) = guard.take() {
                    expired.cleanup_launcher();
                }
                AuthCheck::Expired
            }
            Some(tok) if ct_eq(token.as_bytes(), tok.secret.as_bytes()) => {
                // True single-use exchange: consume token and remove private launcher HTML.
                if let Some(mut used) = guard.take() {
                    used.cleanup_launcher();
                }
                AuthCheck::Valid
            }
            _ => AuthCheck::Invalid,
        }
    };
    match check {
        AuthCheck::Expired => {
            return (
                StatusCode::UNAUTHORIZED,
                "launch token expired — restart `tt --web` for a fresh link",
            )
                .into_response();
        }
        AuthCheck::Invalid => {
            return (
                StatusCode::UNAUTHORIZED,
                "invalid or already-used launch token",
            )
                .into_response();
        }
        AuthCheck::Valid => {}
    }
    // Return a 200 OK same-origin HTML meta-refresh instead of a 303 redirect:
    // when launched from the private `file://` redirect HTML (`--open`), browsers
    // treat a 303 chain as cross-site and withhold `SameSite=Strict` cookies,
    // whereas a meta-refresh from `http://127.0.0.1:PORT/auth` -> `/` is strictly
    // same-origin so `SameSite=Strict` always attaches on first load.
    let html = "<!doctype html><meta charset=\"utf-8\"><meta http-equiv=\"refresh\" content=\"0;url=/\"><title>Tell-Tail</title><a href=\"/\">Continue to Tell-Tail</a>";
    let mut resp = (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
        html,
    )
        .into_response();
    let cookie = format!(
        "tt_session={}; HttpOnly; SameSite=Strict; Path=/",
        app.session_cookie
    );
    if let Ok(val) = HeaderValue::from_str(&cookie) {
        resp.headers_mut().insert(header::SET_COOKIE, val);
    }
    resp
}

async fn handle_index() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
        INDEX_HTML,
    )
}

async fn handle_app_js() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
        APP_MJS,
    )
}

async fn handle_style_css() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/css; charset=utf-8")],
        STYLE_CSS,
    )
}

async fn handle_logo_svg() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "image/svg+xml; charset=utf-8")],
        LOGO_SVG,
    )
}

async fn handle_favicon_svg() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "image/svg+xml; charset=utf-8")],
        FAVICON_SVG,
    )
}

async fn handle_health(State(app): State<AppState>) -> Response {
    let store = app.store.clone();
    let scoped = app.default_project_id.is_some();
    let default_theme = app.default_theme;
    match tokio::task::spawn_blocking(move || store.health()).await {
        Ok(Ok(h)) => Json(serde_json::json!({
            "ephemeral": h.ephemeral,
            "db_path": h.db_path,
            "db_bytes": h.db_bytes,
            "total_events": h.total_events,
            "total_blobs": h.total_blobs,
            "latest_seq": h.latest_seq,
            "scoped": scoped,
            "default_theme": default_theme,
        }))
        .into_response(),
        Ok(Err(e)) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

#[derive(Deserialize)]
struct ScopeParams {
    all_projects: Option<bool>,
}

async fn handle_sources(State(app): State<AppState>, Query(p): Query<ScopeParams>) -> Response {
    let (proj, prefix) = if p.all_projects.unwrap_or(false) {
        (None, None)
    } else {
        (
            app.default_project_id.clone(),
            app.default_project_path_prefix.clone(),
        )
    };
    let store = app.store.clone();
    match tokio::task::spawn_blocking(move || store.sources(proj.as_deref(), prefix.as_deref()))
        .await
    {
        Ok(Ok(list)) => Json(list).into_response(),
        Ok(Err(e)) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

#[derive(Deserialize)]
struct QueryParams {
    source: Option<String>,
    tool: Option<String>,
    text: Option<String>,
    failed: Option<bool>,
    exit_nonzero: Option<bool>,
    limit: Option<usize>,
    after_seq: Option<u64>,
    all_projects: Option<bool>,
}

async fn handle_query(State(app): State<AppState>, Query(p): Query<QueryParams>) -> Response {
    let (project_id, project_path_prefix) = if p.all_projects.unwrap_or(false) {
        (None, None)
    } else {
        (
            app.default_project_id.clone(),
            app.default_project_path_prefix.clone(),
        )
    };
    let filter = QueryFilter {
        include_unscoped_mcp: project_id.is_some(),
        project_id,
        project_path_prefix,
        source_name: p.source.filter(|s| !s.is_empty()),
        tool_name: p.tool.filter(|s| !s.is_empty()),
        text: p.text.filter(|s| !s.is_empty()),
        failed_only: p.failed.unwrap_or(false),
        exit_nonzero: p.exit_nonzero.unwrap_or(false),
        after_seq: p.after_seq,
        limit: p.limit.unwrap_or(200).min(1000),
        ..Default::default()
    };
    let store = app.store.clone();
    match tokio::task::spawn_blocking(move || store.query(&filter)).await {
        Ok(Ok(events)) => Json(serde_json::json!({
            "schema_version": 1,
            "events": events,
        }))
        .into_response(),
        Ok(Err(e)) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

async fn handle_detail(State(app): State<AppState>, Path(seq): Path<u64>) -> Response {
    let store = app.store.clone();
    match tokio::task::spawn_blocking(move || store.detail(seq)).await {
        Ok(Ok(Some(detail))) => Json(detail).into_response(),
        Ok(Ok(None)) => (StatusCode::NOT_FOUND, "event not found").into_response(),
        Ok(Err(e)) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

/// True push SSE driven directly by `Store::subscribe()`, with `Last-Event-ID` replay.
async fn handle_sse(
    State(app): State<AppState>,
    Query(p): Query<ScopeParams>,
    headers: axum::http::HeaderMap,
) -> Response {
    let Ok(permit) = app.sse_permits.clone().try_acquire_owned() else {
        return (StatusCode::TOO_MANY_REQUESTS, "too many live streams").into_response();
    };
    let rx = app.store.subscribe();
    let (project_filter, prefix_filter) = if p.all_projects.unwrap_or(false) {
        (None, None)
    } else {
        (
            app.default_project_id.clone(),
            app.default_project_path_prefix.clone(),
        )
    };

    let last_id = headers
        .get("last-event-id")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.trim().parse::<u64>().ok());
    let replay: std::collections::VecDeque<crate::event::Event> = if let Some(after) = last_id {
        let store = app.store.clone();
        let pf = project_filter.clone();
        let pfx = prefix_filter.clone();
        let mut missed = tokio::task::spawn_blocking(move || {
            store
                .query(&QueryFilter {
                    include_unscoped_mcp: pf.is_some(),
                    project_id: pf,
                    project_path_prefix: pfx,
                    after_seq: Some(after),
                    limit: 500,
                    ..Default::default()
                })
                .unwrap_or_default()
        })
        .await
        .unwrap_or_default();
        missed.reverse();
        missed.into()
    } else {
        std::collections::VecDeque::new()
    };

    let s = stream::unfold(
        (rx, permit, project_filter, prefix_filter, replay),
        |(mut rx, permit, proj, pfx, mut replay)| async move {
            if let Some(ev) = replay.pop_front() {
                let json = serde_json::to_string(&ev).unwrap_or_default();
                let sse_ev = SseEvent::default()
                    .id(ev.seq.to_string())
                    .event("event")
                    .data(json);
                return Some((
                    Ok::<SseEvent, Infallible>(sse_ev),
                    (rx, permit, proj, pfx, replay),
                ));
            }
            loop {
                match rx.recv().await {
                    Ok(ev) => {
                        if let Some(pid) = &proj {
                            let is_unscoped_mcp = ev.source_kind == crate::event::SourceKind::Mcp
                                && ev.project_id.is_none();
                            let matches_prefix = pfx
                                .as_deref()
                                .is_some_and(|prefix| event_matches_cwd_prefix(&ev, prefix));
                            if !is_unscoped_mcp
                                && !matches_prefix
                                && ev.project_id.as_deref() != Some(pid.as_str())
                            {
                                continue;
                            }
                        }
                        // Always emit live in-place `Running` updates (e.g. `tt wrap` 250ms chunks);
                        // the SPA deduplicates cleanly by `ev.seq`.
                        let json = serde_json::to_string(&ev).unwrap_or_default();
                        let sse_ev = SseEvent::default()
                            .id(ev.seq.to_string())
                            .event("event")
                            .data(json);
                        return Some((
                            Ok::<SseEvent, Infallible>(sse_ev),
                            (rx, permit, proj, pfx, replay),
                        ));
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                        let sse_ev = SseEvent::default().event("resync").data("{}");
                        return Some((
                            Ok::<SseEvent, Infallible>(sse_ev),
                            (rx, permit, proj, pfx, replay),
                        ));
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => return None,
                }
            }
        },
    );

    Sse::new(s)
        .keep_alive(
            KeepAlive::new()
                .interval(Duration::from_secs(20))
                .text("ping"),
        )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::Request as HttpRequest;
    use tower_service::Service;

    #[tokio::test]
    async fn web_router_rejects_unauthenticated_wrong_host_and_mutations_then_accepts_cookie() {
        let store = Store::ephemeral().unwrap();
        let launcher =
            write_private_launch_html("http://127.0.0.1:45678/auth?t=launch_secret_token").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&launcher).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "launcher HTML must be 0600");
        }
        let state = AppState {
            store: store.clone(),
            default_project_id: None,
            default_project_path_prefix: None,
            default_theme: None,
            host: "127.0.0.1:45678".into(),
            launch_token: Arc::new(Mutex::new(Some(LaunchToken {
                secret: "launch_secret_token".into(),
                expires_at: Instant::now() + LAUNCH_TOKEN_TTL,
                launcher_file: Some(launcher.clone()),
            }))),
            session_cookie: "session_secret_cookie".into(),
            sse_permits: Arc::new(Semaphore::new(4)),
        };
        let mut app = build_router(state);

        // 1. Unauthenticated GET /api/query -> 401
        let req = HttpRequest::builder()
            .uri("/api/query")
            .header(header::HOST, "127.0.0.1:45678")
            .body(Body::empty())
            .unwrap();
        let res = app.call(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);

        // 2. DNS rebinding Host -> 403
        let req = HttpRequest::builder()
            .uri("/api/query")
            .header(header::HOST, "evil.example.com:45678")
            .header(header::COOKIE, "tt_session=session_secret_cookie")
            .body(Body::empty())
            .unwrap();
        let res = app.call(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN);

        // 3. POST mutation -> 405 Method Not Allowed (strictly read-only!)
        let req = HttpRequest::builder()
            .method(Method::POST)
            .uri("/api/log-sources")
            .header(header::HOST, "127.0.0.1:45678")
            .header(header::COOKIE, "tt_session=session_secret_cookie")
            .body(Body::empty())
            .unwrap();
        let res = app.call(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::METHOD_NOT_ALLOWED);

        // 4. Token exchange on /auth sets HttpOnly; SameSite=Strict cookie ONCE
        //    and returns 200 same-origin meta-refresh so `file://` launchers work with SameSite=Strict.
        let req = HttpRequest::builder()
            .uri("/auth?t=launch_secret_token")
            .header(header::HOST, "127.0.0.1:45678")
            .body(Body::empty())
            .unwrap();
        let res = app.call(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let set_cookie = res
            .headers()
            .get(header::SET_COOKIE)
            .unwrap()
            .to_str()
            .unwrap();
        assert!(set_cookie.contains("tt_session=session_secret_cookie"));
        assert!(set_cookie.contains("HttpOnly"));
        assert!(set_cookie.contains("SameSite=Strict"));
        assert!(
            !launcher.exists(),
            "launcher HTML must be deleted immediately upon token redemption"
        );

        // 4b. Reusing the same one-time token without the cookie MUST fail with 401
        let req = HttpRequest::builder()
            .uri("/auth?t=launch_secret_token")
            .header(header::HOST, "127.0.0.1:45678")
            .body(Body::empty())
            .unwrap();
        let res = app.call(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);

        // 4c. Expired launch token MUST fail with 401
        let expired_state = AppState {
            store,
            default_project_id: None,
            default_project_path_prefix: None,
            default_theme: None,
            host: "127.0.0.1:45678".into(),
            launch_token: Arc::new(Mutex::new(Some(LaunchToken {
                secret: "expired_secret".into(),
                expires_at: Instant::now() - Duration::from_secs(1),
                launcher_file: None,
            }))),
            session_cookie: "session_secret_cookie".into(),
            sse_permits: Arc::new(Semaphore::new(4)),
        };
        let mut expired_app = build_router(expired_state);
        let req = HttpRequest::builder()
            .uri("/auth?t=expired_secret")
            .header(header::HOST, "127.0.0.1:45678")
            .body(Body::empty())
            .unwrap();
        let res = expired_app.call(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);

        // 5. Authenticated GET /api/query -> 200 with strict CSP
        let req = HttpRequest::builder()
            .uri("/api/query")
            .header(header::HOST, "127.0.0.1:45678")
            .header(header::COOKIE, "tt_session=session_secret_cookie")
            .body(Body::empty())
            .unwrap();
        let res = app.call(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(
            res.headers().get(header::CONTENT_SECURITY_POLICY).unwrap(),
            CSP_HEADER
        );

        // 6. SSE stream delivers live in-place `Running` updates (e.g. `tt wrap` streaming)
        //    AND Last-Event-ID replay includes unscoped Desktop MCP events!
        let sse_store = Store::ephemeral().unwrap();
        let sse_state = AppState {
            store: sse_store.clone(),
            default_project_id: Some("proj_x".into()),
            default_project_path_prefix: None,
            default_theme: None,
            host: "127.0.0.1:45678".into(),
            launch_token: Arc::new(Mutex::new(None)),
            session_cookie: "session_secret_cookie".into(),
            sse_permits: Arc::new(Semaphore::new(4)),
        };
        let mut sse_app = build_router(sse_state);
        // Seed an unscoped Desktop MCP event at seq=1, then reconnect with Last-Event-ID: 0
        sse_store
            .ingest(crate::event::NewEvent {
                ts_ms: crate::event::now_ms(),
                project_id: None,
                source_kind: crate::event::SourceKind::Mcp,
                source_name: "github".into(),
                session_id: Some("mcp1".into()),
                call_id: Some("rpc:1".into()),
                parent_call_id: None,
                event_kind: crate::event::EventKind::McpRpc,
                tool_name: Some("github.search".into()),
                host_status: Some(crate::event::HostStatus::Completed),
                tool_error: Some(false),
                exit_code: None,
                duration_ms: Some(12),
                severity: None,
                summary: "github.search ok".into(),
                input: None,
                output: None,
                metadata: None,
            })
            .unwrap();
        let req = HttpRequest::builder()
            .uri("/api/events")
            .header(header::HOST, "127.0.0.1:45678")
            .header(header::COOKIE, "tt_session=session_secret_cookie")
            .header("last-event-id", "0")
            .body(Body::empty())
            .unwrap();
        let res = sse_app.call(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        use futures_util::StreamExt;
        let mut body = res.into_body().into_data_stream();
        let first_frame = body.next().await.unwrap().unwrap();
        let first_txt = String::from_utf8_lossy(&first_frame);
        assert!(
            first_txt.contains("github.search ok"),
            "Last-Event-ID replay must include unscoped MCP events, got: {first_txt}"
        );
        // Now emit two live `Running` updates for the same `call_id` (same `seq`) — BOTH must stream!
        for step in ["chunk 1", "chunk 2"] {
            sse_store
                .ingest(crate::event::NewEvent {
                    ts_ms: crate::event::now_ms(),
                    project_id: Some("proj_x".into()),
                    source_kind: crate::event::SourceKind::Process,
                    source_name: "cargo".into(),
                    session_id: None,
                    call_id: Some("wrap-1".into()),
                    parent_call_id: None,
                    event_kind: crate::event::EventKind::ToolCall,
                    tool_name: Some("cargo".into()),
                    host_status: Some(crate::event::HostStatus::Running),
                    tool_error: None,
                    exit_code: None,
                    duration_ms: None,
                    severity: None,
                    summary: format!("$ cargo test ({step})"),
                    input: None,
                    output: Some(crate::event::RawBlob::new(
                        crate::event::BlobKind::Output,
                        step,
                    )),
                    metadata: None,
                })
                .unwrap();
        }
        let f1 = String::from_utf8_lossy(&body.next().await.unwrap().unwrap()).into_owned();
        let f2 = String::from_utf8_lossy(&body.next().await.unwrap().unwrap()).into_owned();
        assert!(
            f1.contains("chunk 1") && f2.contains("chunk 2"),
            "live Running updates dropped: {f1} / {f2}"
        );
    }

    #[tokio::test]
    async fn tcp_web_server_handles_real_http_without_hyper_timer_panic() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let store = Store::ephemeral().unwrap();
        let (stop_tx, stop_rx) = watch::channel(false);
        let launch = spawn_web_server(store, None, None, None, false, stop_rx)
            .await
            .unwrap();
        let auth_url = launch.auth_url;
        let handle = launch.handle;

        let stripped = auth_url.strip_prefix("http://").unwrap();
        let (host, path_and_query) = stripped.split_once('/').unwrap();
        let path_and_query = format!("/{path_and_query}");

        // Send a real HTTP/1.1 request over TCP (exercises hyper::http1::Builder + TokioTimer + ProgressIo)
        let mut stream = tokio::net::TcpStream::connect(host).await.unwrap();
        let req =
            format!("GET {path_and_query} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n");
        stream.write_all(req.as_bytes()).await.unwrap();
        let mut resp = String::new();
        stream.read_to_string(&mut resp).await.unwrap();
        assert!(
            resp.starts_with("HTTP/1.1 200"),
            "expected 200 same-origin meta-refresh from real TCP auth exchange, got: {resp}"
        );
        assert!(resp.contains("set-cookie: tt_session="));
        assert!(resp.contains("http-equiv=\"refresh\""));

        // Second request reusing the same one-time token MUST return 401
        let mut stream2 = tokio::net::TcpStream::connect(host).await.unwrap();
        stream2.write_all(req.as_bytes()).await.unwrap();
        let mut resp2 = String::new();
        stream2.read_to_string(&mut resp2).await.unwrap();
        assert!(
            resp2.starts_with("HTTP/1.1 401"),
            "one-time token must reject reuse, got: {resp2}"
        );

        let _ = stop_tx.send(true);
        let _ = handle.await;
    }

    #[test]
    fn web_css_preserves_dark_tokens_and_applies_signal_red_warm_stone_light_theme() {
        let (dark_block, light_block) = STYLE_CSS
            .split_once("[data-theme=\"light\"]")
            .expect("web/style.css must define [data-theme=\"light\"]");
        // Dark mode `:root` must stay byte-for-byte faithful to original Ding dark tokens
        assert!(dark_block.contains("--canvas: #171c19;"));
        assert!(dark_block.contains("--surface: #202722;"));
        assert!(dark_block.contains("--rail: #121713;"));
        assert!(dark_block.contains("--brand: #7ee787;"));
        assert!(dark_block.contains("--err: #f0a398;"));
        assert!(dark_block.contains("--err-bg: #3d2826;"));

        // Light mode uses Alabaster canvas, Warm Sage-Stone rail, Bell Green LIVE pill, and Signal Red
        assert!(light_block.contains("--canvas: #f7f6f2;"));
        assert!(light_block.contains("--rail: #eceee8;"));
        assert!(light_block.contains("--brand: #186a38;"));
        assert!(light_block.contains("--pill-live-bg: #7ee787;"));
        assert!(light_block.contains("--err: #c72634;"));
        assert!(light_block.contains("--err-bg: #fdecee;"));
        assert!(light_block.contains("@media (prefers-color-scheme: light)"));
        assert!(!light_block.contains("#a33c33"));
    }
}
