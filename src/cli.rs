//! Composable CLI surface for `tt` (Tell-Tail v2).

use crate::tui::theme::ThemeChoice;
use clap::Parser;
use std::{ffi::OsString, path::PathBuf};

const SUBCOMMANDS: &[&str] = &[
    "watch",
    "tail",
    "query",
    "inspect",
    "mcp-proxy",
    "mcp-wrap",
    "wrap",
    "hook",
    "setup",
    "uninstall",
    "doctor",
    "demo",
    "help",
];

#[derive(Debug, Parser)]
#[command(
    name = "tt",
    version,
    about = "Real-time tail -f and flight recorder for Codex, Claude Code/Desktop, Antigravity, Cursor, OpenCode, Hermes, Pi, MCP servers, and local logs.\nShorthand: `tt` or `tt .` defaults to `tt watch .` (all projects from $HOME); `tt -a` watches all projects without scanning cwd for logs."
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Command,
}

impl Cli {
    /// Parse argv while allowing ergonomic shorthand:
    /// - `tt` -> `tt watch .`
    /// - `tt .` / `tt ./api.log` / `tt -a` / `tt --all` / `tt --all-projects` -> `tt watch ...`
    pub fn parse_with_shorthand() -> Self {
        Self::parse_from(normalize_shorthand_args(std::env::args_os()))
    }
}

pub fn is_known_subcommand(name: &str) -> bool {
    SUBCOMMANDS.contains(&name)
}

pub fn normalize_shorthand_args<I, T>(args: I) -> Vec<OsString>
where
    I: IntoIterator<Item = T>,
    T: Into<OsString>,
{
    let mut raw: Vec<OsString> = args.into_iter().map(Into::into).collect();
    if raw.len() <= 1 {
        raw.push(OsString::from("watch"));
        return raw;
    }
    let first = raw[1].to_string_lossy();
    let is_known_sub = SUBCOMMANDS.iter().any(|&s| s == first.as_ref());
    let is_top_help_or_ver = matches!(first.as_ref(), "-h" | "--help" | "-V" | "--version");
    // Only route to `watch` when argv[1] is a watch flag (`--...`) or clearly a path
    // (`.`, `..`, contains path separator, or exists on disk). Unknown bare words like
    // typos (`tt qury`, `tt status`) fall through to clap's unrecognized-subcommand error!
    let looks_like_watch_target = first.starts_with('-')
        || matches!(first.as_ref(), "." | "..")
        || first.contains('/')
        || first.contains('\\')
        || std::path::Path::new(&raw[1]).exists();
    if !is_known_sub && !is_top_help_or_ver && looks_like_watch_target {
        raw.insert(1, OsString::from("watch"));
    }
    raw
}

#[derive(Debug, clap::Subcommand)]
pub enum Command {
    /// Watch a project directory (Codex, Claude Code, MCP, logs) or a log file in the responsive TUI.
    Watch {
        /// Project directory or log file to watch (defaults to current directory `.`).
        #[arg(default_value = ".")]
        target: PathBuf,
        /// Additional log files to follow alongside the target.
        #[arg(long = "add", value_name = "FILE")]
        extra_files: Vec<PathBuf>,
        /// Watch all projects (skips recursive `.log` auto-discovery; use `--add` for specific log files).
        #[arg(short = 'a', long = "all-projects", visible_alias = "all")]
        all_projects: bool,
        /// Read existing lines from the start of log files instead of waiting at EOF.
        #[arg(long)]
        from_start: bool,
        /// Start filtered to failures and denials only.
        #[arg(long)]
        failed: bool,
        /// RAM-only ephemeral mode (writes nothing to SQLite on disk).
        #[arg(long)]
        ephemeral: bool,
        /// Also start the single authenticated ephemeral browser UI (`127.0.0.1:0`).
        #[arg(long)]
        web: bool,
        /// Open the authenticated browser UI automatically (implies `--web`).
        #[arg(long)]
        open: bool,
        /// Skip auto-discovering project log files.
        #[arg(long)]
        no_logs: bool,
        /// Skip passive agent session watchers (Codex, Claude, Antigravity, Cursor, OpenCode, Hermes, Pi).
        #[arg(long)]
        no_agents: bool,
        /// TUI color theme (`auto` detects light vs. dark terminal; overrides `TT_THEME`).
        #[arg(long, value_enum, value_name = "THEME")]
        theme: Option<ThemeChoice>,
    },

