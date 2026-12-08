"""Isolated macOS GUI acceptance. Only the test label and ports differ."""

import json, os, secrets, shutil, socket, sqlite3, subprocess, sys, tarfile, tempfile, time, tomllib
from pathlib import Path
from concurrent.futures import ThreadPoolExecutor
import check_multi_terminal as terminal
from check_agent_clients import calls, model, pi_model, anthropic, env, responses

ROOT = Path(__file__).resolve().parents[1]


def build(tmp, label):
    subprocess.run(
        ["cargo", "package", "--offline", "--locked", "--allow-dirty", "--no-verify"],
        cwd=ROOT,
        check=True,
    )
    version = tomllib.loads((ROOT / "Cargo.toml").read_text())["package"]["version"]
    name = f"tell-tail-{version}"
    with tarfile.open(ROOT / f"target/package/{name}.crate") as archive:
        archive.extractall(tmp, filter="data")
    source = tmp / name
    with socket.socket() as a, socket.socket() as b:
        for s in (a, b):
            s.bind(("127.0.0.1", 0))
        ports = [s.getsockname()[1] for s in (a, b)]
    for filename in ["service.rs", "service/shared.rs", "service/clients.rs"]:
        path = source / "src/tool_trace" / filename
        text = path.read_text().replace(
            '"ing.ding.tell-tail.tracing"', json.dumps(label)
        )
        path.write_text(
            text.replace("63701", str(ports[0])).replace("61193", str(ports[1]))
        )
    assert (
        f'const LABEL: &str = "{label}";'
        in (source / "src/tool_trace/service.rs").read_text()
    )
    target = ROOT / "work/isolated-install-target"
    subprocess.run(
        ["cargo", "build", "--locked", "--offline", "--target-dir", target],
        cwd=source,
        check=True,
    )
    binary = tmp / "installed tell-tail"
    shutil.copy2(target / "debug/tell-tail", binary)
    assert label.encode() in binary.read_bytes()
    return binary, ports[1]


def run_client(t, *args, **kwargs):
    # Keep consuming the PTY while a real CLI is awaiting its mock model.
    with ThreadPoolExecutor(max_workers=1) as pool:
        task = pool.submit(subprocess.run, *args, **kwargs)
        while not task.done():
            t.drain(0.05)
        return task.result()


