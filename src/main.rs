use std::{
    io::{self, IsTerminal},
    path::Path,
    sync::Arc,
    time::Duration,
};
use tell_tail::{
    cli::{Cli, Command, parse_duration_ms},
    event::{
        BlobKind, Event, EventDetail, EventKind, HostStatus, NewEvent, RawBlob, Severity,
        SourceKind, Verdict, now_ms, truncate_blob_head_tail,
    },
    ingest::{
        mcp_proxy::{
            run_stdio_proxy, unwrap_codex_mcp_toml, unwrap_mcp_json_config, wrap_codex_mcp_toml,
            wrap_mcp_json_config,
        },
        sessions::{
            SessionSource, SessionWatchLimits,
            antigravity::{AntigravityParser, default_antigravity_roots},
            claude::{ClaudeParser, default_claude_projects_dir, resolve_target_scope},
            codex::{CodexParser, default_codex_sessions_dir},
            cursor::{
                CursorTranscriptParser, default_cursor_global_vscdb_path,
                default_cursor_projects_dir,
            },
            cursor_vscdb::spawn_cursor_vscdb_watcher,
            hermes::{HermesWatchTarget, discover_hermes_db_paths, spawn_hermes_db_watcher},
            opencode::{
                OpenCodeWatchTarget, discover_opencode_db_paths, spawn_opencode_db_watcher,
            },
            pi::{PiParser, default_pi_session_roots},
            spawn_multiplexed_session_watcher,
        },
        watcher::{
            WatchLogConfig, scan_reader_once_with_hook, spawn_log_watcher,
            spawn_project_log_watcher_with_role,
        },
        wrap::run_wrapped,
    },
    ipc, platform,
    scope::{ProjectScope, is_broad_non_project_dir, is_home_dir},
    setup::{
        claude_settings_path, disable_claude_hooks, enable_claude_hooks, handle_claude_hook_stdin,
        resolve_tt_binary, run_doctor, run_uninstall,
    },
    store::{DEFAULT_MAX_DB_BYTES, DEFAULT_RETENTION_DAYS, QueryFilter, Store, StoreFreshness},
    tui::{self, render::format_hms},
};
use tokio::sync::watch;

fn main() {
    // Fast-path hook receiver: skip Tokio runtime startup for low-latency fail-open hook delivery.
    {
        let mut args = std::env::args().skip(1);
        if args.next().as_deref() == Some("hook") && args.next().as_deref() == Some("claude") {
            std::process::exit(handle_claude_hook_stdin());
        }
    }

    let cli = Cli::parse_with_shorthand();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("failed to build tokio runtime");

    let exit_code = match rt.block_on(run(cli)) {
        Ok(code) => code,
        Err(err) => {
            eprintln!("tt: {err}");
            1
        }
    };
    std::process::exit(exit_code);
}