    /// Stream live events to stdout (colored on TTY, pipeable `--json` NDJSON).
    Tail {
        /// Optional log file(s) to stream directly (or `-` for stdin).
        paths: Vec<PathBuf>,
        /// Filter to a specific source name (e.g. `codex`, `claude-code`, `claude-desktop`, `antigravity`, `cursor`, `opencode`, `hermes`, `pi`, `github`, `api.log`).
        #[arg(long)]
        source: Option<String>,
        /// Show failures and denials only.
        #[arg(long)]
        failed: bool,
        /// Filter by substring match on summary, tool name, or streamed body.
        #[arg(long)]
        grep: Option<String>,
        /// Read existing file lines from the start.
        #[arg(long)]
        from_start: bool,
        /// Emit newline-delimited JSON events (one JSON object per line).
        #[arg(long)]
        json: bool,
        /// RAM-only ephemeral store.
        #[arg(long)]
        ephemeral: bool,
    },

    /// Query persisted history instantly using indexed SQLite WAL + FTS5.
    Query {
        /// Lookback window such as `15m`, `2h`, or `7d`.
        #[arg(long, conflicts_with = "around")]
        since: Option<String>,
        /// Correlate events in a time window around an anchor sequence number (e.g. `42` or `#42`).
        #[arg(long, value_name = "SEQ", conflicts_with = "since")]
        around: Option<String>,
        /// Half-window duration around `--around` (default: `30s`, e.g. `15s`, `2m`).
        #[arg(long, value_name = "DURATION", requires = "around")]
        window: Option<String>,
        /// Scope to a project directory.
        #[arg(long)]
        project: Option<PathBuf>,
        /// Filter by source kind (`agent`, `mcp`, `log`, `process`; comma-separated or repeatable).
        #[arg(long = "kind", value_name = "KIND", value_delimiter = ',')]
        kinds: Vec<String>,
        /// Filter by source name (e.g. `codex`, `claude-code`, `claude-desktop`, `antigravity`, `cursor`, `opencode`, `hermes`, `pi`, `api.log`).
        #[arg(long)]
        source: Option<String>,
        /// Exclude specific source names (comma-separated or repeatable).
        #[arg(long = "exclude-source", value_name = "SOURCE", value_delimiter = ',')]
        exclude_sources: Vec<String>,
        /// Filter by exact session ID.
        #[arg(long)]
        session: Option<String>,
        /// Filter by exact tool name (e.g. `exec_command`, `Bash`, `apply_patch`).
        #[arg(long)]
        tool: Option<String>,
        /// Full-text search across summaries, commands, diffs, MCP args, and errors.
        #[arg(long)]
        text: Option<String>,
        /// Show failures and denials only.
        #[arg(long)]
        failed: bool,
        /// Show only calls with a nonzero shell/process exit code.
        #[arg(long)]
        exit_nonzero: bool,
        /// Return events strictly after this sequence number in ascending seq order (incremental cursor).
        #[arg(long, value_name = "SEQ", conflicts_with = "around")]
        after_seq: Option<u64>,
        /// Include read-only agent self-inspection calls (`tt query`, `tt inspect`, `tt doctor`).
        #[arg(long)]
        include_self: bool,
        /// Maximum number of events to return.
        #[arg(long, default_value_t = 50)]
        limit: usize,
        /// Emit machine-readable JSON (compact when piped, pretty on TTY).
        #[arg(long)]
        json: bool,
    },

    /// Inspect a single event by sequence number (`#seq`) or native `call_id`.
    Inspect {
        /// Event sequence number (e.g. `42`) or tool `call_id`.
        target: String,
        /// Cap each input/output blob to at most N bytes (keeps head + tail for stack traces).
        #[arg(long, value_name = "BYTES")]
        max_bytes: Option<usize>,
        /// Emit machine-readable JSON (compact when piped, pretty on TTY).
        #[arg(long)]
        json: bool,
    },

    /// Universal transparent MCP proxy (stdio or local HTTP/Streamable-HTTP) capturing real JSON-RPC args, latency, and errors.
    McpProxy {
        /// Logical MCP server name shown in `tt`.
        #[arg(long)]
        name: String,
        /// Project directory to associate events with (defaults to cwd).
        #[arg(long)]
        project: Option<PathBuf>,
        /// Upstream `http://host:port/path` Streamable-HTTP MCP endpoint (omit for stdio mode).
        #[arg(long)]
        url: Option<String>,
        /// Local listen address for HTTP proxy mode (defaults to `127.0.0.1:0`).
        #[arg(long, default_value = "127.0.0.1:0")]
        listen: String,
        /// Command and arguments for the real stdio MCP server after `--`.
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        command: Vec<String>,
    },