def exercise(home, port, codex_url):
    project = home / "project"
    project.mkdir(parents=True)
    (project / "demo.log").write_text("PRIVATE_DATA")
    home_pi = home / ".pi/agent"
    home_pi.mkdir(parents=True)
    (home_pi / "settings.json").write_text("{}")
    ext = home_pi / "extensions/tell-tail.ts"
    claude = home / ".claude/settings.json"
    claude.parent.mkdir()
    original = b'{ "env": {"OTHER": "keep"} }\n'
    claude.write_bytes(original)
    claude.chmod(0o600)
    app = home / "Library/Application Support/Tell-Tail"
    client = env(home)
    os.environ.clear()
    os.environ.update(client, PATH="/usr/bin:/bin", CODEX_HOME=str(home / ".codex"))
    codex = home / ".codex/config.toml"
    codex.parent.mkdir()
    base = f"""model = "gpt-5"
model_provider = "probe"
[model_providers.probe]
name = "Local test"
base_url = "{codex_url}/v1"
wire_api = "responses"
supports_websockets = false
"""
    codex.write_text(base)
    home_key, down = b"\x1b[H", b"\x1b[B"
    stage = b" " + home_key + b" " + down * 3 + b" " + down * 3 + b" \r"

    def pane(cwd=project):
        t = terminal.Pane(cwd, ".", home=home)
        t.resize(80, 24)
        return t

    def probe_pi(t):
        with model(lambda n: pi_model(project, n)) as url:
            (home_pi / "models.json").write_text(
                json.dumps(
                    dict(
                        providers=dict(
                            probe=dict(
                                baseUrl=url,
                                api="anthropic-messages",
                                apiKey="test",
                                models=[dict(id="claude-sonnet-4-6", name="test")],
                            )
                        )
                    )
                )
            )
            proc = run_client(
                t,
                [
                    "pi",
                    "--offline",
                    "--mode",
                    "json",
                    "--model",
                    "probe/claude-sonnet-4-6",
                    "-p",
                    "Use the test tools",
                ],
                env=client,
                cwd=project,
                capture_output=True,
                timeout=30,
            )
            assert proc.returncode == 0
            t.expect("1 failed", "Pi", absent=["PRIVATE"])
            results = calls(port, 2)["calls"]
            assert len(results) == 2 and all(
                c["origin"]["agent"] == "pi" for c in results
            )

    with pane() as t:
        t.expect("0 selected", "demo.log", "Pi · live", "Claude Code")
        t.expect(
            "Review changes", "Restart Codex", "Reload Pi", "Restart Claude", key=stage
        )
        t.expect("Project sources", key=b"\x1b")
        t.quit()
    assert (
        not app.exists()
        and not ext.exists()
        and codex.read_text() == base
        and claude.read_bytes() == original
    )
    # Fail the last reviewed preference after client activation. A public
    # history directory must be rejected and all observers restored.
    history = home / "history"
    history.mkdir()
    history.chmod(0o755)
    with pane() as t:
        t.expect("0 selected", "demo.log")
        t.expect(
            "Review changes",
            "Remember activity",
            key=stage[:-1] + home_key + down * 2 + b" \r",
        )
        t.expect("History update failed", key=b"y", timeout=35)
        t.quit()
    assert not ext.exists() and claude.read_bytes() == original
    assert "[otel" not in codex.read_text()
    assert not list((home / "Library/LaunchAgents").glob("*.plist"))
    assert not list((app / "projects").glob("*.json"))
    history.chmod(0o700)
    # The temporary LaunchAgent resolves history relative to its private root.
    os.environ["TELL_TAIL_HISTORY_DIR"] = str(app / "history")
    with pane() as t:
        t.expect("0 selected", "demo.log")
        t.expect("Review changes", "y Apply changes", key=stage)
        t.expect("LIVE", "demo.log", "Codex", "Claude Code", "Pi", key=b"y", timeout=25)
        assert ext.exists() and codex.exists() and claude.read_bytes() != original
        probe_pi(t)
        with model(lambda n: anthropic(project, n)) as url:
            proc = run_client(
                t,
                [
                    "claude",
                    "-p",
                    "Use Read",
                    "--allowedTools",
                    "Read",
                    "--model",
                    "claude-sonnet-4-6",
                    "--max-turns",
                    "4",
                    "--output-format",
                    "json",
                ],
                cwd=project,
                env={
                    **client,
                    "ANTHROPIC_BASE_URL": url,
                    "ANTHROPIC_API_KEY": "test",
                    "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC": "1",
                    "DISABLE_AUTOUPDATER": "1",
                    "DISABLE_TELEMETRY": "0",
                    "OTEL_LOGS_EXPORT_INTERVAL": "500",
                },
                capture_output=True,
                timeout=35,
            )
            assert proc.returncode == 0
            results = calls(port, 4)["calls"]
            assert (
                len(results) == 4
                and sum(c["origin"]["agent"] == "claude_code" for c in results) == 2
            )
        proc = run_client(
            t,
            [
                "codex",
                "exec",
                "--skip-git-repo-check",
                "--sandbox",
                "read-only",
                "Use the local test tool",
            ],
            cwd=project,
            env=client,
            capture_output=True,
            timeout=35,
        )
        assert proc.returncode == 0
        assert (
            sum(c["origin"]["agent"] == "codex" for c in calls(port, 5)["calls"]) == 1
        )
        other = home / "other"

        def git(*args):
            subprocess.run(
                [
                    "git",
                    "-c",
                    "user.name=Fixture",
                    "-c",
                    "user.email=fixture@example.invalid",
                    *args,
                ],
                cwd=project,
                env={**os.environ, "GIT_CONFIG_NOSYSTEM": "1"},
                check=True,
                capture_output=True,
            )

        git("init", "-q")
        git("commit", "--allow-empty", "-m", "fixture")
        git("worktree", "add", "--detach", str(other))
        (other / "second.log").touch()
        with pane(other) as second:
            second.expect("0 selected", "second.log", "[x] Pi · live")
            second.expect(
                "LIVE", "second.log", key=down + b" \r", absent=["Claude Code"]
            )
            second.quit()
        moved = home / "moved"
        git("worktree", "move", str(other), str(moved))
        with pane(moved) as second:
            second.expect("0 selected", "[ ] second.log", "[x] Pi · live")
            second.quit()
        t.quit()
    with pane() as t:
        t.expect(
            "LIVE", "demo.log", "Pi", "Codex", "Claude Code", absent=["Project sources"]
        )
        t.expect("4 selected", "[x] Pi · live", key=b"s")
        t.expect("Delivery OK", "last result", key=home_key + down * 5 + b"v")
        t.expect("Repair and restart", key=b"r\r")
        t.expect("LIVE", "Pi", "demo.log", key=b"y", timeout=25)
        t.expect("4 selected", "[x] Pi · live", key=b"s")
        t.expect(
            "Delivery OK", "waiting for first result", key=home_key + down * 5 + b"v"
        )
        t.expect(
            "Review changes", key=home_key + b" " + down * 3 + b" " + down * 2 + b" \r"
        )
        t.expect(
            "LIVE",
            "demo.log",
            key=b"y",
            timeout=25,
            absent=["Claude Code", "Review changes"],
        )
        t.quit()
    assert not ext.exists() and claude.read_bytes() == original
    assert "[otel" not in codex.read_text()
    assert not list((home / "Library/LaunchAgents").glob("*.plist"))
    # Reinstall only Pi and confirm its saved and live paths write one pair
    # of summaries. The other clients must stay disabled across a restart.
    archive = app / "history/history.sqlite3"
    assert not archive.exists()
    toggle = home_key + down * 2 + b" " + down * 3 + b" \r"
    with pane() as t:
        t.expect("LIVE", "demo.log")
        t.expect("1 selected", key=b"s")
        # Select inspection on this install. It enables live capture too.
        enable_preview = home_key + down * 2 + b" " + down * 4 + b" \r"
        t.expect("Remember activity", "Reload Pi", "inspect commands", key=enable_preview)
        t.expect("LIVE", "Pi", "demo.log", key=b"y", timeout=25)
        assert (
            ext.exists()
            and "[otel" not in codex.read_text()
            and claude.read_bytes() == original
        )
        probe_pi(t)
        t.expect("› Pi", "2 calls", key=down, absent=["PRIVATE_PROBE"])
        t.resize(48, 14)
        text = t.expect("FROZEN", "1/2", "Host", key=b"\r", absent=["PRIVATE_PROBE"])
        if "bash" not in text:
            t.expect("2/2", "bash", "i Show/hide", key=b"\x1b[D")
        assert b"PRIVATE_PROBE" not in t.raw
        t.expect("printf PRIVATE_PROBE", key=b"i")
        t.expect("read", key=b"\x1b[C" if "bash" not in text else b"\x1b[D", absent=["PRIVATE_PROBE"])
        t.expect("LIVE", "demo.log", key=b" ", absent=["PRIVATE_PROBE"])
        until = time.monotonic() + 10
        while True:
            with sqlite3.connect(archive.as_uri() + "?mode=ro", uri=True) as db:
                count = db.execute("SELECT count(*) FROM records").fetchone()[0]
                state = db.execute(
                    "SELECT enabled,active IS NOT NULL,gaps FROM state"
                ).fetchone()
            if count == 2:
                break
            assert time.monotonic() < until, (count, state)
            t.drain(0.1)
        t.quit()
    with pane() as t:
        t.expect("LIVE", "Pi", "demo.log")
        t.expect("[x] Remember activity", "2 selected", key=b"s")
        t.expect("Stop saving", "Reload Pi", key=toggle)
        t.expect("LIVE", "demo.log", key=b"y", timeout=25, absent=["Review changes"])
        t.quit()
    with sqlite3.connect(archive.as_uri() + "?mode=ro", uri=True) as db:
        assert db.execute("SELECT enabled FROM state").fetchone() == (0,)
        assert db.execute("SELECT count(*) FROM records").fetchone() == (2,)
    assert b"PRIVATE" not in archive.read_bytes()
    assert not ext.exists() and not list(
        (home / "Library/LaunchAgents").glob("*.plist")
    )
    print(
        "Packaged picker, two worktrees, rollback, repair, Pi reinstall and history passed"
    )


if __name__ == "__main__":
    assert sys.platform == "darwin"
    label = "ing.ding.tell-tail.test." + secrets.token_hex(8)
    with tempfile.TemporaryDirectory(prefix="isolated picker ") as folder:
        tmp = Path(folder).resolve()
        terminal.BINARY, port = build(tmp, label)
        try:
            with model(responses) as url:
                exercise(tmp / "home", port, url)
        finally:
            subprocess.run(
                ["/bin/launchctl", "bootout", f"gui/{os.getuid()}/{label}"],
                capture_output=True,
            )