async fn run(cli: Cli) -> io::Result<i32> {
    match cli.command {
        Command::Hook { agent } => {
            if agent == "claude" {
                Ok(handle_claude_hook_stdin())
            } else {
                Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("unsupported hook agent '{agent}' (supported: claude)"),
                ))
            }
        }
        Command::Doctor { json } => {
            let report = run_doctor().await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&report).unwrap());
            } else {
                println!("Tell-Tail v{}", report.version);
                println!("  Data dir:       {}", report.data_dir);
                println!(
                    "  SQLite WAL:     {} ({} bytes, {} events)",
                    if report.db_exists {
                        "ok"
                    } else {
                        "not created yet"
                    },
                    report.db_bytes,
                    report.total_events
                );
                println!(
                    "  UDS socket:     {} ({})",
                    report.uds_socket,
                    if report.daemon_running {
                        "active"
                    } else {
                        "idle"
                    }
                );
                println!(
                    "  Codex sessions: {} ({} files)",
                    report.codex_sessions_dir.as_deref().unwrap_or("not found"),
                    report.codex_sessions_found
                );
                let hook_label = if !report.claude_hook_health.installed {
                    "passive-only".to_string()
                } else if !report.claude_hook_health.binary_exists {
                    format!(
                        "enabled (WARNING: missing binary {})",
                        report
                            .claude_hook_health
                            .binary_path
                            .as_deref()
                            .unwrap_or("?")
                    )
                } else if report.claude_hook_health.binary_volatile {
                    format!(
                        "enabled (volatile build path: {})",
                        report
                            .claude_hook_health
                            .binary_path
                            .as_deref()
                            .unwrap_or("?")
                    )
                } else {
                    "enabled (ok)".to_string()
                };
                println!(
                    "  Claude Code:    {} ({} files, live hooks: {hook_label})",
                    report.claude_projects_dir.as_deref().unwrap_or("not found"),
                    report.claude_sessions_found,
                );
                println!(
                    "  Claude Desktop: {} ({} Code manifests; Chat/Cowork ignored)",
                    report
                        .claude_desktop_code_dir
                        .as_deref()
                        .unwrap_or("not found"),
                    report.claude_desktop_code_sessions_found
                );
                println!(
                    "  Antigravity:    desktop={} · agy-cli={} · ide={}",
                    report.antigravity_desktop_sessions_found,
                    report.antigravity_cli_sessions_found,
                    report.antigravity_ide_sessions_found
                );
                println!(
                    "  Cursor IDE:     {} ({} transcripts, state.vscdb: {})",
                    report.cursor_projects_dir.as_deref().unwrap_or("not found"),
                    report.cursor_transcripts_found,
                    if report.cursor_vscdb_bytes > 0 {
                        format!("{} bytes, read-only", report.cursor_vscdb_bytes)
                    } else {
                        "not found".to_string()
                    }
                );
                let oc_extra = match report.opencode_dbs_found.saturating_sub(1) {
                    0 => String::new(),
                    1 => " (+1 channel)".to_string(),
                    n => format!(" (+{n} channels)"),
                };
                println!(
                    "  OpenCode:       {}{oc_extra} ({} sessions, db: {})",
                    report.opencode_db_path.as_deref().unwrap_or("not found"),
                    report.opencode_sessions_found,
                    if report.opencode_db_bytes > 0 {
                        format!("{} bytes, read-only", report.opencode_db_bytes)
                    } else {
                        "not found".to_string()
                    }
                );
                let hermes_extra = match report.hermes_dbs_found.saturating_sub(1) {
                    0 => String::new(),
                    1 => " (+1 profile)".to_string(),
                    n => format!(" (+{n} profiles)"),
                };
                println!(
                    "  Hermes:         {}{hermes_extra} ({} sessions, db: {})",
                    report.hermes_db_path.as_deref().unwrap_or("not found"),
                    report.hermes_sessions_found,
                    if report.hermes_db_bytes > 0 {
                        format!("{} bytes, read-only", report.hermes_db_bytes)
                    } else {
                        "not found".to_string()
                    }
                );
                println!(
                    "  Pi:             {} ({} sessions)",
                    report.pi_sessions_dir.as_deref().unwrap_or("not found"),
                    report.pi_sessions_found
                );
                if !report.mcp_configs_found.is_empty() {
                    println!("  MCP configs:");
                    for cfg in &report.mcp_configs_found {
                        let status = if cfg.servers_http == 0 {
                            format!("{}/{} wrapped", cfg.servers_wrapped, cfg.servers_total)
                        } else if cfg.servers_stdio == 0 {
                            format!(
                                "{} HTTP/URL — not stdio-wrappable; use `tt mcp-proxy --url` for local http://",
                                cfg.servers_http
                            )
                        } else {
                            format!(
                                "{}/{} stdio wrapped, {} HTTP/URL",
                                cfg.servers_wrapped, cfg.servers_stdio, cfg.servers_http
                            )
                        };
                        println!("    - {:<14} {} ({status})", cfg.label, cfg.path);
                    }
                }
            }
            Ok(0)
        }
        Command::Setup {
            agent,
            binary,
            disable,
        } => {
            if agent != "claude" {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!(
                        "unsupported setup target '{agent}' (supported: claude; Codex, Claude Desktop Code, Antigravity, Cursor, OpenCode, Hermes, and Pi work passively with zero setup)"
                    ),
                ));
            }
            let path = claude_settings_path()?;
            if disable {
                if disable_claude_hooks(&path)? {
                    println!("Removed tt hooks from {}", path.display());
                } else {
                    println!("No tt hooks present in {}", path.display());
                }
            } else {
                let (exe, warn) = resolve_tt_binary(binary.as_deref())?;
                if let Some(w) = warn {
                    eprintln!("{w}");
                }
                if enable_claude_hooks(&path, &exe)? {
                    println!("Installed key-scoped tt hooks into {}", path.display());
                    println!("Restart Claude Code to activate live pre/post tool hooks.");
                } else {
                    println!("tt hooks already installed in {}", path.display());
                }
            }
            Ok(0)
        }
        Command::Uninstall { purge } => {
            let actions = run_uninstall(purge)?;
            if actions.is_empty() {
                println!("Nothing to remove.");
            } else {
                for a in actions {
                    println!("{a}");
                }
            }
            Ok(0)
        }
        Command::McpWrap {
            config,
            server,
            project,
            binary,
            unwrap,
        } => {
            let is_toml = config
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("toml"));
            let canon_project = project
                .as_deref()
                .map(|p| p.canonicalize().unwrap_or_else(|_| p.to_path_buf()));
            let (exe, warn) = if unwrap {
                (String::new(), None)
            } else {
                resolve_tt_binary(binary.as_deref())?
            };
            if let Some(w) = warn {
                eprintln!("{w}");
            }
            let changed = match (is_toml, unwrap) {
                (true, false) => {
                    wrap_codex_mcp_toml(&config, &server, &exe, canon_project.as_deref())?
                }
                (true, true) => unwrap_codex_mcp_toml(&config, &server)?,
                (false, false) => {
                    wrap_mcp_json_config(&config, &server, &exe, canon_project.as_deref())?
                }
                (false, true) => unwrap_mcp_json_config(&config, &server)?,
            };
            if changed {
                if unwrap {
                    println!("Unwrapped MCP server '{server}' in {}", config.display());
                } else {
                    println!(
                        "Wrapped MCP server '{server}' in {} (binary: {exe})",
                        config.display()
                    );
                }
            } else {
                println!(
                    "MCP server '{server}' in {} was already {}",
                    config.display(),
                    if unwrap { "unwrapped" } else { "wrapped" }
                );
            }
            Ok(0)
        }
        Command::McpProxy {
            name,
            project,
            url,
            listen,
            command,
        } => {
            // If `--project` was explicitly passed, bind to it. Otherwise infer from cwd,
            // leaving `project_id = None` when launched from `/` or `$HOME` (typical of
            // Claude Desktop / Codex Desktop) so global Desktop MCP calls surface in `tt .`.
            let project_id = if let Some(p) = project {
                let canon = p.canonicalize().unwrap_or(p);
                resolve_target_scope(&canon).primary_id()
            } else if let Ok(cwd) = std::env::current_dir() {
                let canon = cwd.canonicalize().unwrap_or(cwd);
                if is_broad_non_project_dir(&canon) {
                    None
                } else {
                    resolve_target_scope(&canon).primary_id()
                }
            } else {
                None
            };
            // Lazy SQLite fallback inside deliver thread: holds 0 SQLite FDs when the
            // primary UDS daemon is active, and falls back seamlessly if it isn't.
            let (ev_tx, ev_rx) = std::sync::mpsc::sync_channel::<tell_tail::event::NewEvent>(1024);
            let deliver_thread = std::thread::spawn(move || {
                let mut fallback_store: Option<Arc<Store>> = None;
                while let Ok(ev) = ev_rx.recv() {
                    if let Ok(sock) = platform::socket_path()
                        && ipc::send_ingest_sync(&sock, ev.clone()).is_ok()
                    {
                        continue;
                    }
                    if fallback_store.is_none() {
                        fallback_store = Store::open_default(false).ok();
                    }
                    if let Some(st) = fallback_store.as_deref() {
                        let _ = st.ingest(ev);
                    }
                }
            });
            let emit: tell_tail::ingest::mcp_proxy::EventCallback = Arc::new(move |ev| {
                // Non-blocking enqueue: never stall MCP forwarding on disk/IPC I/O.
                let _ = ev_tx.try_send(ev);
            });
            let exit_code = if let Some(upstream_url) = url {
                run_http_mcp_proxy(&name, &upstream_url, &listen, project_id, emit.clone()).await
            } else {
                let (program, args) = command.split_first().ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "provide either `--url http://...` or `-- <server-command>`",
                    )
                })?;
                run_stdio_proxy(&name, program, args, project_id, emit.clone()).await
            };
            drop(emit);
            let _ = deliver_thread.join();
            exit_code
        }
        Command::Wrap { command } => {
            let cwd = std::env::current_dir().ok();
            let project_id = cwd
                .as_deref()
                .and_then(|p| resolve_target_scope(p).primary_id());
            let (program, args) = command.split_first().ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidInput, "missing command after --")
            })?;
            run_wrapped(program, args, project_id, None).await
        }
        Command::Query {
            since,
            around,
            window,
            project,
            kinds,
            source,
            exclude_sources,
            session,
            tool,
            text,
            failed,
            exit_nonzero,
            after_seq,
            include_self,
            limit,
            json,
        } => {
            run_query(QueryArgs {
                since,
                around,
                window,
                project,
                kinds,
                source,
                exclude_sources,
                session,
                tool,
                text,
                failed,
                exit_nonzero,
                after_seq,
                include_self,
                limit,
                json,
            })
            .await
        }
        Command::Inspect {
            target,
            max_bytes,
            json,
        } => {
            if max_bytes == Some(0) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "--max-bytes must be positive",
                ));
            }
            let detail = match Store::open_default_read_only()? {
                Some(store) => {
                    if let Ok(seq) = target.trim_start_matches('#').parse::<u64>() {
                        store.detail(seq)?
                    } else {
                        store.find_by_call_id(&target)?
                    }
                }
                None => None,
            };
            let Some(mut detail) = detail else {
                return Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    format!("no event found matching '{target}'"),
                ));
            };
            if let Some(cap) = max_bytes {
                if let Some(inp) = detail.input.as_mut() {
                    truncate_blob_head_tail(inp, cap);
                }
                if let Some(out) = detail.output.as_mut() {
                    truncate_blob_head_tail(out, cap);
                }
            }
            if json {
                let encoded = if io::stdout().is_terminal() {
                    serde_json::to_string_pretty(&detail).unwrap()
                } else {
                    serde_json::to_string(&detail).unwrap()
                };
                println!("{encoded}");
            } else {
                print_event_detail(&detail);
            }
            Ok(0)
        }
        Command::Tail {
            paths,
            source,
            failed,
            grep,
            from_start,
            json,
            ephemeral,
        } => {
            let store = Store::open_default(ephemeral)?;
            let (stop_tx, stop_rx) = watch::channel(false);
            let mut rx = store.subscribe();
            let color = !json && io::stdout().is_terminal() && !tui::theme::no_color_enabled();

            if paths.len() == 1 && paths[0] == Path::new("-") {
                // Direct synchronous stdin pipe stream: zero broadcast lag on >1024-line
                // bursts, zero 20ms abort truncation, and `--grep` searches stacktrace bodies too!
                let st = store.clone();
                let source_f = source.clone();
                let grep_f = grep.clone();
                tokio::task::spawn_blocking(move || {
                    scan_reader_once_with_hook(
                        io::stdin().lock(),
                        "stdin",
                        None,
                        &st,
                        |ev, body| {
                            if matches_tail_filter(
                                ev,
                                body,
                                source_f.as_deref(),
                                failed,
                                grep_f.as_deref(),
                            ) {
                                if json {
                                    println!("{}", serde_json::to_string(ev).unwrap());
                                } else {
                                    print_event_line(ev, color);
                                }
                            }
                        },
                    )
                })
                .await
                .map_err(io::Error::other)??;
                return Ok(0);
            }

            let mut last_seq = store.health().map(|h| h.latest_seq).unwrap_or(0);
            let mut handles = Vec::new();
            if paths.is_empty() {
                // Tail live Codex + Claude (CLI & Desktop Code) + Antigravity + Cursor + UDS events.
                // Only the primary UDS owner runs global agent watchers; secondaries subscribe over UDS
                // and promote automatically if the primary exits.
                let primary_rx = if !ephemeral && let Ok(sock) = platform::socket_path() {
                    let (rx, h) = ipc::spawn_ipc_resilient(sock, store.clone(), stop_rx.clone());
                    handles.push(h);
                    Some(rx)
                } else {
                    None
                };
                handles.push(spawn_primary_agent_watchers(
                    primary_rx,
                    true,
                    false,
                    store.clone(),
                    stop_rx.clone(),
                ));
            } else {
                for p in paths {
                    if p.is_dir() {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidInput,
                            format!(
                                "'{}' is a directory; `tt tail` follows files (or `-` for stdin). Run `tt watch {}` to watch a project directory.",
                                p.display(),
                                p.display()
                            ),
                        ));
                    }
                    let h = spawn_log_watcher(
                        WatchLogConfig::for_file(p, None, from_start),
                        store.clone(),
                        stop_rx.clone(),
                    )?;
                    handles.push(h);
                }
            }

            // Register SIGINT/SIGTERM handlers synchronously BEFORE entering the loop
            // so signals arriving mid-burst (e.g. during `RecvError::Lagged` replay)
            // are buffered instead of dropped.
            let mut stop_signal = TailStopSignal::new();

            loop {
                tokio::select! {
                    _ = stop_signal.recv() => {
                        let _ = stop_tx.send(true);
                        break;
                    }
                    res = rx.recv() => {
                        match res {
                            Ok(ev) => {
                                if ev.seq <= last_seq && ev.event_kind == EventKind::LogRecord {
                                    continue;
                                }
                                last_seq = last_seq.max(ev.seq);
                                emit_tail_event(
                                    &ev,
                                    &store,
                                    source.as_deref(),
                                    failed,
                                    grep.as_deref(),
                                    json,
                                    color,
                                )
                                .await;
                            }
                            Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                                // Replay missed rows directly from SQLite in ascending `seq` order
                                // so `tt tail <file> --from-start` and live bursts drop zero lines.
                                loop {
                                    let st = store.clone();
                                    let after = last_seq;
                                    let chunk = tokio::task::spawn_blocking(move || {
                                        st.events_after_seq_asc(after, 1000)
                                    })
                                    .await
                                    .ok()
                                    .and_then(Result::ok)
                                    .unwrap_or_default();
                                    if chunk.is_empty() {
                                        break;
                                    }
                                    let fetched = chunk.len();
                                    for ev in chunk {
                                        last_seq = last_seq.max(ev.seq);
                                        emit_tail_event(
                                            &ev,
                                            &store,
                                            source.as_deref(),
                                            failed,
                                            grep.as_deref(),
                                            json,
                                            color,
                                        )
                                        .await;
                                    }
                                    if fetched < 1000 {
                                        break;
                                    }
                                }
                            }
                            Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                        }
                    }
                }
            }
            for h in handles {
                let _ = h.await;
            }
            Ok(0)
        }
        Command::Watch {
            target,
            extra_files,
            all_projects,
            from_start,
            failed,
            ephemeral,
            web,
            open,
            no_logs,
            no_agents,
            theme,
        } => {
            let theme_choice =
                tui::theme::ThemeChoice::resolve_cli_and_env(theme).map_err(io::Error::other)?;
            if !target.exists()
                && let Some(sub) = target.to_str()
                && tell_tail::cli::is_known_subcommand(sub)
            {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!(
                        "'{sub}' is a subcommand, not a watch target — place options after it (e.g. `tt {sub} ...`)"
                    ),
                ));
            }
            for extra in &extra_files {
                if extra.is_dir() {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        format!(
                            "--add expects a file path, got directory '{}'",
                            extra.display()
                        ),
                    ));
                }
            }
            let store = Store::open_default(ephemeral)?;
            let (stop_tx, stop_rx) = watch::channel(false);
            let mut handles = Vec::new();

            let is_dir = target.is_dir();
            let canonical_target = target.canonicalize().unwrap_or_else(|_| target.clone());
            let is_broad_dir = is_dir && is_broad_non_project_dir(&canonical_target);
            let effective_all_projects = all_projects || is_broad_dir;
            let target_scope =
                (is_dir && !is_broad_dir).then(|| resolve_target_scope(&canonical_target));
            let project_id_str = target_scope.as_ref().and_then(ProjectScope::primary_id);
            let project_path_prefix = target_scope
                .as_ref()
                .and_then(|s| s.cwd_match_prefix(&canonical_target));
            let title = if is_dir && is_home_dir(&canonical_target) {
                "~".to_string()
            } else {
                canonical_target
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| canonical_target.display().to_string())
            };

            let mut discovery_notes: Vec<String> = Vec::new();
            let mut primary_rx: Option<watch::Receiver<bool>> = None;
            if is_dir {
                if !ephemeral && let Ok(sock) = platform::socket_path() {
                    let (rx, h) = ipc::spawn_ipc_resilient(sock, store.clone(), stop_rx.clone());
                    handles.push(h);
                    primary_rx = Some(rx);
                }
                if !no_logs {
                    if is_broad_dir {
                        discovery_notes.push(format!(
                            "Project logs: skipped for {} (non-project root; run inside a repo or pass --add <file>)",
                            canonical_target.display()
                        ));
                    } else if all_projects {
                        discovery_notes.push(
                            "Project logs: skipped in --all mode (pass --add <file> to include specific logs)".to_string(),
                        );
                    } else if let Ok((log_count, h)) = spawn_project_log_watcher_with_role(
                        canonical_target.clone(),
                        project_id_str.clone(),
                        from_start,
                        store.clone(),
                        primary_rx.clone(),
                        stop_rx.clone(),
                    ) {
                        handles.push(h);
                        discovery_notes.push(format!(
                            "Project logs: {log_count} .log file(s) under {} (capped at <=16 newest, depth <= 4, live auto-discovery on)",
                            canonical_target.display()
                        ));
                    }
                }
                if !no_agents {
                    let agent_parts = describe_agent_roots();
                    if !agent_parts.is_empty() {
                        discovery_notes.push(format!("Agents: {}", agent_parts.join(" · ")));
                    }
                }
                if !no_agents || !ephemeral {
                    handles.push(spawn_primary_agent_watchers(
                        primary_rx.clone(),
                        !no_agents,
                        !ephemeral,
                        store.clone(),
                        stop_rx.clone(),
                    ));
                }
            } else {
                let h = spawn_log_watcher(
                    WatchLogConfig::for_file(canonical_target.clone(), None, from_start),
                    store.clone(),
                    stop_rx.clone(),
                )?;
                handles.push(h);
                discovery_notes.push(format!("Watching file: {}", canonical_target.display()));
                if !ephemeral {
                    handles.push(spawn_primary_agent_watchers(
                        None,
                        false,
                        true,
                        store.clone(),
                        stop_rx.clone(),
                    ));
                }
            }

            let extra_project_id = (!effective_all_projects)
                .then(|| project_id_str.clone())
                .flatten();
            for extra in extra_files {
                let h = spawn_log_watcher(
                    WatchLogConfig::for_file(extra, extra_project_id.clone(), from_start),
                    store.clone(),
                    stop_rx.clone(),
                )?;
                handles.push(h);
            }

            let web_project_id = (!effective_all_projects)
                .then(|| project_id_str.clone())
                .flatten();
            let web_project_prefix = (!effective_all_projects)
                .then(|| project_path_prefix.clone())
                .flatten();
            let web_url = match start_optional_web(
                web || open,
                open,
                store.clone(),
                web_project_id,
                web_project_prefix,
                theme_choice.web_default_theme(),
                stop_rx.clone(),
            )
            .await?
            {
                Some((url, h)) => {
                    handles.push(h);
                    Some(url)
                }
                None => None,
            };

            let run_result: io::Result<()> = if tui::available() {
                if let Some(url) = &web_url {
                    // Emit one-time launch URL to stderr before entering alt-screen
                    // so it stays in scrollback without exposing the token in the TUI header.
                    eprintln!("Tell-Tail Web UI (one-time launch URL): {url}");
                }
                tui::run_tui(
                    title,
                    project_id_str,
                    project_path_prefix,
                    store,
                    failed,
                    effective_all_projects,
                    discovery_notes,
                    web_url,
                    theme_choice,
                    stop_tx.clone(),
                )
                .await
            } else if let Some(url) = web_url {
                println!("Tell-Tail Web UI: {url}");
                println!("Press Ctrl+C to stop.");
                let _ = tokio::signal::ctrl_c().await;
                Ok(())
            } else {
                Err(io::Error::other(
                    "watch requires an interactive terminal or --web; use `tt tail` for pipes",
                ))
            };

            // Always signal shutdown and await cleanup tasks (including UDS socket unlink)
            // even if TUI or watcher initialization errored.
            let _ = stop_tx.send(true);
            for h in handles {
                let _ = h.await;
            }
            run_result?;
            Ok(0)
        }
        Command::Demo { web, open, theme } => {
            let theme_choice =
                tui::theme::ThemeChoice::resolve_cli_and_env(theme).map_err(io::Error::other)?;
            let store = Store::ephemeral()?;
            seed_demo_events(&store)?;
            let (stop_tx, stop_rx) = watch::channel(false);
            let mut handles = Vec::new();
            let web_url = match start_optional_web(
                web || open,
                open,
                store.clone(),
                None,
                None,
                theme_choice.web_default_theme(),
                stop_rx,
            )
            .await?
            {
                Some((url, h)) => {
                    handles.push(h);
                    Some(url)
                }
                None => None,
            };

            if tui::available() && !(web || open) {
                tui::run_tui(
                    "demo (synthetic)".into(),
                    None,
                    None,
                    store,
                    false,
                    true,
                    vec!["Synthetic demo: Codex · Claude Code/Desktop · Antigravity · Cursor · MCP · api.log".into()],
                    web_url,
                    theme_choice,
                    stop_tx.clone(),
                )
                .await?;
            } else if let Some(url) = web_url {
                println!("Tell-Tail Demo Web UI: {url}");
                println!("Press Ctrl+C to stop.");
                let _ = tokio::signal::ctrl_c().await;
                let _ = stop_tx.send(true);
            } else {
                for ev in store
                    .query(&QueryFilter {
                        limit: 50,
                        ..Default::default()
                    })?
                    .iter()
                    .rev()
                {
                    print_event_line(ev, false);
                }
            }
            for h in handles {
                let _ = h.await;
            }
            Ok(0)
        }
    }
}

