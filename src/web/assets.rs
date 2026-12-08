//! Fixed compile-time assets; no filesystem reads or external frontend runtime.
use axum::{Router, http::header, response::Html, routing::get};

const MONITOR: &str = include_str!("../../web/monitor.html");

pub(super) fn routes<S: Clone + Send + Sync + 'static>() -> Router<S> {
    // The old instructions bookmark is a passive view of Sources. No monitor
    // module means no requests for local logs until the user follows a link.
    let instructions = MONITOR
        .replace(
            "Tell-Tail · Live monitor",
            "Tell-Tail · How to add agent activity",
        )
        .replace(r#"<script type="module" src="/monitor.mjs"></script>"#, "")
        .replace(
            r#"data-collector="standalone""#,
            r#"data-collector="standalone" data-guide"#,
        );
    files()
        .route("/monitor", get(|| async { Html(MONITOR) }))
        .route("/activity", get(move || async move { Html(instructions) }))
        .route("/", get(|| async { Html(MONITOR) }))
        .route(
            "/logs",
            get(|| async { Html(include_str!("../../web/index.html")) }),
        )
}

pub(super) fn files<S: Clone + Send + Sync + 'static>() -> Router<S> {
    let mut routes = Router::new();
    for (path, mime, content) in [
        (
            "/monitor.css",
            "text/css; charset=utf-8",
            include_str!("../../web/monitor.css"),
        ),
        (
            "/monitor-frame.mjs",
            "text/javascript; charset=utf-8",
            include_str!("../../web/monitor-frame.mjs"),
        ),
        (
            "/time-strip.mjs",
            "text/javascript; charset=utf-8",
            include_str!("../../web/time-strip.mjs"),
        ),
        (
            "/tool-facts.mjs",
            "text/javascript; charset=utf-8",
            include_str!("../../web/tool-facts.mjs"),
        ),
        (
            "/monitor-inspect.mjs",
            "text/javascript; charset=utf-8",
            include_str!("../../web/monitor-inspect.mjs"),
        ),
        (
            "/monitor.mjs",
            "text/javascript; charset=utf-8",
            include_str!("../../web/monitor.mjs"),
        ),
        (
            "/log-sources.mjs",
            "text/javascript; charset=utf-8",
            include_str!("../../web/log-sources.mjs"),
        ),
        (
            "/log-sources.css",
            "text/css; charset=utf-8",
            include_str!("../../web/log-sources.css"),
        ),
        (
            "/workspace.css",
            "text/css; charset=utf-8",
            include_str!("../../web/workspace.css"),
        ),
        (
            "/workspace.mjs",
            "text/javascript; charset=utf-8",
            include_str!("../../web/workspace.mjs"),
        ),
        (
            "/preferences.mjs",
            "text/javascript; charset=utf-8",
            include_str!("../../web/preferences.mjs"),
        ),
        (
            "/dashboard.css",
            "text/css; charset=utf-8",
            include_str!("../../web/dashboard.css"),
        ),
        (
            "/dashboard.mjs",
            "text/javascript; charset=utf-8",
            include_str!("../../web/dashboard.mjs"),
        ),
        (
            "/frame.mjs",
            "text/javascript; charset=utf-8",
            include_str!("../../web/frame.mjs"),
        ),
        (
            "/render.mjs",
            "text/javascript; charset=utf-8",
            include_str!("../../web/render.mjs"),
        ),
        (
            "/logo.svg",
            "image/svg+xml",
            include_str!("../../web/logo.svg"),
        ),
        (
            "/favicon.svg",
            "image/svg+xml",
            include_str!("../../web/favicon.svg"),
        ),
    ] {
        routes = routes.route(
            path,
            get(move || async move { ([(header::CONTENT_TYPE, mime)], content) }),
        );
    }
    routes
}
