//! Read one bounded bundle and serve its immutable evidence with embedded assets.
use super::{CONNECTIONS, activity::offline, browser, connection, request_status, secure_response};
use crate::{
    incident::{Bundle, MAX_BYTES},
    platform::open_regular,
    runtime::Signals,
};
use axum::{
    Router,
    extract::{Request, State},
    http::header,
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::get,
};
use clap::{Parser, Subcommand};
use std::{
    io::{self, Read},
    net::Ipv4Addr,
    path::PathBuf,
    sync::{Arc, atomic::Ordering},
    time::Duration,
};
use tokio::{sync::Semaphore, task::JoinSet};

#[derive(Parser)]
#[command(
    name = "tell-tail incident",
    about = "Inspect portable Tell-Tail evidence offline"
)]
pub struct Args {
    #[command(subcommand)]
    command: Command,
}
#[derive(Subcommand)]
enum Command {
    /// Open a frozen incident in the read-only local viewer. Press Ctrl-C to close.
    Open {
        file: PathBuf,
        /// Print the local URL without launching a browser.
        #[arg(long)]
        no_open: bool,
    },
}
pub fn run(args: Args) -> io::Result<()> {
    let Command::Open { file, no_open } = args.command;
    let mut bytes = Vec::new();
    open_regular(&file)?
        .take((MAX_BYTES + 1) as u64)
        .read_to_end(&mut bytes)?;
    let b = Bundle::decode(&bytes).map_err(io::Error::other)?;
    let routes = offline::routes(b).map_err(io::Error::other)?;
    let signals = Signals::install()?;
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(serve(routes, !no_open, &signals))
}
async fn guard(State(host): State<String>, req: Request, next: Next) -> Response {
    let r = match request_status(&req, &host) {
        Some(status) => status.into_response(),
        None => next.run(req).await,
    };
    secure_response(r)
}
async fn serve(mut routes: Router, open: bool, signals: &Signals) -> io::Result<()> {
    let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
    let host = listener.local_addr()?.to_string();
    for (path, mime, content) in [
        (
            "/",
            "text/html; charset=utf-8",
            include_str!("../../web/incident.html"),
        ),
        (
            "/incident.mjs",
            "text/javascript",
            include_str!("../../web/incident.mjs"),
        ),
        (
            "/activity-format.mjs",
            "text/javascript",
            include_str!("../../web/activity-format.mjs"),
        ),
        (
            "/preferences.mjs",
            "text/javascript",
            include_str!("../../web/preferences.mjs"),
        ),
        (
            "/reliability-render.mjs",
            "text/javascript",
            include_str!("../../web/reliability-render.mjs"),
        ),
        (
            "/activity.css",
            "text/css",
            include_str!("../../web/activity.css"),
        ),
        (
            "/reliability.css",
            "text/css",
            include_str!("../../web/reliability.css"),
        ),
        (
            "/workspace.css",
            "text/css",
            include_str!("../../web/workspace.css"),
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
    let routes = routes.layer(middleware::from_fn_with_state(host.clone(), guard));
    let url = format!("http://{host}/");
    eprintln!("Incident web {url}");
    let mut browser = open
        .then(|| {
            browser::Browser::open(&url)
                .map_err(|_| browser::report_failure())
                .ok()
        })
        .flatten();
    let slots = Arc::new(Semaphore::new(CONNECTIONS));
    let mut tasks = JoinSet::new();
    let mut tick = tokio::time::interval(Duration::from_millis(100));
    while signals.requested.load(Ordering::Relaxed) == 0 {
        tokio::select! {
            _=tick.tick()=>{if browser.as_mut().is_some_and(browser::Browser::failed){browser::report_failure();}}
            _=tasks.join_next(),if !tasks.is_empty()=>{}
            accepted=listener.accept()=>{
                let (socket,_)=accepted?;
                if let Ok(permit)=slots.clone().try_acquire_owned(){tasks.spawn(connection(socket,routes.clone(),permit));}
            }
        }
    }
    Ok(())
}
