use clap::{CommandFactory, FromArgMatches, Parser};
use std::{
    io::{self, IsTerminal, Write},
    sync::atomic::Ordering,
    thread,
    time::{Duration, Instant},
};
use tell_tail::{
    cli::{Args, DesktopArgs, Output},
    output,
    platform::StdoutWriter,
    prometheus::MetricsFile,
    runtime::{Running, Signals},
    tui,
};

fn run(args: &Args) -> io::Result<i32> {
    if let Some(port) = args.attach {
        return tui::attach(port, &Signals::install()?);
    }
    if args.add_source.is_empty()
        && !args.demo
        && !args.apple_unified
        && !args.journal
        && args.path().is_none()
        && io::stdin().is_terminal()
    {
        if io::stdout().is_terminal() && args.output == Output::Auto && args.file.is_none() {
            writeln!(
                io::stdout(),
                "{}\n\nAll options  tell-tail --help",
                tell_tail::cli::start_help()
            )?;
        } else {
            Args::command().print_help()?;
        }
        return Ok(0);
    }
    let use_tui = args.output == Output::Tui
        || (args.output == Output::Auto && !args.once && tui::available());
    if !args.add_source.is_empty()
        && (!use_tui || (args.path().is_none() && io::stdin().is_terminal()))
    {
        return Err(io::Error::other(
            "--add-source needs a primary file or pipe and terminal stdout",
        ));
    }
    if use_tui && !tui::available() {
        return Err(io::Error::other(
            "dashboard needs terminal stdout and a controlling terminal; use --output text or json",
        ));
    }
    let metrics = args
        .metrics_file
        .as_ref()
        .map(|p| MetricsFile::new(p.clone(), args.path().map(|p| p.to_owned())))
        .transpose()?;
    let signals = Signals::install()?;
    #[cfg(feature = "web")]
    if args.output == Output::Web {
        return tell_tail::web::run(args, &signals);
    }
    let mut resolved_args = args.clone();
    if use_tui {
        resolved_args.output = Output::Tui;
    }
    let mut running = Running::start(&resolved_args, signals.requested.clone())?;
    if use_tui {
        let writer = StdoutWriter::new(signals.requested.clone())?;
        let snapshot = tui::run_files(&mut running, writer, signals.requested.clone(), args)?;
        running.join()?;
        let mut writer = StdoutWriter::new(signals.requested.clone())?;
        writer.write_all(output::render(&snapshot, Output::Text)?.as_bytes())?;
        writer.flush()?;
        let signal = signals.requested.load(Ordering::Relaxed);
        return Ok(if signal > 1 { 128 + signal as i32 } else { 0 });
    }
    let mut writer = metrics
        .is_none()
        .then(|| StdoutWriter::new(signals.requested.clone()))
        .transpose()?;
    let mut published = Instant::now();
    loop {
        let snapshot = running.snapshot();
        if snapshot.state.is_final() {
            if let Some(file) = &metrics {
                file.publish(&snapshot)?;
            } else {
                writer
                    .as_mut()
                    .expect("stdout output selected")
                    .write_all(output::render(&snapshot, args.output)?.as_bytes())?;
                writer.as_mut().expect("stdout output selected").flush()?;
            }
            running.join()?;
            break;
        }
        if running.is_finished() {
            running.join()?;
            continue;
        }
        if !args.once
            && (args.output != Output::Prometheus || metrics.is_some())
            && published.elapsed() >= Duration::from_millis(u64::from(args.interval_ms))
        {
            if let Some(file) = &metrics {
                file.publish(&snapshot)?;
            } else {
                writer
                    .as_mut()
                    .expect("stdout output selected")
                    .write_all(output::render(&snapshot, args.output)?.as_bytes())?;
                writer.as_mut().expect("stdout output selected").flush()?;
            }
            published = Instant::now();
        }
        thread::sleep(Duration::from_millis(10));
    }
    let signal = signals.requested.load(Ordering::Relaxed);
    Ok(if signal > 1 { 128 + signal as i32 } else { 0 })
}
fn main() {
    #[cfg(feature = "web")]
    if tell_tail::tool_trace::service::hooks::observer() {
        return;
    }
    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == "incident")
    {
        #[cfg(feature = "web")]
        {
            use tell_tail::web::incident::{Args, run};
            let args = Args::parse_from(
                std::iter::once(std::ffi::OsString::from("tell-tail incident"))
                    .chain(std::env::args_os().skip(2)),
            );
            if let Err(e) = run(args) {
                eprintln!("tell-tail: {e}");
                std::process::exit(1);
            }
            return;
        }
        #[cfg(not(feature = "web"))]
        {
            eprintln!("tell-tail: incident open requires a build with the web feature");
            std::process::exit(2);
        }
    }
    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == "doctor")
    {
        let args = tell_tail::doctor::Args::parse_from(
            std::iter::once(std::ffi::OsString::from("tell-tail doctor"))
                .chain(std::env::args_os().skip(2)),
        );
        std::process::exit(match tell_tail::doctor::run(args) {
            Ok(code) => code,
            Err(e) if e.kind() == io::ErrorKind::BrokenPipe => 0,
            Err(_) => {
                eprintln!("tell-tail: could not write doctor report");
                2
            }
        });
    }
    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == "history")
    {
        let args = tell_tail::history::cli::Args::parse_from(
            std::iter::once(std::ffi::OsString::from("tell-tail history"))
                .chain(std::env::args_os().skip(2)),
        );
        if let Err(e) = tell_tail::history::cli::run(args) {
            eprintln!("tell-tail: {e}");
            std::process::exit(1);
        }
        return;
    }
    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == "tracing")
    {
        #[cfg(feature = "web")]
        {
            let args = tell_tail::tool_trace::service::Args::parse_from(
                std::iter::once(std::ffi::OsString::from("tell-tail tracing"))
                    .chain(std::env::args_os().skip(2)),
            );
            if let Err(error) = tell_tail::tool_trace::service::run(args) {
                eprintln!("tell-tail: {error}");
                std::process::exit(1);
            }
            return;
        }
        #[cfg(not(feature = "web"))]
        {
            eprintln!("tell-tail: tracing setup requires a build with the web feature");
            std::process::exit(2);
        }
    }

    if tell_tail::webhook::is_helper() {
        std::process::exit(tell_tail::webhook::run_helper());
    }
    if tell_tail::writer::is_helper() {
        std::process::exit(tell_tail::writer::run_helper());
    }
    let entry = std::env::args_os().nth(1);
    if let Some(name @ ("ai" | "mcp")) = entry.as_deref().and_then(|arg| arg.to_str()) {
        let desktop = name == "ai";
        let mut command = tell_tail::mcp::cli::Args::command();
        if desktop {
            command = command.name("tell-tail ai").about(
                "Watch AI activity from supported desktop logs and opt-in Codex tool results.",
            );
        }
        let matches = command
            .no_binary_name(true)
            .get_matches_from(std::env::args_os().skip(2));
        let mut args =
            tell_tail::mcp::cli::Args::from_arg_matches(&matches).unwrap_or_else(|e| e.exit());
        args.desktop = desktop;
        if let Err(message) = args.validate() {
            eprintln!("tell-tail: {message}");
            std::process::exit(2);
        }
        match tell_tail::mcp::runtime::run(&args) {
            Ok(code) => std::process::exit(code),
            Err(e) if e.kind() == io::ErrorKind::BrokenPipe => return,
            Err(e) => {
                tell_tail::writer::diagnostic(&format!("tell-tail: {e}\n"));
                std::process::exit(1);
            }
        }
    }
    let args = if entry.as_deref() == Some(std::ffi::OsStr::new("desktop")) {
        DesktopArgs::parse_from(
            std::iter::once(std::ffi::OsString::from("tell-tail desktop"))
                .chain(std::env::args_os().skip(2)),
        )
        .into_log_args()
        .unwrap_or_else(|message| {
            eprintln!("tell-tail: {message}");
            std::process::exit(2);
        })
    } else {
        let matches = Args::command().get_matches();
        let mut args = Args::from_arg_matches(&matches).unwrap_or_else(|e| e.exit());
        args.resolve_file_output();
        if args.choose
            || (matches!(args.output, Output::Auto | Output::Tui)
                && !args.once
                && args.path().is_some_and(|p| p.is_dir()))
        {
            let Some(root) = args.path().filter(|p| p.is_dir()) else {
                eprintln!(
                    "tell-tail: --choose needs a project directory, e.g. tell-tail . --choose"
                );
                std::process::exit(2);
            };
            if !matches!(args.output, Output::Auto | Output::Tui)
                || matches.ids().any(|id| {
                    !matches!(id.as_str(), "file" | "choose" | "output")
                        && matches.value_source(id.as_str())
                            == Some(clap::parser::ValueSource::CommandLine)
                })
            {
                eprintln!("tell-tail: use tell-tail . or tell-tail . --choose in a terminal");
                std::process::exit(2);
            }
            std::process::exit(match tui::project(root, args.choose) {
                Ok(code) => code,
                Err(e) => {
                    eprintln!("tell-tail: {e}");
                    1
                }
            });
        }
        args
    };
    if let Err(message) = args.validate() {
        eprintln!("tell-tail: {message}");
        std::process::exit(2);
    }
    match run(&args) {
        Ok(code) => std::process::exit(code),
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => (),
        Err(error) => {
            tell_tail::writer::diagnostic(&format!("tell-tail: {error}\n"));
            std::process::exit(1);
        }
    }
}
