use clap::{Parser, ValueEnum};
use std::{
    ops::{Deref, DerefMut},
    path::PathBuf,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum Format {
    Auto,
    Text,
    Json,
    /// Whitespace-separated key=value records with quoted string support.
    Logfmt,
    /// RFC 5424 or RFC 3164 wire headers with an explicit <PRI> prefix.
    Syslog,
    /// Apple unified log NDJSON; maps messageType and skips stream metadata.
    AppleUnified,
    /// systemd journal JSON with a top-level PRIORITY field.
    Journal,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum Envelope {
    /// Saved Docker json-file envelopes; classify the inner log string.
    Docker,
    /// CRI envelopes; partial chains remain unknown rather than being reassembled.
    Cri,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum Profile {
    /// JSON level: 10 trace, 20 debug, 30 info, 40 warn, 50 error, 60 fatal.
    Pino,
    /// JSON levelno: Python's standard numeric severity mapping.
    Python,
    /// One JSON LogRecord with severityNumber in the OpenTelemetry 1..=24 range.
    Otel,
    /// Serilog compact JSON (@l; omitted informational level requires @t and @m/@mt).
    Serilog,
}
impl Profile {
    pub fn field(self) -> &'static str {
        match self {
            Self::Pino => "level",
            Self::Python => "levelno",
            Self::Otel => "severityNumber",
            Self::Serilog => "@l",
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum Output {
    Auto,
    Tui,
    Text,
    Json,
    Prometheus,
    /// Serve local metrics; stdin EOF keeps the server available until Ctrl+C.
    #[cfg(feature = "web")]
    Web,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum From {
    Start,
    End,
}

/// Shared by the short interactive greeting and the full option reference.
pub fn start_help() -> String {
    let browser = if cfg!(feature = "web") {
        "  tell-tail app.log --open    Open in browser\n"
    } else {
        ""
    };
    format!(
        "Watch local logs and inspect failures.

  tell-tail .                 Logs and agents
  tell-tail app.log           Follow new lines
  my-app 2>&1 | tell-tail     Read a pipe
  tell-tail --demo            Try sample logs
{browser}Use --from start to include existing lines.
Enter to inspect · Esc to go back
Space to resume  · q to quit"
    )
}

#[derive(Clone, Debug, Parser)]
#[command(
    version,
    about = start_help(),
    after_help = "Press a in live Watch to add a file. In a web build, use Sources in the browser.

Agent activity
  tell-tail ai --open          Watch supported Codex and Claude Desktop logs
  tell-tail ai --demo --open   Try synthetic activity and tool results
  tell-tail ai --help          Show AI Activity options

Reliability investigations
  tell-tail history preview     Show saved fields and retention limits
  tell-tail doctor              Inspect collection health and coverage
  tell-tail incident open FILE  Reopen a frozen investigation offline

System logs
  tell-tail desktop            Follow macOS unified logs or the Linux system journal
  tell-tail desktop --open     Watch system logs in the browser

MCP diagnostics
  tell-tail mcp --open         Watch desktop MCP logs
  tell-tail mcp --demo --open  Try synthetic MCP failures and recovery
  tell-tail mcp --help         Show MCP options

For a file named ai, desktop, mcp, tracing, history, doctor, or incident, use a path such as ./ai or put -- before the filename."
)]
pub struct Args {
    #[arg(skip)]
    pub project_file: bool,
    /// Review a directory's saved sources and discover new files.
    #[arg(long, requires = "file")]
    pub choose: bool,
    /// File to follow, project directory to watch, or - for stdin.
    pub file: Option<PathBuf>,
    /// Add a session-only file to the terminal. Repeat for multiple files.
    #[arg(long, value_name="PATH", conflicts_with_all=["once","demo","apple_unified"])]
    pub add_source: Vec<PathBuf>,
    /// Attach to a running local AI or MCP collector by port, read-only.
    #[arg(long,value_name="PORT",value_parser=clap::value_parser!(u16).range(1..), conflicts_with_all=["file","add_source","demo","once","from","apple_unified","alert_webhook","metrics_file"])]
    pub attach: Option<u16>,
    /// Run mixed-format synthetic logs; profile/field/path/envelope flags select matching examples.
    #[arg(long, conflicts_with_all = ["file", "apple_unified", "once", "from", "format"])]
    pub demo: bool,
    /// Stream macOS unified logs at info level; no pipe or jq required.
    #[arg(long, conflicts_with_all = ["file", "once", "from"])]
    pub apple_unified: bool,
    /// Read a file from the beginning and exit at EOF.
    #[arg(long)]
    pub once: bool,
    /// Initial position when following a file (default: end).
    #[arg(long, value_enum, conflicts_with = "once")]
    pub from: Option<From>,
    #[arg(long, value_enum, default_value = "auto")]
    pub format: Format,
    /// Exact top-level JSON or logfmt severity field; omit to recognize common field names.
    #[arg(long)]
    pub level_field: Option<String>,
    /// JSON Pointer to a nested object severity field (for example /log/level).
    #[arg(long, conflicts_with = "level_field")]
    pub level_path: Option<String>,
    /// Explicit JSON severity convention; field/path flags override its default selector.
    #[arg(long, value_enum)]
    pub profile: Option<Profile>,
    /// Unwrap a container record before applying format/profile/field options.
    #[arg(long, value_enum)]
    pub envelope: Option<Envelope>,
    #[arg(skip)]
    pub journal: bool,
    #[command(flatten)]
    pub monitor: MonitorOptions,
}

#[derive(Clone, Debug, clap::Args)]
pub struct MonitorOptions {
    /// Rolling window in seconds (1..=3600).
    #[arg(long, default_value_t = 60, value_parser = clap::value_parser!(u32).range(1..=3600))]
    pub window: u32,
    #[arg(long, value_enum, default_value = "auto")]
    pub output: Output,
    /// Port for web output (0 selects an available port).
    #[cfg(feature = "web")]
    #[arg(long)]
    pub web_port: Option<u16>,
    /// Open Watch in the browser. With a file, this implies web output.
    #[cfg(feature = "web")]
    #[arg(long)]
    pub open: bool,
    /// Atomically publish Prometheus snapshots to this file.
    #[arg(long)]
    pub metrics_file: Option<PathBuf>,
    /// Maximum buffered record size in bytes (1..=16 MiB).
    #[arg(long, default_value_t = 1_048_576, value_parser = clap::value_parser!(u32).range(1..=16_777_216))]
    pub max_record_bytes: u32,
    /// Text, JSON, and metrics-file publication interval in milliseconds.
    #[arg(long, default_value_t = 1000, value_parser = clap::value_parser!(u32).range(100..=60_000))]
    pub interval_ms: u32,
    /// POST breach/recovery JSON; use --slack or --discord for chat webhooks.
    #[arg(long, requires = "alert_error_percent")]
    pub alert_webhook: Option<String>,
    /// Format alerts for a Slack incoming webhook; requires --alert-webhook.
    #[arg(long, requires = "alert_webhook")]
    pub slack: bool,
    /// Format alerts for a Discord webhook; requires --alert-webhook.
    #[arg(long, requires = "alert_webhook", conflicts_with = "slack")]
    pub discord: bool,
    /// Alert when rolling (error + fatal) / all records is at least this percent.
    #[arg(long, requires = "alert_webhook")]
    pub alert_error_percent: Option<f64>,
    /// Message included in breach notifications (at most 4096 bytes).
    #[arg(long, requires = "alert_webhook")]
    pub alert_message: Option<String>,
    /// Minimum records in the rolling window to evaluate a breach or recovery.
    #[arg(long, default_value_t = 100, requires = "alert_webhook", value_parser = clap::value_parser!(u64).range(1..))]
    pub alert_min_records: u64,
    /// Minimum seconds between new breaches; sustained breaches only fire once.
    #[arg(long, default_value_t = 300, requires = "alert_webhook", value_parser = clap::value_parser!(u32).range(0..=86_400))]
    pub alert_cooldown: u32,
}
impl Deref for Args {
    type Target = MonitorOptions;

    fn deref(&self) -> &MonitorOptions {
        &self.monitor
    }
}
impl DerefMut for Args {
    fn deref_mut(&mut self) -> &mut MonitorOptions {
        &mut self.monitor
    }
}

#[derive(Parser)]
#[command(
    name = "tell-tail desktop",
    version,
    about = "Follow live system logs using macOS unified logging or the Linux systemd journal."
)]
pub struct DesktopArgs {
    #[command(flatten)]
    monitor: MonitorOptions,
}
impl DesktopArgs {
    pub fn into_log_args(self) -> Result<Args, &'static str> {
        let mut args = Args {
            monitor: self.monitor,
            ..Args::parse_from(["tell-tail"])
        };
        match std::env::consts::OS {
            "macos" => args.apple_unified = true,
            "linux" => args.journal = true,
            _ => return Err("Desktop system logs require macOS or Linux with systemd-journald"),
        }
        #[cfg(feature = "web")]
        if args.open && args.output == Output::Auto {
            args.output = Output::Web;
        }
        Ok(args)
    }
}

impl Args {
    /// A file can opt into the same browser shortcut as desktop. A pipe
    /// still requires explicit web output so its EOF contract stays clear.
    pub fn resolve_file_output(&mut self) {
        #[cfg(feature = "web")]
        if self.open && self.output == Output::Auto && self.path().is_some() {
            self.output = Output::Web;
        }
    }

    pub fn input_format(&self) -> Format {
        if self.apple_unified {
            Format::AppleUnified
        } else if self.journal {
            Format::Journal
        } else {
            self.format
        }
    }
    pub fn path(&self) -> Option<&std::path::Path> {
        self.file
            .as_deref()
            .filter(|p| *p != std::path::Path::new("-"))
    }
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.attach.is_some() && !matches!(self.output, Output::Auto | Output::Tui) {
            return Err("--attach requires terminal output");
        }
        if !self.add_source.is_empty() && !matches!(self.output, Output::Auto | Output::Tui) {
            return Err("--add-source requires terminal output");
        }
        if self.apple_unified {
            if !cfg!(target_os = "macos") {
                return Err(
                    "--apple-unified live capture requires macOS; use --format apple-unified for saved NDJSON",
                );
            }
            if !matches!(self.format, Format::Auto | Format::AppleUnified) {
                return Err("--apple-unified selects the apple-unified format; omit --format");
            }
        }
        if self.input_format() == Format::AppleUnified
            && !matches!(
                self.level_field.as_deref(),
                None | Some("level" | "messageType")
            )
        {
            return Err("--format apple-unified uses messageType; omit --level-field");
        }
        if self.envelope.is_some() && self.input_format() == Format::AppleUnified {
            return Err("--envelope cannot be combined with Apple unified input");
        }
        if self.input_format() == Format::Journal
            && (self.level_field.is_some() || self.envelope.is_some())
        {
            return Err("Journal JSON uses its top-level PRIORITY field");
        }
        if self.profile.is_some() && !matches!(self.input_format(), Format::Auto | Format::Json) {
            return Err("--profile requires auto or json format");
        }
        if let Some(path) = &self.level_path {
            if crate::parse::pointer_tokens(path).is_none() {
                return Err(
                    "--level-path must be a JSON Pointer with 1..=16 object keys, at most 1024 bytes, and valid ~0/~1 escapes",
                );
            }
            if !matches!(self.input_format(), Format::Auto | Format::Json) {
                return Err("--level-path requires auto or json format");
            }
        }
        #[cfg(feature = "web")]
        {
            if self.web_port.is_some() && self.output != Output::Web {
                return Err("--web-port requires --output web");
            }
            if self.open && self.output != Output::Web {
                return Err("--open requires --output web");
            }
            if self.once && self.output == Output::Web {
                return Err(
                    "--once cannot be combined with --output web; web serves final stdin metrics until Ctrl+C",
                );
            }
        }
        if self
            .alert_error_percent
            .is_some_and(|p| !p.is_finite() || !(0.0..=100.0).contains(&p))
        {
            return Err("--alert-error-percent must be a finite number from 0 to 100");
        }
        if let Some(url) = &self.alert_webhook {
            crate::webhook::validate_url(url)?;
        }
        if self.alert_message.as_ref().is_some_and(|m| m.len() > 4096) {
            return Err("--alert-message must be at most 4096 bytes");
        }
        if self.path().is_none() && (self.once || self.from.is_some()) {
            return Err("--once and --from require a file input");
        }
        if self
            .level_field
            .as_ref()
            .is_some_and(|field| field.is_empty())
        {
            return Err("--level-field must not be empty");
        }
        if self.metrics_file.is_some() && self.output != Output::Prometheus {
            return Err("--metrics-file requires --output prometheus");
        }
        if self.output == Output::Prometheus
            && self.path().is_some()
            && !self.once
            && self.metrics_file.is_none()
        {
            return Err("following in Prometheus mode requires --metrics-file");
        }
        if self.metrics_file.as_deref() == self.path() && self.path().is_some() {
            return Err("metrics output must differ from the input file");
        }
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn desktop_accepts_monitor_options_and_selects_its_own_input() {
        for arg in ["app.log", "--demo", "--once", "--source", "--apple-unified"] {
            assert!(DesktopArgs::try_parse_from(["tell-tail desktop", arg]).is_err());
        }
        #[cfg(feature = "web")]
        {
            let args = DesktopArgs::parse_from(["tell-tail desktop", "--open"])
                .into_log_args()
                .unwrap();
            assert_eq!(args.output, Output::Web);
            assert!(args.validate().is_ok());
        }
    }

    #[test]
    fn demo_rejects_other_sources_and_accepts_sample_selectors() {
        let args = Args::parse_from(["tell-tail", "--demo"]);
        assert!(args.demo);
        assert!(args.validate().is_ok());
        for extra in [
            vec!["app.log"],
            vec!["-"],
            vec!["--apple-unified"],
            vec!["--once"],
            vec!["--from", "start"],
            vec!["--format", "json"],
        ] {
            assert!(Args::try_parse_from([vec!["tell-tail", "--demo"], extra].concat()).is_err());
        }
        for extra in [
            vec!["--profile", "pino"],
            vec!["--level-field", "severity"],
            vec!["--level-path", "/log/level"],
            vec!["--envelope", "cri"],
        ] {
            let args = Args::parse_from([vec!["tell-tail", "--demo"], extra].concat());
            assert!(args.validate().is_ok());
        }
    }

    #[test]
    fn apple_source_and_capture_format_have_explicit_contracts() {
        let args = Args::parse_from(["tell-tail", "--apple-unified"]);
        assert_eq!(args.input_format(), Format::AppleUnified);
        assert_eq!(args.validate().is_ok(), cfg!(target_os = "macos"));
        for extra in [
            vec!["capture.ndjson"],
            vec!["-"],
            vec!["--once"],
            vec!["--from", "start"],
        ] {
            assert!(
                Args::try_parse_from([vec!["tell-tail", "--apple-unified"], extra].concat())
                    .is_err()
            );
        }
        assert!(
            Args::parse_from(["tell-tail", "--apple-unified", "--format", "text"])
                .validate()
                .is_err()
        );
        assert!(
            Args::parse_from([
                "tell-tail",
                "--format",
                "apple-unified",
                "--level-field",
                "severity"
            ])
            .validate()
            .is_err()
        );
        assert!(
            Args::parse_from([
                "tell-tail",
                "capture.ndjson",
                "--once",
                "--format",
                "apple-unified"
            ])
            .validate()
            .is_ok()
        );
    }
    #[test]
    fn rejects_invalid_combinations() {
        for argv in [
            vec!["tell-tail", "--once"],
            vec!["tell-tail", "a.log", "--output", "prometheus"],
            vec!["tell-tail", "--metrics-file", "a.prom"],
        ] {
            assert!(Args::try_parse_from(argv).unwrap().validate().is_err());
        }
        assert!(Args::try_parse_from(["tell-tail", "a.log", "--once", "--from", "start"]).is_err());
        assert!(Args::try_parse_from(["tell-tail", "--window", "0"]).is_err());
    }
    #[test]
    fn accepts_supported_modes() {
        for argv in [
            vec!["tell-tail"],
            vec!["tell-tail", "-"],
            vec!["tell-tail", "a.log"],
            vec!["tell-tail", "a.log", "--once", "--output", "prometheus"],
        ] {
            assert!(Args::try_parse_from(argv).unwrap().validate().is_ok());
        }
    }

    #[cfg(feature = "web")]
    #[test]
    fn web_arguments_keep_eof_and_port_contracts_explicit() {
        assert!(
            Args::try_parse_from(["tell-tail", "--output", "web", "--open"])
                .unwrap()
                .validate()
                .is_ok()
        );
        assert!(
            Args::try_parse_from(["tell-tail", "--open"])
                .unwrap()
                .validate()
                .is_err()
        );
        for port in ["0", "8765", "65535"] {
            assert!(
                Args::try_parse_from(["tell-tail", "--output", "web", "--web-port", port])
                    .unwrap()
                    .validate()
                    .is_ok()
            );
        }
        assert!(
            Args::try_parse_from(["tell-tail", "--output", "web", "--web-port", "65536"]).is_err()
        );
        assert!(
            Args::try_parse_from(["tell-tail", "--web-port", "0"])
                .unwrap()
                .validate()
                .is_err()
        );
        assert!(
            Args::try_parse_from(["tell-tail", "input.log", "--output", "web", "--once"])
                .unwrap()
                .validate()
                .is_err()
        );
    }

    #[test]
    fn rejects_invalid_alert_configuration_without_echoing_endpoints() {
        for percent in ["NaN", "inf", "101", "-0.1"] {
            let args = Args::try_parse_from([
                "tell-tail",
                "--alert-webhook",
                "http://localhost/hook",
                &format!("--alert-error-percent={percent}"),
            ])
            .unwrap();
            assert!(args.validate().is_err());
        }
        let args = Args::try_parse_from([
            "tell-tail",
            "--alert-webhook",
            "file:///secret-token",
            "--alert-error-percent",
            "25",
        ])
        .unwrap();
        let error = args.validate().unwrap_err();
        assert!(!error.contains("secret-token"));
        let args = Args::try_parse_from([
            "tell-tail",
            "--alert-webhook",
            "http://localhost",
            "--alert-error-percent",
            "25",
            "--alert-message",
            &"x".repeat(4097),
        ])
        .unwrap();
        assert!(args.validate().is_err());
        for extra in [["--alert-min-records", "0"], ["--alert-cooldown", "86401"]] {
            assert!(
                Args::try_parse_from(
                    [
                        "tell-tail",
                        "--alert-webhook",
                        "http://localhost",
                        "--alert-error-percent",
                        "25"
                    ]
                    .into_iter()
                    .chain(extra)
                )
                .is_err()
            );
        }
    }

    #[test]
    fn chat_formats_require_a_webhook_and_threshold_and_are_opt_in() {
        let defaults = Args::parse_from(["tell-tail"]);
        assert!(!defaults.slack && !defaults.discord);
        let base = [
            "tell-tail",
            "--alert-webhook",
            "https://example.com/hook",
            "--alert-error-percent",
            "25",
        ];
        let generic = Args::parse_from(base);
        assert!(!generic.slack && !generic.discord);
        for flag in ["--slack", "--discord"] {
            for extra in [
                vec![],
                vec!["--alert-error-percent", "25"],
                vec!["--alert-webhook", "https://example.com/hook"],
            ] {
                assert!(
                    Args::try_parse_from(["tell-tail", flag].into_iter().chain(extra)).is_err()
                );
            }
            let args = Args::parse_from(base.into_iter().chain([flag]));
            assert_eq!(args.slack, flag == "--slack");
            assert_eq!(args.discord, flag == "--discord");
            assert!(args.validate().is_ok());
        }
        for flags in [["--slack", "--discord"], ["--discord", "--slack"]] {
            let error = Args::try_parse_from(base.into_iter().chain(flags)).unwrap_err();
            assert_eq!(error.kind(), clap::error::ErrorKind::ArgumentConflict);
        }
    }
}