fn describe_agent_roots() -> Vec<String> {
    let mut parts = Vec::new();
    if let Some(dir) = default_codex_sessions_dir() {
        let exists = dir.exists();
        parts.push(format!(
            "Codex ({}{})",
            dir.display(),
            if exists { "" } else { " — waiting" }
        ));
    }
    if let Some(dir) = default_claude_projects_dir() {
        let exists = dir.exists();
        parts.push(format!(
            "Claude CLI/Desktop ({}{})",
            dir.display(),
            if exists { "" } else { " — waiting" }
        ));
    }
    let ag_roots = default_antigravity_roots();
    if !ag_roots.is_empty() {
        let any_exists = ag_roots.iter().any(|(_, p)| p.exists());
        parts.push(format!(
            "Antigravity/agy ({})",
            if any_exists { "passive" } else { "waiting" }
        ));
    }
    if let Some(dir) = default_cursor_projects_dir() {
        let exists = dir.exists();
        parts.push(format!(
            "Cursor ({})",
            if exists { "passive" } else { "waiting" }
        ));
    }
    if OpenCodeWatchTarget::resolve_default().is_some() {
        let exists = discover_opencode_db_paths().iter().any(|p| p.is_file());
        parts.push(format!(
            "OpenCode ({})",
            if exists { "passive" } else { "waiting" }
        ));
    }
    if HermesWatchTarget::resolve_default().is_some() {
        let exists = discover_hermes_db_paths().iter().any(|p| p.is_file());
        parts.push(format!(
            "Hermes ({})",
            if exists { "passive" } else { "waiting" }
        ));
    }
    let pi_roots = default_pi_session_roots();
    if !pi_roots.is_empty() {
        let exists = pi_roots.iter().any(|p| p.exists());
        parts.push(format!(
            "Pi ({})",
            if exists { "passive" } else { "waiting" }
        ));
    }
    parts
}

