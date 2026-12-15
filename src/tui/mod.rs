//! Interactive TUI event loop with panic-safe terminal restoration and
//! zero-polling push refresh via `Store::subscribe()`.

pub mod render;
pub mod theme;

use crate::{
    store::{QueryFilter, Store},
    tui::{
        render::{AppState, InspectorTab, draw},
        theme::{Palette, ThemeChoice},
    },
};
use crossterm::{
    event::{self, Event as CEvent, KeyCode, KeyEventKind, KeyModifiers},
    execute,
    terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
};
use ratatui::{Terminal, backend::CrosstermBackend};
use std::{
    io::{self, IsTerminal, Write},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::sync::{mpsc, watch};

struct TerminalGuard;

impl TerminalGuard {
    fn enter() -> io::Result<Self> {
        let orig_hook = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let _ = disable_raw_mode();
            let _ = execute!(io::stdout(), LeaveAlternateScreen);
            orig_hook(info);
        }));
        enable_raw_mode()?;
        execute!(io::stdout(), EnterAlternateScreen)?;
        Ok(Self)
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        let _ = disable_raw_mode();
        let _ = execute!(io::stdout(), LeaveAlternateScreen);
    }
}

pub fn available() -> bool {
    io::stdout().is_terminal() && std::env::var("TERM").is_ok_and(|t| t != "dumb")
}

