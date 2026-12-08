#!/usr/bin/env python3
"""Project setup and resume in a real terminal with a disposable home."""
from pathlib import Path
import os
import sys
from datetime import datetime, timezone
import tempfile
from check_multi_terminal import Pane, append


def project(home):
    root = home / "project"
    logs = root / "logs"
    logs.mkdir(parents=True)
    api, worker = logs / "api.log", logs / "worker.log"
    api.touch()
    with Pane(home, "project") as t:
        t.expect("Project sources", "[x] logs/api.log", "Enter Save & watch")
        t.expect("LIVE", "api.log", key=b"w")
        append(api, "ERROR only-file")
        t.expect("only-file")
        t.quit()
    worker.touch()
    with Pane(home, "project") as t:
        t.expect("2 selected", "logs/worker.log")
        t.expect("1 selected", "[ ] logs/worker.log", key=b"\x1b[B ")
        t.expect("LIVE", "api.log", key=b"\r", absent=["worker.log"])
        t.quit()
    with Pane(home, "project") as t:
        t.expect("LIVE", "api.log", absent=["Project sources", "worker.log"])
        t.quit()
    with Pane(home, "project", "--choose") as t:
        t.expect("[x] logs/api.log", "[ ] logs/worker.log")
        t.expect("2 selected", key=b"\x1b[B ")
        t.expect("LIVE", "worker.log", "api.log", key=b"\r")
        t.resize(80, 24)
        append(api, "ERROR project-error")
        t.expect("Last receipt", "project-error", "worker.log")
        t.expect("FROZEN", "Recent evidence", key=b"\r")
        t.expect("LIVE", key=b" ")
        t.quit()
    with Pane(home, "project") as t:
        t.expect("LIVE", "worker.log", "api.log", absent=["Project sources"])
        t.quit()
    assert list(root.iterdir()) == [logs]


def empty(home):
    with Pane(home, ".") as t:
        t.expect("No logs found", "a Add file")
        t.expect("Select a source", key=b"\r")
        t.expect("relative project file", key=b"a../no.log\r")
        t.expect("[x] logs/future.out", key=b"alogs/future.out\r")
        t.expect("LIVE", "Waiting", key=b"\r")
        (home / "logs").mkdir()
        append(home / "logs/future.out", "ERROR now-here")
        t.expect("now-here")
        t.quit()


def desktop(home):
    project = home / "project"
    project.mkdir()
    for name in ["app.log", "worker.log"]:
        (project / name).touch()
    codex = home / "Library/Logs/com.openai.codex/app.log"
    claude = home / "Library/Logs/Claude/mcp.log"
    for file in (codex, claude):
        file.parent.mkdir(parents=True)
        file.touch()
    with Pane(home, "project") as t:
        t.expect("[ ] Codex Desktop MCP", "[ ] Claude Desktop MCP", "all chats", "2 selected")
        t.expect("3 selected", key=b" ")
        t.expect("LIVE", "Codex MCP", "app.log", "worker.log", "No events", key=b"\r")
        stamp = datetime.now(timezone.utc).isoformat(timespec="milliseconds").replace("+00:00", "Z")
        append(claude, f"{stamp} [info] [excluded] Initializing server...")
        for name in ("docs", "db"):
            append(codex, f"{stamp} info [AppServerConnection] mcp_server_startup_status_updated server={name} status=ready threadId=test hostId=test")
        t.expect("docs MCP", "db MCP", "app.log", "worker.log", absent=["excluded"])
        t.resize(80, 24)
        t.expect("Last receipt", "db MCP", "docs MCP", absent=["excluded"])
        t.quit()
    with Pane(home, "project") as t:
        t.expect("LIVE", "Codex MCP", absent=["Claude", "Project sources"])
        t.quit()


if __name__ == "__main__":
    for check in [project, empty] + ([desktop] if sys.platform == "darwin" else []):
        with tempfile.TemporaryDirectory() as tmp:
            os.environ["XDG_CONFIG_HOME"] = str(Path(tmp) / ".config")
            check(Path(tmp))
            print(f"{check.__name__} passed")