/// Spawn global passive agent watchers and periodic SQLite pruning ONLY once
/// this process owns the primary UDS daemon role (or immediately in ephemeral/single mode).
/// Prevents secondary `tt watch`/`tt tail` windows from duplicating FDs and writes,
/// while automatically starting them if this secondary promotes to primary.
fn spawn_primary_agent_watchers(
    primary_rx: Option<watch::Receiver<bool>>,
    enable_agents: bool,
    enable_pruner: bool,
    store: Arc<Store>,
    mut stop_rx: watch::Receiver<bool>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        if let Some(mut rx) = primary_rx {
            while !*rx.borrow() {
                tokio::select! {
                    _ = stop_rx.changed() => {
                        if *stop_rx.borrow() {
                            return;
                        }
                    }
                    changed = rx.changed() => {
                        if changed.is_err() {
                            return;
                        }
                    }
                }
            }
        }
        if *stop_rx.borrow() {
            return;
        }

        let mut inner = Vec::new();
        if enable_agents {
            let mut jsonl_sources = Vec::new();
            if let Some(dir) = default_codex_sessions_dir() {
                jsonl_sources.push(SessionSource::new(
                    vec![dir],
                    CodexParser::new(),
                    SessionWatchLimits::default(),
                ));
            }
            if let Some(dir) = default_claude_projects_dir() {
                jsonl_sources.push(SessionSource::new(
                    vec![dir],
                    ClaudeParser::new(),
                    SessionWatchLimits::default(),
                ));
            }
            let ag_roots = default_antigravity_roots();
            if !ag_roots.is_empty() {
                let root_paths: Vec<_> = ag_roots.iter().map(|(_, p)| p.clone()).collect();
                jsonl_sources.push(SessionSource::new(
                    root_paths,
                    AntigravityParser::with_roots(ag_roots),
                    SessionWatchLimits::default(),
                ));
            }
            if let Some(dir) = default_cursor_projects_dir() {
                jsonl_sources.push(SessionSource::new(
                    vec![dir],
                    CursorTranscriptParser::new(),
                    SessionWatchLimits {
                        max_watched_files: 8,
                        max_watched_dirs: 8,
                    },
                ));
            }
            let pi_roots = default_pi_session_roots();
            if !pi_roots.is_empty() {
                jsonl_sources.push(SessionSource::new(
                    pi_roots,
                    PiParser::new(),
                    SessionWatchLimits {
                        max_watched_files: 8,
                        max_watched_dirs: 6,
                    },
                ));
            }
            if !jsonl_sources.is_empty()
                && let Ok(h) = spawn_multiplexed_session_watcher(
                    jsonl_sources,
                    SessionWatchLimits::multiplexed_default(),
                    store.clone(),
                    stop_rx.clone(),
                )
            {
                inner.push(h);
            }
            if let Some(vscdb) = default_cursor_global_vscdb_path()
                && let Ok(h) = spawn_cursor_vscdb_watcher(vscdb, store.clone(), stop_rx.clone())
            {
                inner.push(h);
            }
            if let Some(oc_target) = OpenCodeWatchTarget::resolve_default()
                && let Ok(h) = spawn_opencode_db_watcher(oc_target, store.clone(), stop_rx.clone())
            {
                inner.push(h);
            }
            if let Some(hermes_target) = HermesWatchTarget::resolve_default()
                && let Ok(h) =
                    spawn_hermes_db_watcher(hermes_target, store.clone(), stop_rx.clone())
            {
                inner.push(h);
            }
        }

        if enable_pruner {
            let st_prune = store.clone();
            let mut stop_prune = stop_rx.clone();
            inner.push(tokio::spawn(async move {
                let period = Duration::from_secs(60);
                let mut ticker =
                    tokio::time::interval_at(tokio::time::Instant::now() + period, period);
                ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
                loop {
                    tokio::select! {
                        _ = stop_prune.changed() => {
                            if *stop_prune.borrow() {
                                break;
                            }
                        }
                        _ = ticker.tick() => {
                            let st = st_prune.clone();
                            let _ = tokio::task::spawn_blocking(move || {
                                st.prune(DEFAULT_RETENTION_DAYS, DEFAULT_MAX_DB_BYTES)
                            })
                            .await;
                        }
                    }
                }
            }));
        }

        for h in inner {
            let _ = h.await;
        }
    })
}

