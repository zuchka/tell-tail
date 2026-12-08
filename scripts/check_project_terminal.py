#!/usr/bin/env python3
"""Project setup and resume in a real terminal with a disposable home."""
from pathlib import Path
import hashlib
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
        t.expect("Project sources", "[ ] logs/api.log", "Enter Save & watch")
        t.expect("LIVE", "api.log", key=b" w")
        append(api, "ERROR only-file")
        t.expect("only-file")
        t.quit()
    worker.touch()
    with Pane(home, "project") as t:
        t.expect("0 selected", "logs/worker.log")
        t.expect("1 selected", "[ ] logs/worker.log", key=b" ")
        t.expect("LIVE", "api.log", key=b"\r", absent=["worker.log"])
        t.quit()
    with Pane(home, "project") as t:
        t.expect("LIVE", "api.log", "s Settings", absent=["Project sources", "worker.log"])
        t.expect("[x] logs/api.log", "[ ] logs/worker.log", key=b"s")
        append(api, "ERROR while-choosing")
        t.expect("LIVE", "while-choosing", key=b"\x1b")
        t.expect("[x] logs/api.log", "[ ] logs/worker.log", key=b"s")
        t.expect("2 selected", key=b"\x1b[B ")
        t.expect("LIVE", "worker.log", "api.log", key=b"\r")
        t.resize(80, 24)
        append(api, "ERROR project-error")
        t.expect("Last receipt", "project-error", "worker.log", "s Settings")
        t.expect("FROZEN", "Recent evidence", key=b"\r")
        t.expect("LIVE", key=b" ")
        t.quit()
    with Pane(home, "project") as t:
        t.expect("LIVE", "worker.log", "api.log", absent=["Project sources"])
        t.quit()
    assert list(root.iterdir()) == [logs]


def rescan(home):
    root = home / "project"
    root.mkdir()
    for n in range(24):
        (root / f"{n:02}.log").touch()
    with Pane(home, "project") as t:
        t.expect("0 selected", "[ ] 00.log")
        t.expect("LIVE", "00.log", key=b" \r")
        (home / ".pi/agent/sessions").mkdir(parents=True)
        (root / "new.log").touch()
        t.expect("1 selected", "[x] 00.log", key=b"s")
        t.expect("[ ] new.log", "[ ] Pi", key=b"\x1b[F")
        t.resize(80, 24)
        t.expect("[ ] new.log", "[ ] Pi")
        t.expect("1 selected", "[x] 00.log", key=b"\x1b[H")
        t.expect("LIVE", "00.log", key=b"\x1b")
        t.quit()


def pi_saved(home):
    root = home / "project"
    root.mkdir()
    sessions = home / ".pi/agent/sessions"
    sessions.mkdir(parents=True)
    path = sessions / "session.jsonl"
    def result(call):
        return json.dumps(dict(type="message", message=dict(
            role="toolResult", toolName="read", toolCallId=call,
            timestamp=int(datetime.now().timestamp()*1000), isError=True, content="PRIVATE")))
    append(path, json.dumps(dict(type="session", cwd=str(root), version=3, id="pi")))
    append(path, result("old"))
    with Pane(home, "project") as t:
        t.expect("[ ] Pi", "saved Pi sessions")
        t.expect("LIVE", "Historical", key=b" \r", absent=["1 failed", "PRIVATE"])
        append(path, result("new"))
        t.expect("1 failed", absent=["PRIVATE"])
        t.quit()
    with Pane(home, "project") as t:
        t.expect("LIVE", "Historical", absent=["Project sources", "1 failed"])
        t.quit()
    assert not (home / ".pi/agent/extensions").exists()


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
        t.expect("[ ] Codex Desktop MCP", "[ ] Claude Desktop MCP", "all chats", "0 selected")
        t.expect("[ ] Monitor tool calls and timing", "[ ] Inspect commands and nested calls",
                 "[ ] Remember activity for 7 days", "Off")
        # Inspection also needs tool results. Neither is applied until confirmed.
        t.expect("[x] Monitor tool calls", "[x] Inspect commands", "[x] Show Codex tools",
                 "Enter reviews", key=b"\x1b[A\x1b[A ")
        t.expect("Review changes with Enter", key=b"w")
        t.expect("Review changes", "login service", "Restart Codex", "may be private",
                 "100 MiB", "y Apply changes", key=b"\x1b[B \r")
        t.expect("Project sources", "[x] Remember activity", key=b"\x1b")
        assert not (home / "Library/LaunchAgents").exists()
        assert not (home / "history").exists()
        t.quit()
    with Pane(home, "project") as t:
        t.expect("[ ] Monitor tool calls", "[ ] Inspect commands", "[ ] Remember activity")
        t.expect("3 selected", key=b" \x1b[B\x1b[B \x1b[B ")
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
        t.expect("Project sources", "[x] Codex Desktop MCP", key=b"s")
        t.expect("LIVE", "app.log", key=b" \r", absent=["Codex MCP"])
        t.quit()


