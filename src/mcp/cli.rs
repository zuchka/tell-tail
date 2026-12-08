use super::{
    discovery::{self, Root},
    model::Host,
};
use clap::{Parser, ValueEnum};
use std::{io, path::PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum Output {
    Text,
    Json,
    Tui,
    Web,
}
/// Watch existing MCP diagnostics without changing server configuration.
#[derive(Debug, Parser)]
#[command(name = "tell-tail mcp", version)]
pub struct Args {
    #[arg(skip)]
    pub desktop: bool,
    /// Open the local monitor in a browser (implies --output web).
    #[arg(long)]
    pub open: bool,
    #[arg(long, value_enum)]
    pub output: Option<Output>,
    /// Add a session-only log file beside the terminal activity rows.
    #[arg(long, value_name = "PATH")]
    pub add_source: Vec<PathBuf>,
    /// Restrict discovery to one supported desktop host.
    #[arg(long, value_enum)]
    pub source: Option<Host>,
    /// Read only this directory using the selected --source adapter.
    #[arg(long, requires = "source")]
    pub log_dir: Option<PathBuf>,
    /// Loopback port (default: choose an available port).
    #[arg(long)]
    pub web_port: Option<u16>,
    /// Persist user-selected log sources here (managed installs default beside the trace credential).
    #[arg(long)]
    pub sources_file: Option<PathBuf>,
    /// Inspect bounded existing history and exit; headless outputs only.
    #[arg(long)]
    pub once: bool,
    /// Replay synthetic logs in temporary files; do not read client logs.
    #[arg(long, conflicts_with_all = ["source", "log_dir"])]
    pub demo: bool,
    /// Replay a finite normalized tool-trace fixture without reading client logs.
    #[arg(long, conflicts_with_all = ["source", "log_dir", "demo"])]
    pub trace_replay: Option<PathBuf>,
    /// Receive Codex OTLP results on a separate loopback port (0 chooses a free port).
    #[arg(long, conflicts_with_all = ["once", "demo", "trace_replay"], requires = "trace_token_file")]
    pub trace_port: Option<u16>,
    /// Inspect local call inputs, chat names, and selected turns using this Codex session index.
    #[arg(long, requires = "trace_port", value_name = "SESSION_INDEX")]
    pub inspect_chat_index: Option<PathBuf>,
    /// Private local credential file; created if absent. Never pass the credential itself.
    #[arg(long, requires = "trace_port")]
    pub trace_token_file: Option<PathBuf>,
    /// Write a new private exporter fragment for manual client setup; never edits client settings.
    #[arg(long, requires = "trace_port")]
    pub trace_config_out: Option<PathBuf>,
}
impl Args {
    pub fn mode(&self) -> Output {
        self.output
            .unwrap_or(if self.open { Output::Web } else { Output::Text })
    }
    pub fn validate(&self) -> Result<(), &'static str> {
        if !self.add_source.is_empty() && self.mode() != Output::Tui {
            return Err("--add-source requires --output tui");
        }
        if self.mode() == Output::Tui && (self.once || self.trace_replay.is_some()) {
            return Err(
                "Terminal monitoring needs live input or --demo instead of --once or --trace-replay",
            );
        }
        if self.inspect_chat_index.is_some() && self.mode() != Output::Web {
            return Err("Call inspection requires web output");
        }
        if self.sources_file.is_some() && self.mode() != Output::Web {
            return Err("--sources-file requires web output");
        }
        if self.trace_port.is_some() && !cfg!(feature = "web") {
            return Err("Live trace capture requires the web feature; replay remains available");
        }
        if self.open && self.mode() != Output::Web {
            return Err("--open requires web output; omit --output or use --output web");
        }
        if self.web_port.is_some() && self.mode() != Output::Web {
            return Err("--web-port requires --open or --output web");
        }
        if self.once && self.mode() == Output::Web {
            return Err("--once requires text or json output");
        }
        if self.mode() == Output::Web && !cfg!(feature = "web") {
            return Err(
                "MCP web output requires a build with the web feature; use --output text or json",
            );
        }
        Ok(())
    }
    pub fn roots(&self) -> io::Result<Vec<Root>> {
        if let Some(path) = &self.log_dir {
            return Ok(vec![Root {
                host: self.source.expect("clap requires source"),
                path: path.clone(),
            }]);
        }
        let home = std::env::var_os("HOME")
            .ok_or_else(|| io::Error::other("HOME is unavailable; use --source and --log-dir"))?;
        Ok(discovery::defaults(&PathBuf::from(home))
            .into_iter()
            .filter(|r| self.source.is_none_or(|h| r.host == h))
            .collect())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn terminal_is_explicit_and_live_only() {
        for flag in [
            "--once",
            "--open",
            "--trace-replay=replay.json",
            "--web-port=1234",
        ] {
            assert!(
                Args::parse_from(["ai", "--output=tui", flag])
                    .validate()
                    .is_err()
            );
        }
        assert!(
            Args::parse_from(["ai", "--demo", "--output=tui", "--add-source=a.log"])
                .validate()
                .is_ok()
        );
        assert!(
            Args::parse_from(["ai", "--add-source=a.log"])
                .validate()
                .is_err()
        );
        assert_eq!(Args::parse_from(["mcp"]).mode(), Output::Text);
    }
    #[test]
    fn open_is_convenient_and_conflicts_are_explicit() {
        let a = Args::parse_from(["mcp", "--open"]);
        assert_eq!(a.mode(), Output::Web);
        assert!(
            Args::parse_from(["mcp", "--open", "--output", "json"])
                .validate()
                .is_err()
        );
        assert!(Args::try_parse_from(["mcp", "--log-dir", "."]).is_err());
        assert!(Args::try_parse_from(["mcp", "--alert-webhook", "http://example"]).is_err());
        assert!(Args::parse_from(["mcp", "--once"]).validate().is_ok());
    }
}