#[allow(unused_variables)]
async fn run_http_mcp_proxy(
    name: &str,
    upstream_url: &str,
    listen: &str,
    project_id: Option<String>,
    emit: tell_tail::ingest::mcp_proxy::EventCallback,
) -> io::Result<i32> {
    #[cfg(feature = "web")]
    {
        let (stop_tx, stop_rx) = watch::channel(false);
        let mut stop_signal = TailStopSignal::new();
        let (bound_addr, handle) = tell_tail::ingest::mcp_proxy::spawn_http_proxy(
            name,
            upstream_url,
            listen,
            project_id,
            emit,
            stop_rx,
        )
        .await?;
        println!("MCP HTTP proxy '{name}' listening on http://{bound_addr} -> {upstream_url}");
        println!("Press Ctrl+C to stop.");
        stop_signal.recv().await;
        let _ = stop_tx.send(true);
        let _ = handle.await;
        Ok(0)
    }
    #[cfg(not(feature = "web"))]
    {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "HTTP MCP proxy requires building with the `web` feature enabled",
        ))
    }
}

#[allow(unused_variables)]
async fn start_optional_web(
    enabled: bool,
    open_browser: bool,
    store: Arc<Store>,
    project_id: Option<String>,
    project_path_prefix: Option<String>,
    default_theme: Option<&'static str>,
    shutdown: watch::Receiver<bool>,
) -> io::Result<Option<(String, tokio::task::JoinHandle<()>)>> {
    if !enabled {
        return Ok(None);
    }
    #[cfg(feature = "web")]
    {
        let launch = tell_tail::web::spawn_web_server(
            store,
            project_id,
            project_path_prefix,
            default_theme,
            open_browser,
            shutdown,
        )
        .await?;
        if open_browser {
            if let Some(launcher) = &launch.launcher_file {
                open_target_in_browser(&launcher.display().to_string());
            } else {
                // Fail closed: never leak `?t=<secret>` into `open` / `ps aux` argv!
                eprintln!(
                    "Note: could not write private launcher file; open manually: {}",
                    launch.auth_url
                );
            }
        }
        Ok(Some((launch.auth_url, launch.handle)))
    }
    #[cfg(not(feature = "web"))]
    {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "--web requires building with the `web` feature enabled",
        ))
    }
}

