use super::*;
use clap::{Parser, Subcommand};
#[derive(Parser)]
#[command(
    name = "tell-tail history",
    about = "Manage saved local tool and MCP evidence"
)]
pub struct Args {
    #[arg(long, global = true)]
    dir: Option<PathBuf>,
    #[command(subcommand)]
    action: Action,
}
#[derive(Subcommand)]
enum Action {
    /// Preview saved fields and retention without creating a store.
    Preview,
    /// Enable local history (days and MiB include all retained evidence).
    Enable {
        #[arg(long,default_value_t=7,value_parser=clap::value_parser!(u32).range(1..=365))]
        days: u32,
        #[arg(long,default_value_t=100,value_parser=clap::value_parser!(u32).range(1..=1024))]
        mib: u32,
    },
    /// Preview or explicitly import a selected normalized fixture, Codex OTLP batch or Codex CLI rollout.
    Import(super::import::Selection),
    /// Register an exact recorded workspace root, optionally linking a renamed root by project ID.
    Workspace {
        #[arg(long)]
        path: PathBuf,
        #[arg(long)]
        alias: String,
        #[arg(long)]
        same_as: Option<String>,
    },
    /// List registered project IDs and display aliases.
    Workspaces,
    /// Stop attributing new observations from this recorded root.
    ForgetWorkspace {
        #[arg(long)]
        path: PathBuf,
    },
    Status,
    Disable,
    /// Erase saved records, rotate the store identity and disable capture.
    Purge,
}
pub fn run(args: Args) -> Result<()> {
    if matches!(args.action, Action::Preview) {
        println!(
            "Default retention: 7 days, 100 MiB. Saved: tool/server/provider labels, adapter, observed outcome, duration and basis, optional numeric exit, source/receipt times, opaque scope and file references, revisions and coverage. Registered workspaces add a project alias and ID with available branch/revision. A selected Codex CLI rollout adds a turn reference, field presence and source byte offsets. Excluded: commands, prompts, outputs, titles, paths, credentials and native conversation IDs."
        );
        return Ok(());
    }
    let dir = args.dir.map(Ok).unwrap_or_else(directory)?;
    if let Action::Import(s) = args.action {
        return super::import::run(&dir, s);
    }
    let mut db = match Db::open(&dir, matches!(args.action, Action::Enable { .. })) {
        Err(Error::Disabled)
            if matches!(
                args.action,
                Action::Workspace { .. } | Action::ForgetWorkspace { .. }
            ) =>
        {
            return Err(Error::Disabled);
        }
        Err(Error::Disabled) => {
            println!("{{\"enabled\":false,\"records\":0}}");
            return Ok(());
        }
        other => other?,
    };
    match args.action {
        Action::Enable { days, mib } => db.enable(days, mib)?,
        Action::Disable => db.disable()?,
        Action::Purge => db.purge()?,
        Action::Workspace {
            path,
            alias,
            same_as,
        } => {
            let id = db.register(&path, &alias, same_as.as_deref())?;
            println!("{}", serde_json::json!({"id":id,"alias":alias}));
            return Ok(());
        }
        Action::ForgetWorkspace { path } => db.forget_workspace(&path)?,
        Action::Workspaces => {
            let projects: std::collections::BTreeMap<_, _> = db.registry()?.into_values().collect();
            println!("{}", serde_json::json!({"projects":projects}));
            return Ok(());
        }
        Action::Status => db.maintain(crate::mcp::time::now_ms())?,
        Action::Preview | Action::Import(_) => unreachable!(),
    }
    println!(
        "{}",
        serde_json::to_string(&db.status()?).map_err(|_| Error::Storage)?
    );
    Ok(())
}