def history(home):
    root = home / "project"
    root.mkdir()
    (root / "api.log").touch()
    with Pane(home, "project") as t:
        t.expect("[ ] Remember activity", "[ ] api.log")
        t.expect("100 MiB", "Excludes prompts", "y Apply", key=b" \x1b[A \r",
                 absent=["Restart Codex"])
        assert not (home / "history").exists()
        t.expect("LIVE", "api.log", key=b"y")
        t.quit()
    db = home / "history/history.sqlite3"
    assert db.is_file()
    with Pane(home, "project") as t:
        t.expect("LIVE", "s Settings")
        t.expect("[x] Remember activity for 7 days", "[x] api.log", key=b"s")
        t.resize(80, 24)
        t.expect("Stop saving", "stay on disk", key=b"\x1b[A \r")
        t.expect("LIVE", "api.log", key=b"y")
        t.quit()
    assert db.is_file()
    with Pane(home, "project", "--choose") as t:
        t.expect("[ ] Remember activity for 7 days", "[x] api.log")
        t.quit()


def unmanaged(home):
    # An existing third-party exporter must stay private and untouched.
    config = home / ".codex/config.toml"
    config.parent.mkdir()
    original = "[otel]\nexporter = 'private-fixture'\n"
    config.write_text(original)
    (home / "app.log").touch()
    with Pane(home, ".") as t:
        t.expect("[-] Monitor tool calls", "[-] Inspect commands", "[ ] app.log")
        t.expect("[x] app.log", key=b" ")
        t.expect("left unchanged", key=b"\x1b[H ")
        t.expect("LIVE", "app.log", key=b"\r")
        assert b"private-fixture" not in t.raw
        t.quit()
    assert config.read_text() == original
    assert not (home / "Library/LaunchAgents").exists()


def long_review(home):
    project=home/"project"
    project.mkdir()
    (project/"api.log").touch()
    for path in [".pi/agent/settings.json",".claude/settings.json",".cursor/hooks.json"]:
        file=home/path
        file.parent.mkdir(parents=True)
        file.write_text("{}")
    (home/".grok/hooks").mkdir(parents=True)
    with Pane(home,"project") as t:
        t.expect("Project sources","api.log")
        t.expect("Review changes","Review all changes","y Apply changes",key=b"\x1b[H"+b" \x1b[B"*11+b"\r")
        t.expect("Grok Build","y Apply changes",key=b"\x1b[F")
        t.expect("All chats and projects","y Apply changes",key=b"\x1b[H")
        t.expect("Project sources",key=b"\x1b")
        t.quit()
    assert not (home/"Library/LaunchAgents").exists()
    assert not (home/".pi/agent/extensions").exists()