#[cfg(feature = "web")]
fn open_target_in_browser(target: &str) {
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg(target).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let _ = std::process::Command::new("xdg-open").arg(target).spawn();
    #[cfg(windows)]
    let _ = std::process::Command::new("cmd")
        .args(["/C", "start", "", target])
        .spawn();
}

struct TailStopSignal {
    #[cfg(unix)]
    sigint: Option<tokio::signal::unix::Signal>,
    #[cfg(unix)]
    sigterm: Option<tokio::signal::unix::Signal>,
}

impl TailStopSignal {
    fn new() -> Self {
        #[cfg(unix)]
        {
            use tokio::signal::unix::{SignalKind, signal};
            Self {
                sigint: signal(SignalKind::interrupt()).ok(),
                sigterm: signal(SignalKind::terminate()).ok(),
            }
        }
        #[cfg(not(unix))]
        {
            Self {}
        }
    }

    async fn recv(&mut self) {
        #[cfg(unix)]
        {
            tokio::select! {
                _ = async {
                    if let Some(s) = self.sigint.as_mut() {
                        s.recv().await;
                    } else {
                        std::future::pending::<()>().await;
                    }
                } => {}
                _ = async {
                    if let Some(s) = self.sigterm.as_mut() {
                        s.recv().await;
                    } else {
                        std::future::pending::<()>().await;
                    }
                } => {}
            }
        }
        #[cfg(not(unix))]
        {
            let _ = tokio::signal::ctrl_c().await;
        }
    }
}

async fn emit_tail_event(
    ev: &Event,
    store: &Arc<Store>,
    source: Option<&str>,
    failed: bool,
    grep: Option<&str>,
    json: bool,
    color: bool,
) {
    let body = if grep.is_some() && (ev.input_blob_id.is_some() || ev.output_blob_id.is_some()) {
        let st = store.clone();
        let seq = ev.seq;
        tokio::task::spawn_blocking(move || st.detail(seq))
            .await
            .ok()
            .and_then(Result::ok)
            .flatten()
            .map(|d| {
                let mut combined = String::new();
                if let Some(inp) = d.input {
                    combined.push_str(&inp.content);
                    combined.push('\n');
                }
                if let Some(out) = d.output {
                    combined.push_str(&out.content);
                }
                combined
            })
    } else {
        None
    };
    if matches_tail_filter(ev, body.as_deref(), source, failed, grep) {
        if json {
            println!("{}", serde_json::to_string(ev).unwrap());
        } else {
            print_event_line(ev, color);
        }
    }
}

fn matches_tail_filter(
    ev: &Event,
    body: Option<&str>,
    source: Option<&str>,
    failed: bool,
    grep: Option<&str>,
) -> bool {
    if let Some(src) = source
        && ev.source_name != src
    {
        return false;
    }
    if failed && !ev.verdict.is_failure() {
        return false;
    }
    if let Some(needle) = grep {
        let low = needle.to_ascii_lowercase();
        let in_sum = ev.summary.to_ascii_lowercase().contains(&low);
        let in_tool = ev
            .tool_name
            .as_deref()
            .is_some_and(|t| t.to_ascii_lowercase().contains(&low));
        let in_body = body.is_some_and(|b| b.to_ascii_lowercase().contains(&low));
        if !in_sum && !in_tool && !in_body {
            return false;
        }
    }
    true
}

fn print_event_line(ev: &Event, color: bool) {
    let badge = match ev.verdict {
        Verdict::Ok => "✓",
        Verdict::Failed => "✗",
        Verdict::Denied => "⊘",
        Verdict::Cancelled => "◌",
        Verdict::Running => "●",
        Verdict::Warn => "!",
        Verdict::Unknown => "·",
    };
    let hms = format_hms(ev.ts_ms);
    let dur = ev
        .duration_ms
        .filter(|d| !ev.summary.contains(&format!("({d}ms)")))
        .map(|d| format!(" ({d}ms)"))
        .unwrap_or_default();
    let exit = ev
        .exit_code
        .filter(|&c| c != 0 && !ev.summary.contains(&format!("(exit {c})")))
        .map(|c| format!(" [exit {c}]"))
        .unwrap_or_default();

    if color {
        let code = match ev.verdict {
            Verdict::Ok => "\x1b[32m",
            Verdict::Failed | Verdict::Denied => "\x1b[31;1m",
            Verdict::Warn | Verdict::Cancelled => "\x1b[33m",
            Verdict::Running => "\x1b[35;1m",
            Verdict::Unknown => "\x1b[90m",
        };
        println!(
            "{code}{badge}\x1b[0m \x1b[90m#{:<4} {hms}\x1b[0m \x1b[36m{:<14}\x1b[0m {}{exit}{dur}",
            ev.seq, ev.source_name, ev.summary
        );
    } else {
        println!(
            "{badge} #{:<4} {hms} {:<14} {}{exit}{dur}",
            ev.seq, ev.source_name, ev.summary
        );
    }
}

struct QueryArgs {
    since: Option<String>,
    around: Option<String>,
    window: Option<String>,
    project: Option<std::path::PathBuf>,
    kinds: Vec<String>,
    source: Option<String>,
    exclude_sources: Vec<String>,
    session: Option<String>,
    tool: Option<String>,
    text: Option<String>,
    failed: bool,
    exit_nonzero: bool,
    after_seq: Option<u64>,
    include_self: bool,
    limit: usize,
    json: bool,
}