#[allow(clippy::too_many_arguments)]
pub async fn run_tui(
    title: String,
    project_id: Option<String>,
    project_path_prefix: Option<String>,
    store: Arc<Store>,
    initial_failed_only: bool,
    initial_all_projects: bool,
    discovery_notes: Vec<String>,
    web_url: Option<String>,
    theme_choice: ThemeChoice,
    shutdown: watch::Sender<bool>,
) -> io::Result<()> {
    let _guard = TerminalGuard::enter()?;
    let palette = Palette::detect_for(theme_choice);
    let mut terminal = Terminal::new(CrosstermBackend::new(io::stdout()))?;

    let mut app = AppState::new(title, palette);
    app.failed_only = initial_failed_only;
    app.all_projects = initial_all_projects || project_id.is_none();
    app.has_project_scope = project_id.is_some();
    app.discovery_notes = discovery_notes;
    app.web_url = web_url;

    let mut rx = store.subscribe();
    refresh_state(
        &mut app,
        &store,
        project_id.as_deref(),
        project_path_prefix.as_deref(),
    )?;

    // Dedicated blocking terminal input reader thread (true OS-level sleep on tty fd —
    // ZERO 50ms polling wakeups when idle!).
    let (key_tx, mut key_rx) = mpsc::unbounded_channel::<io::Result<CEvent>>();
    let input_stop = Arc::new(AtomicBool::new(false));
    let stop_flag = input_stop.clone();
    let _ = std::thread::Builder::new()
        .name("tt-tui-input".into())
        .spawn(move || {
            while !stop_flag.load(Ordering::Relaxed) {
                match event::read() {
                    Ok(ev) => {
                        if key_tx.send(Ok(ev)).is_err() {
                            break;
                        }
                    }
                    Err(err) => {
                        let _ = key_tx.send(Err(err));
                        break;
                    }
                }
            }
        });

    let mut dirty = true;
    let mut pending_live = false;
    let mut last_refresh = Instant::now() - Duration::from_secs(1);
    const COALESCE_WINDOW: Duration = Duration::from_millis(100);

    loop {
        if dirty {
            terminal.draw(|f| draw(f, &app))?;
            dirty = false;
        }

        let debounce_wait = async {
            if pending_live && !app.frozen {
                let remaining = COALESCE_WINDOW.saturating_sub(last_refresh.elapsed());
                tokio::time::sleep(remaining).await;
            } else {
                std::future::pending::<()>().await;
            }
        };

        tokio::select! {
            _ = debounce_wait => {
                while rx.try_recv().is_ok() {}
                refresh_state(
                    &mut app,
                    &store,
                    project_id.as_deref(),
                    project_path_prefix.as_deref(),
                )?;
                pending_live = false;
                last_refresh = Instant::now();
                dirty = true;
            }
            live = rx.recv() => {
                match live {
                    Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                        if !app.frozen {
                            if last_refresh.elapsed() >= COALESCE_WINDOW {
                                while rx.try_recv().is_ok() {}
                                refresh_state(
                                    &mut app,
                                    &store,
                                    project_id.as_deref(),
                                    project_path_prefix.as_deref(),
                                )?;
                                pending_live = false;
                                last_refresh = Instant::now();
                                dirty = true;
                            } else {
                                pending_live = true;
                            }
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
            input = key_rx.recv() => {
                let Some(ev_res) = input else { break; };
                match ev_res? {
                    CEvent::Resize(_, _) => {
                        dirty = true;
                    }
                    CEvent::Key(key) if key.kind == KeyEventKind::Press => {
                        app.status_flash = None;
                        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c')
                        {
                            break;
                        }
                        if app.search_editing {
                            match key.code {
                                KeyCode::Enter => {
                                    app.search_editing = false;
                                    refresh_state(
                                        &mut app,
                                        &store,
                                        project_id.as_deref(),
                                        project_path_prefix.as_deref(),
                                    )?;
                                }
                                KeyCode::Esc => {
                                    app.search_editing = false;
                                    app.search_query.clear();
                                    refresh_state(
                                        &mut app,
                                        &store,
                                        project_id.as_deref(),
                                        project_path_prefix.as_deref(),
                                    )?;
                                }
                                KeyCode::Backspace => {
                                    app.search_query.pop();
                                }
                                KeyCode::Char(c) => {
                                    app.search_query.push(c);
                                }
                                _ => {}
                            }
                            dirty = true;
                            continue;
                        }

                        let mut need_refresh = false;
                        let mut need_detail = false;

                        match key.code {
                            KeyCode::Char('q') => break,
                            KeyCode::Up | KeyCode::Char('k') => {
                                app.move_up();
                                need_detail = true;
                            }
                            KeyCode::Down | KeyCode::Char('j') => {
                                app.move_down();
                                need_detail = true;
                            }
                            KeyCode::Char('J') | KeyCode::PageDown => {
                                app.inspector_scroll = app.inspector_scroll.saturating_add(5);
                            }
                            KeyCode::Char('K') | KeyCode::PageUp => {
                                app.inspector_scroll = app.inspector_scroll.saturating_sub(5);
                            }
                            KeyCode::Home | KeyCode::Char('g') => {
                                app.selected_idx = 0;
                                app.inspector_scroll = 0;
                                need_detail = true;
                            }
                            KeyCode::End | KeyCode::Char('G') => {
                                app.selected_idx = app.events.len().saturating_sub(1);
                                app.inspector_scroll = 0;
                                need_detail = true;
                            }
                            KeyCode::Enter => {
                                app.narrow_inspect = true;
                                need_detail = true;
                            }
                            KeyCode::Esc => {
                                if app.narrow_inspect {
                                    app.narrow_inspect = false;
                                } else if !app.search_query.is_empty() {
                                    app.search_query.clear();
                                    need_refresh = true;
                                } else if app.frozen {
                                    app.frozen = false;
                                    need_refresh = true;
                                }
                            }
                            KeyCode::Char(' ') => {
                                app.frozen = !app.frozen;
                                if !app.frozen {
                                    need_refresh = true;
                                }
                            }
                            KeyCode::Char('f') => {
                                app.failed_only = !app.failed_only;
                                need_refresh = true;
                            }
                            KeyCode::Char('s') => {
                                app.cycle_source_filter();
                                need_refresh = true;
                            }
                            KeyCode::Char('a') => {
                                if project_id.is_some() {
                                    app.all_projects = !app.all_projects;
                                    app.selected_idx = 0;
                                    app.inspector_scroll = 0;
                                    app.status_flash = Some(if app.all_projects {
                                        "Showing ALL projects".into()
                                    } else if initial_all_projects {
                                        format!(
                                            "Scoped to '{}' (project .log crawl was skipped by -a)",
                                            app.title
                                        )
                                    } else {
                                        format!("Scoped to '{}'", app.title)
                                    });
                                    need_refresh = true;
                                } else {
                                    app.status_flash = Some(
                                        "Already showing all projects (run inside a repo to scope)"
                                            .into(),
                                    );
                                }
                            }
                            KeyCode::Char('/') => {
                                app.search_editing = true;
                            }
                            KeyCode::Tab => {
                                app.inspector_tab = match app.inspector_tab {
                                    InspectorTab::All => InspectorTab::Input,
                                    InspectorTab::Input => InspectorTab::Output,
                                    InspectorTab::Output => InspectorTab::All,
                                };
                                app.inspector_scroll = 0;
                            }
                            KeyCode::Char('y') => {
                                if let Some(report) = app.format_copy_report() {
                                    app.status_flash = Some(if copy_to_clipboard(&report) {
                                        "Copied scrubbed diagnostic report to clipboard".into()
                                    } else {
                                        "Clipboard copy failed".into()
                                    });
                                }
                            }
                            KeyCode::Char('t') => {
                                if app.palette.color {
                                    app.palette = app.palette.cycle_next();
                                    app.status_flash = Some(format!(
                                        "Theme: {}",
                                        app.palette.theme.name()
                                    ));
                                } else {
                                    app.status_flash =
                                        Some("Theme cycling disabled (NO_COLOR is set)".into());
                                }
                            }
                            _ => {}
                        }

                        if need_refresh {
                            refresh_state(
                                &mut app,
                                &store,
                                project_id.as_deref(),
                                project_path_prefix.as_deref(),
                            )?;
                            pending_live = false;
                            last_refresh = Instant::now();
                        } else if need_detail {
                            refresh_selected_detail(&mut app, &store)?;
                        }
                        dirty = true;
                    }
                    _ => {}
                }
            }
        }
    }

    input_stop.store(true, Ordering::Relaxed);
    let _ = shutdown.send(true);
    Ok(())
}

fn refresh_state(
    app: &mut AppState,
    store: &Store,
    project_id: Option<&str>,
    project_path_prefix: Option<&str>,
) -> io::Result<()> {
    // Follow the newest event automatically while LIVE at row 0; pin the inspected event
    // whenever the user scrolls down (`selected_idx > 0`) or freezes (`Space`).
    let prev_seq = if app.selected_idx > 0 || app.frozen {
        app.selected_seq()
    } else {
        None
    };
    let active_project = (!app.all_projects).then_some(project_id).flatten();
    let active_prefix = (!app.all_projects).then_some(project_path_prefix).flatten();
    let filter = QueryFilter {
        project_id: active_project.map(str::to_string),
        project_path_prefix: active_prefix.map(str::to_string),
        include_unscoped_mcp: active_project.is_some(),
        source_name: app.source_filter.clone(),
        failed_only: app.failed_only,
        text: (!app.search_query.trim().is_empty()).then(|| app.search_query.clone()),
        limit: 500,
        ..Default::default()
    };
    app.events = store.query(&filter)?;
    app.sources = store.sources(active_project, active_prefix)?;
    app.other_project_events = if app.events.is_empty() && active_project.is_some() {
        store.health().map(|h| h.total_events).unwrap_or(0)
    } else {
        0
    };
    app.select_seq_or_clamp(prev_seq);
    refresh_selected_detail(app, store)
}

fn refresh_selected_detail(app: &mut AppState, store: &Store) -> io::Result<()> {
    app.selected_detail = match app.selected_seq() {
        Some(seq) => store.detail(seq)?,
        None => None,
    };
    Ok(())
}

fn copy_to_clipboard(text: &str) -> bool {
    #[cfg(target_os = "macos")]
    {
        if let Ok(mut child) = std::process::Command::new("pbcopy")
            .stdin(std::process::Stdio::piped())
            .spawn()
        {
            let wrote = child
                .stdin
                .take()
                .is_some_and(|mut stdin| stdin.write_all(text.as_bytes()).is_ok());
            if child.wait().is_ok_and(|s| s.success()) && wrote {
                return true;
            }
        }
    }
    // Fallback: OSC 52 terminal clipboard escape sequence (works over SSH/tmux too).
    let encoded = base64_encode(text.as_bytes());
    write!(io::stdout(), "\x1b]52;c;{encoded}\x07").is_ok() && io::stdout().flush().is_ok()
}

fn base64_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((n >> 6) & 63) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(n & 63) as usize] as char
        } else {
            '='
        });
    }
    out
}