def agent_review(home):
    root = home / "project"
    root.mkdir()
    (root / "api.log").touch()
    config = home / ".claude/settings.json"
    config.parent.mkdir()
    original = b'{ "env": { "OTHER": "PRIVATE" } }'
    config.write_bytes(original)
    with Pane(home, "project") as t:
        t.expect("[ ] Claude Code", "[ ] api.log", "0 selected")
        t.expect("2 selected", "[x] Claude Code", key=b" \x1b[B ")
        t.expect("Review changes with Enter", key=b"w")
        t.expect("Restart Claude Code", "login service", key=b"\r")
        t.expect("Project sources", key=b"\x1b")
        assert b"PRIVATE" not in t.raw
        t.quit()
    assert config.read_bytes() == original
    assert not (home / "Library/LaunchAgents").exists()
    config.write_text('{"env":{"OTEL_EXPORTER_OTLP_ENDPOINT":"PRIVATE"}}')
    with Pane(home, "project") as t:
        t.expect("[-] Claude Code", "[ ] api.log")
        t.expect("left unchanged", key=b"\x1b[B ")
        t.expect("LIVE", "api.log", key=b"\x1b[A \r")
        t.quit()


def legacy(home):
    root = home / "project"
    root.mkdir()
    log = root / "local.log"
    log.touch()
    mcp = home / "Library/Logs/Claude/mcp.log"
    mcp.parent.mkdir(parents=True)
    mcp.touch()
    folder = home / "Library/Application Support/Tell-Tail/projects"
    folder.mkdir(mode=0o700, parents=True)
    saved = folder / (hashlib.sha256(os.fsencode(root.resolve())).hexdigest() + ".json")
    original = (Path(__file__).resolve().parents[1] / "tests/fixtures/project/v1.json").read_bytes()
    saved.write_bytes(original)
    saved.chmod(0o600)
    with Pane(home, "project", "--choose") as t:
        t.expect("[ ] Inspect commands", "[ ] Remember activity", "[x] Claude Desktop MCP")
        t.quit()
    assert saved.read_bytes() == original and not (home / "history").exists()