async fn run_query(args: QueryArgs) -> io::Result<i32> {
    let QueryArgs {
        since,
        around,
        window,
        project,
        kinds,
        source,
        exclude_sources,
        session,
        tool,
        text,
        failed,
        exit_nonzero,
        after_seq,
        include_self,
        limit,
        json,
    } = args;

    let mut source_kinds = Vec::new();
    for raw_kind in kinds {
        let norm = raw_kind.trim().to_ascii_lowercase();
        let Some(parsed) = SourceKind::parse(&norm) else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!(
                    "invalid source kind '{raw_kind}' (expected one of: agent, mcp, log, process)"
                ),
            ));
        };
        if !source_kinds.contains(&parsed) {
            source_kinds.push(parsed);
        }
    }
    let exclude_sources: Vec<String> = exclude_sources
        .into_iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();

    let around_seq =
        match around {
            Some(spec) => {
                let parsed = spec.trim().trim_start_matches('#').parse::<u64>().map_err(|_| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("invalid --around sequence number '{spec}' (expected e.g. 42 or #42)"),
                )
            })?;
                Some(parsed)
            }
            None => None,
        };
    let window_ms = match window {
        Some(spec) => {
            parse_duration_ms(&spec).map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?
        }
        None => 30_000,
    };

    let since_ms = match since {
        Some(spec) => {
            let dur = parse_duration_ms(&spec)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
            Some(now_ms().saturating_sub(dur))
        }
        None => None,
    };

    let (project_id, project_path_prefix) = match project.as_deref() {
        Some(p) => {
            let canon = p.canonicalize().map_err(|_| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("project path '{}' does not exist", p.display()),
                )
            })?;
            if !canon.is_dir() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("project path '{}' is not a directory", p.display()),
                ));
            }
            let scope = resolve_target_scope(&canon);
            let prefix = scope.cwd_match_prefix(&canon);
            let pid = scope.primary_id();
            if pid.is_none() && prefix.is_none() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("cannot resolve project scope for '{}'", p.display()),
                ));
            }
            (pid, prefix)
        }
        None => (None, None),
    };
    let include_unscoped_mcp = project_id.is_some()
        && (source_kinds.is_empty() || source_kinds.contains(&SourceKind::Mcp));

    let daemon_running = if json {
        match platform::socket_path() {
            Ok(sock) if sock.exists() => ipc::ping_daemon(&sock).await,
            _ => false,
        }
    } else {
        false
    };

    let filter = QueryFilter {
        project_id,
        project_path_prefix,
        include_unscoped_mcp,
        source_kinds,
        source_name: source,
        exclude_sources,
        session_id: session,
        tool_name: tool,
        failed_only: failed,
        exit_nonzero,
        since_ms,
        until_ms: None,
        after_seq,
        text,
        exclude_self_inspection: !include_self,
        limit,
    };

    let (db_exists, freshness, events) = match Store::open_default_read_only()? {
        Some(store) => {
            let events = if let Some(seq) = around_seq {
                let Some(anchor_ts) = store.event_ts_ms(seq)? else {
                    return Err(io::Error::new(
                        io::ErrorKind::NotFound,
                        format!("no event found matching '#{seq}'"),
                    ));
                };
                store.query_around(seq, anchor_ts, window_ms, &filter)?
            } else {
                store.query(&filter)?
            };
            let freshness = if json {
                store.freshness()?
            } else {
                StoreFreshness::default()
            };
            (true, freshness, events)
        }
        None => {
            if let Some(seq) = around_seq {
                return Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    format!("no event found matching '#{seq}'"),
                ));
            }
            (false, StoreFreshness::default(), Vec::new())
        }
    };

    if json {
        let now = now_ms();
        let mut store_meta = serde_json::Map::new();
        store_meta.insert("db_exists".into(), serde_json::Value::Bool(db_exists));
        store_meta.insert(
            "daemon_running".into(),
            serde_json::Value::Bool(daemon_running),
        );
        store_meta.insert(
            "latest_seq".into(),
            serde_json::Value::from(freshness.latest_seq),
        );
        if let Some(rec_ms) = freshness.latest_received_ms {
            store_meta.insert("latest_received_ms".into(), serde_json::Value::from(rec_ms));
            store_meta.insert(
                "latest_age_ms".into(),
                serde_json::Value::from(now.saturating_sub(rec_ms).max(0)),
            );
        }
        let mut envelope = serde_json::Map::new();
        envelope.insert("schema_version".into(), serde_json::Value::from(1));
        envelope.insert("count".into(), serde_json::Value::from(events.len()));
        if let Some(seq) = around_seq {
            envelope.insert("anchor_seq".into(), serde_json::Value::from(seq));
        }
        envelope.insert("store".into(), serde_json::Value::Object(store_meta));
        envelope.insert("events".into(), serde_json::to_value(&events).unwrap());
        let payload = serde_json::Value::Object(envelope);
        let encoded = if io::stdout().is_terminal() {
            serde_json::to_string_pretty(&payload).unwrap()
        } else {
            serde_json::to_string(&payload).unwrap()
        };
        println!("{encoded}");
    } else if events.is_empty() {
        println!("No matching events.");
    } else {
        let color = io::stdout().is_terminal() && !tui::theme::no_color_enabled();
        if after_seq.is_some() {
            for ev in &events {
                print_event_line(ev, color);
            }
        } else {
            for ev in events.iter().rev() {
                print_event_line(ev, color);
            }
        }
    }
    Ok(0)
}

fn print_event_detail(detail: &EventDetail) {
    let ev = &detail.event;
    let suffix = match ev.tool_name.as_deref() {
        Some(tool) if tool == ev.source_name => None,
        Some(tool) => Some(tool),
        None => Some(ev.event_kind.as_str()),
    };
    if let Some(sub) = suffix {
        println!(
            "#{} [{}] {} ({})",
            ev.seq,
            ev.verdict.as_str().to_uppercase(),
            ev.source_name,
            sub
        );
    } else {
        println!(
            "#{} [{}] {}",
            ev.seq,
            ev.verdict.as_str().to_uppercase(),
            ev.source_name
        );
    }
    println!("  time:    {}", format_hms(ev.ts_ms));
    println!("  summary: {}", ev.summary);
    if let Some(h) = ev.host_status {
        println!("  host:    {}", h.as_str());
    }
    if let Some(code) = ev.exit_code {
        println!("  exit:    {code}");
    }
    if let Some(ms) = ev.duration_ms {
        println!("  dur:     {ms} ms");
    }
    if let Some(inp) = &detail.input {
        println!("\n── INPUT ({}) ──\n{}", inp.kind.as_str(), inp.content);
    }
    if let Some(out) = &detail.output {
        println!("\n── OUTPUT ({}) ──\n{}", out.kind.as_str(), out.content);
    }
}