    /// Wrap one named stdio MCP server inside a JSON or Codex TOML config (key-scoped, reversible).
    McpWrap {
        /// Path to `.mcp.json`, `claude_desktop_config.json`, `~/.pi/agent/mcp.json`, or `~/.codex/config.toml`.
        #[arg(long)]
        config: PathBuf,
        /// Server key name under `mcpServers` or `[mcp_servers]`.
        #[arg(long)]
        server: String,
        /// Optional project directory to bind this MCP server's events to.
        #[arg(long)]
        project: Option<PathBuf>,
        /// Explicit path to the `tt` binary (defaults to `tt` on PATH, else current_exe).
        #[arg(long)]
        binary: Option<PathBuf>,
        /// Remove the wrapper instead of adding it.
        #[arg(long)]
        unwrap: bool,
    },

    /// Run any CLI command/dev server transparently while tapping its output and exit code.
    Wrap {
        /// Command and arguments after `--`.
        #[arg(required = true, trailing_var_arg = true, allow_hyphen_values = true)]
        command: Vec<String>,
    },

    /// Fast fail-open hook receiver invoked by coding agent hooks.
    Hook {
        /// Target agent (`claude`).
        agent: String,
    },

    /// Install or remove optional key-scoped live hooks (never uses whole-file receipts).
    Setup {
        /// Target agent (`claude`).
        agent: String,
        /// Explicit path to the `tt` binary (defaults to `tt` on PATH, else current_exe).
        #[arg(long)]
        binary: Option<PathBuf>,
        /// Remove our hook entries while leaving all other client settings intact.
        #[arg(long)]
        disable: bool,
    },

    /// Remove all key-scoped hooks and wrapped MCP servers, and optionally purge the local SQLite archive.
    Uninstall {
        /// Also delete local `events.sqlite3` and socket files.
        #[arg(long)]
        purge: bool,
    },

    /// Read-only collection & storage diagnostics.
    Doctor {
        /// Emit machine-readable JSON.
        #[arg(long)]
        json: bool,
    },

    /// Launch a rich synthetic demo (Codex, Claude Code, MCP proxy, multiline app error).
    Demo {
        /// Serve the authenticated single-page web UI instead of (or alongside) the TUI.
        #[arg(long)]
        web: bool,
        /// Open the browser automatically (implies `--web`).
        #[arg(long)]
        open: bool,
        /// TUI color theme (`auto` detects light vs. dark terminal; overrides `TT_THEME`).
        #[arg(long, value_enum, value_name = "THEME")]
        theme: Option<ThemeChoice>,
    },
}