def mixed_agents(home):
    from check_attached_terminal import collector, result
    root = home / "project"
    root.mkdir()
    for name in ("api.log", "worker.log"):
        (root / name).touch()
    sessions = home / ".pi/agent/sessions"
    sessions.mkdir(parents=True)
    path = sessions / "local.jsonl"
    append(path, json.dumps(dict(type="session", cwd=str(root), version=3, id="PRIVATE")))
    with collector(home) as (child, port, trace):
        app = home / "Library/Application Support/Tell-Tail"
        app.mkdir(parents=True)
        config = home / ".codex/config.toml"
        config.parent.mkdir()
        for file in (config, app / "otel.toml"):
            file.write_text("[otel]\nexporter = 'test-only'\n")
        (app / "install.json").write_text(json.dumps({
            "command": "ai", "version": "0.7.0", "inspect_calls": True, "trace_links": True,
            "web_port": port, "trace_port": trace, "config": str(config)}))
        plist = home / "Library/LaunchAgents/ing.ding.tell-tail.tracing.plist"
        plist.parent.mkdir()
        plist.touch()
        with Pane(home, "project") as t:
            t.expect("0 selected", "Show Codex")
            t.expect("4 selected", key=b" " + b"\x1b[B "*3)
            names = ["api.log","worker.log","Codex","Pi"]
            t.expect("LIVE", *names, key=b"\r")
            result(home, trace, 1, 1)
            append(path, json.dumps(dict(type="message",message=dict(role="toolResult",toolCallId="PRIVATE",
                   toolName="read",isError=True,durationMs=30,timestamp=int(datetime.now().timestamp()*1000)))))
            t.expect("1 failed", *names, absent=["PRIVATE"])
            t.expect("› Pi","read",key=b"\x1b[B"*3)
            t.expect("FROZEN","Host","30 ms",key=b"\r")
            append(root/"api.log","ERROR while-frozen")
            t.expect("FROZEN",key=b"\x1b")
            t.expect("LIVE",*names,key=b" ")
            t.resize(80,24)
            t.expect("LIVE","Pi","Codex","while-frozen",key=b"\x1b[A"*3,absent=["PRIVATE"])
            t.quit()
        with Pane(home,"project") as t:
            t.expect("LIVE",*names,absent=["Project sources"])
            child.terminate()
            child.wait(timeout=4)
            t.expect("Offline","Historical","worker.log")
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
        config = home / ".codex/config.toml"
        config.parent.mkdir()
        for path in (config, app / "otel.toml"):
            path.write_text("[otel]\nexporter = 'test-only'\n")
        (app / "install.json").write_text(json.dumps({
            "command": "ai", "version": "0.7.0", "inspect_calls": True, "trace_links": True,
            "web_port": port, "trace_port": trace, "config": str(config)}))
        plist = home / "Library/LaunchAgents/ing.ding.tell-tail.tracing.plist"
        plist.parent.mkdir()
        plist.touch()
        manage(port, "", {"name": "unselected", "path": str(home / "api.log")})
        with Pane(home, "project") as t:
            t.expect("[ ] Show Codex tools", "all chats", "0 selected", "[x] Monitor tool calls",
                     "[x] Inspect commands", "[ ] Remember activity")
            t.expect("Enter reviews collector repair", key=b"r")
            t.expect("Repair and restart", "clear live activity", key=b"\r")
            t.expect("Collector repair cancelled",key=b"nr")
            t.expect("[ ] Inspect commands", "[ ] Monitor tool calls", key=b"\x1b[H ")
            t.expect("Stop the service", "Restart Codex", key=b"\r")
            t.quit()
        with Pane(home, "project") as t:
            t.expect("[x] Monitor tool calls", "[x] Inspect commands", "[ ] Show Codex tools",
                     "Capture stays on")
            t.expect("0 selected", "[x] Monitor tool calls", "[x] Inspect commands", key=b"c")
            t.expect("2 selected", key=b" \x1b[B ")
            t.expect("LIVE", "local.log", "Codex", key=b"\r", absent=["unselected"])
            result(home, trace, 1, 1)
            event(home, 21, "other", "ready")
            append(log, "ERROR mixed-example")
            t.expect("1 failed", "mixed-example", absent=["unselected", "docs MCP"])
            t.expect("Project sources", "[x] Show Codex tools", "[x] Inspect commands", key=b"s")
            t.expect("LIVE", "1 failed", "mixed-example", key=b"\x1b")
            t.expect("FROZEN", "Host", "i Show/hide", key=b"\x1b[B\r", absent=["echo PRIVATE"])
            assert b"echo PRIVATE" not in t.raw
            t.expect("Private input", "echo PRIVATE", key=b"i")
            t.expect("i Show/hide", key=b"i", absent=["echo PRIVATE"])
            t.resize(80, 24)
            t.expect("Recent evidence", "i Show/hide", absent=["echo PRIVATE"])
            t.expect("echo PRIVATE", key=b"i")
            t.expect("FROZEN", key=b"\x1b", absent=["echo PRIVATE", "Esc Back"])
            t.expect("i Show/hide", key=b"\r", absent=["echo PRIVATE"])
            t.quit()
        assert child.poll() is None
        claude = home / "Library/Logs/Claude/mcp.log"
        claude.parent.mkdir(parents=True)
        claude.touch()
        with Pane(home, "project", "--choose") as t:
            t.expect("[x] Show Codex tools", "[ ] Claude Desktop MCP")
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
    # Keep the host's installed CLIs out of the disposable inventory.
    os.environ["PATH"] = "/usr/bin:/bin"
    for check in [project, empty, rescan, pi_saved] + ([desktop, history, unmanaged, legacy, managed, agent_review, long_review, mixed_agents] if sys.platform == "darwin" else []):
        with tempfile.TemporaryDirectory() as tmp:
            os.environ["CODEX_HOME"] = str(Path(tmp) / ".codex")
            os.environ["TELL_TAIL_HISTORY_DIR"] = str(Path(tmp) / "history")
            os.environ["XDG_CONFIG_HOME"] = str(Path(tmp) / ".config")
            check(Path(tmp))
            print(f"{check.__name__} passed")