fn seed_demo_events(store: &Store) -> io::Result<()> {
    let t0 = now_ms() - 45_000;
    let demo = vec![
        NewEvent {
            ts_ms: t0,
            project_id: None,
            source_kind: SourceKind::Log,
            source_name: "api.log".into(),
            session_id: None,
            call_id: None,
            parent_call_id: None,
            event_kind: EventKind::LogRecord,
            tool_name: None,
            host_status: None,
            tool_error: None,
            exit_code: None,
            duration_ms: None,
            severity: Some(Severity::Info),
            summary: "INFO listening on 127.0.0.1:8080".into(),
            input: None,
            output: None,
            metadata: None,
        },
        NewEvent {
            ts_ms: t0 + 8_000,
            project_id: None,
            source_kind: SourceKind::Agent,
            source_name: "codex".into(),
            session_id: Some("demo-codex-1".into()),
            call_id: Some("call_apply_1".into()),
            parent_call_id: None,
            event_kind: EventKind::ToolCall,
            tool_name: Some("apply_patch".into()),
            host_status: Some(HostStatus::Completed),
            tool_error: Some(false),
            exit_code: Some(0),
            duration_ms: Some(38),
            severity: None,
            summary: "apply_patch: src/checkout.rs".into(),
            input: Some(RawBlob::new(
                BlobKind::Diff,
                "*** Begin Patch\n*** Update File: src/checkout.rs\n@@ -41,3 +41,3 @@\n-let timeout = Duration::from_secs(1);\n+let timeout = Duration::from_secs(5);\n*** End Patch",
            )),
            output: Some(RawBlob::new(BlobKind::Output, "Success. Updated 1 file.")),
            metadata: None,
        },
        NewEvent {
            ts_ms: t0 + 16_000,
            project_id: None,
            source_kind: SourceKind::Agent,
            source_name: "codex".into(),
            session_id: Some("demo-codex-1".into()),
            call_id: Some("call_test_2".into()),
            parent_call_id: None,
            event_kind: EventKind::ToolCall,
            tool_name: Some("exec_command".into()),
            host_status: Some(HostStatus::Completed),
            tool_error: Some(true),
            exit_code: Some(101),
            duration_ms: Some(1_420),
            severity: None,
            summary: "exec_command: cargo test checkout_timeout (exit 101)".into(),
            input: Some(RawBlob::new(
                BlobKind::Command,
                "RUST_LOG=debug\nOPENAI_API_KEY=sk-proj-demo1234567890abcdef123456\ncargo test checkout_timeout -- --nocapture",
            )),
            output: Some(RawBlob::new(
                BlobKind::Output,
                "running 1 test\ntest checkout_timeout ... FAILED\n\nthread 'checkout_timeout' panicked at src/checkout.rs:88:9:\nassertion `left == right` failed\n  left: 504\n right: 200",
            )),
            metadata: None,
        },
        NewEvent {
            ts_ms: t0 + 17_000,
            project_id: None,
            source_kind: SourceKind::Log,
            source_name: "api.log".into(),
            session_id: None,
            call_id: None,
            parent_call_id: None,
            event_kind: EventKind::LogRecord,
            tool_name: None,
            host_status: None,
            tool_error: None,
            exit_code: None,
            duration_ms: None,
            severity: Some(Severity::Error),
            summary: "ERROR POST /checkout HTTP 504 upstream timeout".into(),
            input: None,
            output: Some(RawBlob::new(
                BlobKind::Stacktrace,
                "ERROR POST /checkout HTTP 504 upstream timeout\n    at PaymentClient.charge (/srv/payments.ts:112:15)\n    at handleCheckout (/srv/routes.ts:44:21)\nCaused by: ETIMEDOUT 10.0.4.12:443",
            )),
            metadata: None,
        },
        NewEvent {
            ts_ms: t0 + 25_000,
            project_id: None,
            source_kind: SourceKind::Mcp,
            source_name: "github".into(),
            session_id: Some("mcp-github-1".into()),
            call_id: Some("rpc:n:4".into()),
            parent_call_id: None,
            event_kind: EventKind::McpRpc,
            tool_name: Some("github.create_pull_request".into()),
            host_status: Some(HostStatus::Completed),
            tool_error: Some(true),
            exit_code: None,
            duration_ms: Some(318),
            severity: None,
            summary: "github.create_pull_request — tool error (318ms)".into(),
            input: Some(RawBlob::new(
                BlobKind::Json,
                "{\n  \"repo\": \"zuchka/tell-tail\",\n  \"branch\": \"fix/checkout-timeout\",\n  \"token\": \"ghp_1234567890abcdef1234567890abcdef1234\"\n}",
            )),
            output: Some(RawBlob::new(
                BlobKind::Output,
                "403 Resource not accessible by integration (missing pull_requests:write scope)",
            )),
            metadata: None,
        },
        NewEvent {
            ts_ms: t0 + 34_000,
            project_id: None,
            source_kind: SourceKind::Agent,
            source_name: "claude-code".into(),
            session_id: Some("demo-claude-1".into()),
            call_id: Some("toolu_99".into()),
            parent_call_id: None,
            event_kind: EventKind::ToolCall,
            tool_name: Some("Edit".into()),
            host_status: Some(HostStatus::Completed),
            tool_error: Some(false),
            exit_code: Some(0),
            duration_ms: Some(22),
            severity: None,
            summary: "Edit: payments.ts".into(),
            input: Some(RawBlob::new(
                BlobKind::Diff,
                "--- a/srv/payments.ts\n+++ b/srv/payments.ts\n@@ edit @@\n-retryCount: 0,\n+retryCount: 2,\n",
            )),
            output: Some(RawBlob::new(BlobKind::Output, "File updated successfully.")),
            metadata: Some(serde_json::json!({ "subagent": true })),
        },
        NewEvent {
            ts_ms: t0 + 37_000,
            project_id: None,
            source_kind: SourceKind::Agent,
            source_name: "claude-desktop".into(),
            session_id: Some("demo-claude-desktop-1".into()),
            call_id: Some("toolu_desk_1".into()),
            parent_call_id: None,
            event_kind: EventKind::ToolCall,
            tool_name: Some("Bash".into()),
            host_status: Some(HostStatus::Completed),
            tool_error: Some(false),
            exit_code: Some(0),
            duration_ms: Some(412),
            severity: None,
            summary: "Bash: cargo test --lib".into(),
            input: Some(RawBlob::new(BlobKind::Command, "cargo test --lib")),
            output: Some(RawBlob::new(
                BlobKind::Output,
                "test result: ok. 49 passed; 0 failed",
            )),
            metadata: Some(
                serde_json::json!({ "surface": "claude-desktop-code", "worktree": "feat-retry" }),
            ),
        },
        NewEvent {
            ts_ms: t0 + 40_000,
            project_id: None,
            source_kind: SourceKind::Agent,
            source_name: "antigravity".into(),
            session_id: Some("demo-ag-1".into()),
            call_id: Some("ag:1:0".into()),
            parent_call_id: None,
            event_kind: EventKind::ToolCall,
            tool_name: Some("edit_file".into()),
            host_status: Some(HostStatus::Completed),
            tool_error: Some(false),
            exit_code: None,
            duration_ms: Some(140),
            severity: None,
            summary: "edit_file: checkout.rs".into(),
            input: Some(RawBlob::new(
                BlobKind::Diff,
                "--- a/src/checkout.rs\n+++ b/src/checkout.rs\n@@ edit @@\n-max_retries: 1,\n+max_retries: 3,\n",
            )),
            output: Some(RawBlob::new(
                BlobKind::Output,
                "Made 1 replacement in src/checkout.rs.",
            )),
            metadata: Some(serde_json::json!({ "surface": "desktop" })),
        },
        NewEvent {
            ts_ms: t0 + 43_000,
            project_id: None,
            source_kind: SourceKind::Agent,
            source_name: "cursor".into(),
            session_id: Some("demo-cursor-1".into()),
            call_id: Some("tool_cur_1".into()),
            parent_call_id: None,
            event_kind: EventKind::ToolCall,
            tool_name: Some("edit_file".into()),
            host_status: Some(HostStatus::Denied),
            tool_error: Some(false),
            exit_code: None,
            duration_ms: None,
            severity: None,
            summary: "edit_file: .env (denied)".into(),
            input: Some(RawBlob::new(
                BlobKind::Diff,
                "--- a/.env\n+++ b/.env\n@@ -1,1 +1,1 @@\n-DEBUG=false\n+DEBUG=true\n",
            )),
            output: Some(RawBlob::new(
                BlobKind::Output,
                "Editing this file is blocked by globalIgnore",
            )),
            metadata: Some(serde_json::json!({ "surface": "ide", "transport": "state-vscdb" })),
        },
    ];
    store.ingest_batch(demo)?;
    Ok(())
}