/// Parse human duration strings like `30s`, `15m`, `2h`, `7d` into milliseconds.
pub fn parse_duration_ms(spec: &str) -> Result<i64, String> {
    let s = spec.trim();
    let Some((last_idx, unit_ch)) = s.char_indices().next_back() else {
        return Err(format!("invalid duration '{spec}' (use e.g. 15m, 2h, 7d)"));
    };
    if last_idx == 0 {
        return Err(format!("invalid duration '{spec}' (use e.g. 15m, 2h, 7d)"));
    }
    let num_s = &s[..last_idx];
    let value: i64 = num_s
        .parse()
        .map_err(|_| format!("invalid duration number in '{spec}'"))?;
    if value <= 0 {
        return Err(format!("duration must be positive: '{spec}'"));
    }
    let mult = match unit_ch {
        's' => 1_000,
        'm' => 60_000,
        'h' => 3_600_000,
        'd' => 86_400_000,
        _ => {
            return Err(format!(
                "unsupported duration unit '{unit_ch}' (use s, m, h, or d)"
            ));
        }
    };
    value
        .checked_mul(mult)
        .ok_or_else(|| format!("duration overflow: '{spec}'"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shorthand_routes_bare_tt_and_paths_to_watch_while_keeping_subcommands() {
        let c1 = Cli::parse_from(normalize_shorthand_args(["tt"]));
        assert!(
            matches!(c1.command, Command::Watch { ref target, .. } if target == Path::new("."))
        );

        let c2 = Cli::parse_from(normalize_shorthand_args(["tt", "."]));
        assert!(
            matches!(c2.command, Command::Watch { ref target, .. } if target == Path::new("."))
        );

        let c3 = Cli::parse_from(normalize_shorthand_args([
            "tt",
            "./api.log",
            "--from-start",
        ]));
        assert!(matches!(
            c3.command,
            Command::Watch { ref target, from_start: true, .. } if target == Path::new("./api.log")
        ));

        let c4 = Cli::parse_from(normalize_shorthand_args(["tt", "--all-projects"]));
        assert!(matches!(
            c4.command,
            Command::Watch {
                all_projects: true,
                ..
            }
        ));

        let c4a = Cli::parse_from(normalize_shorthand_args(["tt", "-a"]));
        assert!(matches!(
            c4a.command,
            Command::Watch {
                ref target,
                all_projects: true,
                ..
            } if target == Path::new(".")
        ));

        let c4b = Cli::parse_from(normalize_shorthand_args(["tt", "--all", "--failed"]));
        assert!(matches!(
            c4b.command,
            Command::Watch {
                ref target,
                all_projects: true,
                failed: true,
                ..
            } if target == Path::new(".")
        ));

        let c4c = Cli::parse_from(normalize_shorthand_args(["tt", ".", "-a"]));
        assert!(matches!(
            c4c.command,
            Command::Watch {
                ref target,
                all_projects: true,
                ..
            } if target == Path::new(".")
        ));

        let c4d = Cli::parse_from(normalize_shorthand_args(["tt", "watch", "-a"]));
        assert!(matches!(
            c4d.command,
            Command::Watch {
                all_projects: true,
                ..
            }
        ));

        let c5 = Cli::parse_from(normalize_shorthand_args(["tt", "query", "--failed"]));
        assert!(matches!(c5.command, Command::Query { failed: true, .. }));

        let c6 = Cli::parse_from(normalize_shorthand_args(["tt", "--theme", "light"]));
        assert!(matches!(
            c6.command,
            Command::Watch {
                ref target,
                theme: Some(ThemeChoice::Light),
                ..
            } if target == Path::new(".")
        ));

        let c7 = Cli::parse_from(normalize_shorthand_args([
            "tt",
            "--theme",
            "catppuccin",
            "./api.log",
        ]));
        assert!(matches!(
            c7.command,
            Command::Watch {
                ref target,
                theme: Some(ThemeChoice::Catppuccin),
                ..
            } if target == Path::new("./api.log")
        ));

        let c8 = Cli::parse_from(normalize_shorthand_args([
            "tt",
            "demo",
            "--theme",
            "tokyo-night",
        ]));
        assert!(matches!(
            c8.command,
            Command::Demo {
                theme: Some(ThemeChoice::TokyoNight),
                ..
            }
        ));

        // Typos and unknown bare subcommands MUST NOT silently open a TUI watching a fake file!
        assert!(Cli::try_parse_from(normalize_shorthand_args(["tt", "qury"])).is_err());
        assert!(Cli::try_parse_from(normalize_shorthand_args(["tt", "status"])).is_err());
        assert_eq!(parse_duration_ms("15m"), Ok(900_000));
        // Multi-byte UTF-8 duration unit must return Err cleanly, never panic!
        assert!(parse_duration_ms("5秒").is_err());
        assert!(parse_duration_ms("秒").is_err());

        // Cross-layer query flags & conflicts
        let q_agent = Cli::parse_from(normalize_shorthand_args([
            "tt",
            "query",
            "--around",
            "#42",
            "--window",
            "15s",
            "--kind",
            "log,mcp",
            "--exclude-source",
            "claude-code,codex",
            "--session",
            "sess_1",
            "--include-self",
            "--json",
        ]));
        assert!(matches!(
            q_agent.command,
            Command::Query {
                around: Some(ref a),
                window: Some(ref w),
                ref kinds,
                ref exclude_sources,
                session: Some(ref s),
                after_seq: None,
                include_self: true,
                json: true,
                ..
            } if a == "#42"
                && w == "15s"
                && kinds == &vec!["log".to_string(), "mcp".to_string()]
                && exclude_sources == &vec!["claude-code".to_string(), "codex".to_string()]
                && s == "sess_1"
        ));
        let q_cursor = Cli::parse_from(normalize_shorthand_args([
            "tt",
            "query",
            "--after-seq",
            "10",
            "--json",
        ]));
        assert!(matches!(
            q_cursor.command,
            Command::Query {
                after_seq: Some(10),
                json: true,
                ..
            }
        ));
        // `--since`/`--after-seq` conflict with `--around`; `--window` requires `--around`.
        assert!(
            Cli::try_parse_from(normalize_shorthand_args([
                "tt", "query", "--since", "5m", "--around", "42"
            ]))
            .is_err()
        );
        assert!(
            Cli::try_parse_from(normalize_shorthand_args([
                "tt",
                "query",
                "--after-seq",
                "10",
                "--around",
                "42"
            ]))
            .is_err()
        );
        assert!(
            Cli::try_parse_from(normalize_shorthand_args(["tt", "query", "--window", "15s"]))
                .is_err()
        );

        let insp = Cli::parse_from(normalize_shorthand_args([
            "tt",
            "inspect",
            "#42",
            "--max-bytes",
            "8192",
            "--json",
        ]));
        assert!(matches!(
            insp.command,
            Command::Inspect {
                ref target,
                max_bytes: Some(8192),
                json: true,
            } if target == "#42"
        ));
    }

    use std::path::Path;
}
