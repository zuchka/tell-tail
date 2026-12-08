#!/usr/bin/env python3
"""Project setup and resume in a real terminal with a disposable home."""
from pathlib import Path
import json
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
        t.expect("Codex tools · all chats · set up")
        t.expect("Enable Codex tool results?", "login service", "y Enable now", key=b" ")
        t.expect("2 selected", "Project sources", key=b"\x1b")
        assert not (home / "Library/LaunchAgents").exists()
        t.expect("3 selected", key=b"\x1b[B ")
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


def managed(home):
    from check_attached_terminal import collector, result, manage, event
    root = home / "project"
    root.mkdir()
    log = root / "local.log"
    log.touch()
    with collector(home) as (child, port, trace):
        app = home / "Library/Application Support/Tell-Tail"
        app.mkdir(parents=True)
        (app / "install.json").write_text(json.dumps({
            "web_port": port, "trace_port": trace, "config": str(home / "config.toml")}))
        plist = home / "Library/LaunchAgents/ing.ding.tell-tail.tracing.plist"
        plist.parent.mkdir()
        plist.touch()
        manage(port, "", {"name": "unselected", "path": str(home / "api.log")})
        with Pane(home, "project") as t:
            t.expect("[ ] Codex tools", "all chats", "1 selected")
            t.expect("2 selected", key=b" ")
            t.expect("LIVE", "local.log", "Codex", key=b"\r", absent=["unselected"])
            result(home, trace, 1, 1)
            event(home, 21, "other", "ready")
            append(log, "ERROR mixed-example")
            t.expect("1 failed", "mixed-example", absent=["unselected", "docs MCP"])
            t.expect("FROZEN", "Host", key=b"\x1b[B\r")
            t.quit()
        assert child.poll() is None
        claude = home / "Library/Logs/Claude/mcp.log"
        claude.parent.mkdir(parents=True)
        claude.touch()
        with Pane(home, "project", "--choose") as t:
            t.expect("[x] Codex tools", "[ ] Claude Desktop MCP")
            t.expect("3 selected", key=b"\x1b[B ")
            t.expect("LIVE", "Claude MCP", "Codex", "local.log", "No events", key=b"\r")
            stamp = datetime.now(timezone.utc).isoformat(timespec="milliseconds").replace("+00:00", "Z")
            append(claude, f"{stamp} [info] [files] Initializing server...")
            t.expect("files MCP", "Codex", "local.log", absent=["docs MCP", "unselected"])
            t.quit()
        with Pane(home, "project") as t:
            t.expect("LIVE", "local.log", "Codex", "1 failed", absent=["Project sources", "unselected", "docs MCP"])
            child.terminate()
            child.wait(timeout=4)
            t.expect("Disconnected", "Offline")
            append(log, "ERROR still-following")
            t.expect("still-following")
            t.quit()
        with Pane(home, "project") as t:
            t.expect("LIVE", "local.log", "Codex", "Offline")
            append(log, "ERROR restarted-offline")
            t.expect("restarted-offline")
            t.quit()


if __name__ == "__main__":
    for check in [project, empty] + ([desktop, managed] if sys.platform == "darwin" else []):
        with tempfile.TemporaryDirectory() as tmp:
            os.environ["XDG_CONFIG_HOME"] = str(Path(tmp) / ".config")
            check(Path(tmp))
            print(f"{check.__name__} passed")
