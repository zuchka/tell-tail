"""Opt-in offline client probes. No inherited keys, prompts or user settings."""

import json
import os
import shutil
import subprocess
import sys
import tempfile
import threading
import time
from contextlib import contextmanager
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

from check_attached_terminal import collector, request

COMMAND = "printf PRIVATE_PROBE"


def env(root):
    return {
        "HOME": str(root),
        "PATH": os.environ["PATH"],
        "TERM": "xterm-256color",
        "XDG_CONFIG_HOME": str(root / "config"),
        "XDG_DATA_HOME": str(root / "data"),
        "TELL_TAIL_HISTORY_DIR": str(root / "history"),
    }


class Model(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_POST(self):
        raw = self.rfile.read(int(self.headers.get("Content-Length", 0)))
        if self.path.split("?")[0] not in (
            "/v1/responses",
            "/v1/messages",
            "/v1/chat/completions",
        ):
            self.send_response(204)
            self.end_headers()
            return
        self.server.turn += 1
        n = self.server.turn
        if n > (8 if self.server.route else 4):
            self.send_error(400)
            return
        if self.server.route:
            n = self.server.route(n, json.loads(raw))
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.end_headers()
        for name, fields in self.server.events(n):
            data = json.dumps(dict(type=name, **fields))
            self.wfile.write(f"event: {name}\ndata: {data}\n\n".encode())


@contextmanager
def model(events, *, route=None):
    with ThreadingHTTPServer(("127.0.0.1", 0), Model) as server:
        server.turn = 0
        server.events = events
        server.route = route
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            yield f"http://127.0.0.1:{server.server_port}"
        finally:
            server.shutdown()
            thread.join()


def responses(n):
    item = (
        dict(
            type="function_call",
            name="exec_command",
            call_id="call_probe",
            id="fc_probe",
            arguments=json.dumps({"cmd": COMMAND}),
        )
        if n == 1
        else dict(
            type="message",
            role="assistant",
            id="msg_probe",
            content=[dict(type="output_text", text="Done")],
        )
    )
    response = dict(id=f"resp_{n}", object="response", status="in_progress", output=[])
    yield "response.created", {"response": response}
    yield "response.output_item.done", {"output_index": 0, "item": item}
    yield (
        "response.completed",
        {"response": dict(response, status="completed", output=[item])},
    )


def calls(port, count):
    until = time.monotonic() + 6
    while True:
        raw = request(port, "/api/traces/calls")
        assert b"PRIVATE" not in raw
        page = json.loads(raw)
        if len(page["calls"]) >= count:
            return page
        assert time.monotonic() < until, "missing tool results"
        time.sleep(0.1)


def interactive_codex(root, client):
    """Run the real inline UI. Supply cursor replies, never answer prompts."""
    import fcntl
    import pty
    import select
    import struct
    import termios

    master, slave = pty.openpty()
    fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", 32, 100, 0, 0))

    proc = subprocess.Popen(
        [
            "codex",
            "--no-daemon",
            "--no-alt-screen",
            "--sandbox",
            "read-only",
            "Use the local test tool",
        ],
        cwd=root,
        env=client,
        stdin=slave,
        stdout=slave,
        stderr=slave,
        start_new_session=True,
    )
    try:
        end = time.monotonic() + 30
        stop = None
        tail = b""
        while proc.poll() is None:
            now = time.monotonic()
            assert now < end, "interactive Codex timed out"
            if stop is not None and now >= stop:
                os.write(master, b"\x03")
                stop = float("inf")
            if not select.select([master], [], [], 0.1)[0]:
                continue
            buf = os.read(master, 65536)
            for query, response in (
                (b"\x1b[6n", b"\x1b[1;1R"),
                (b"\x1b[c", b"\x1b[?1;2c"),
                (b"\x1b[?u", b"\x1b[?0u"),
            ):
                if query in buf:
                    os.write(master, response)
            tail = (tail + buf)[-4096:]
            if stop is None and b"Done" in tail:
                os.write(master, b"\x03")
                stop = now + 0.5
        assert proc.returncode == 0, f"Codex TUI exit {proc.returncode}"
    finally:
        os.close(master)
        os.close(slave)
        if proc.poll() is None:
            proc.terminate()
            proc.wait(timeout=6)


def codex(root, inspect, interactive=False):
    home = root / ("alternate home" if inspect else ".codex")
    home.mkdir()
    with collector(root, inspect) as (_, port, _), model(responses) as url:
        config = f'''model = "gpt-5"
model_provider = "probe"
[model_providers.probe]
name = "Local test"
base_url = "{url}/v1"
wire_api = "responses"
supports_websockets = false
'''
        if interactive:
            config += f'\n[projects.{json.dumps(str(root.resolve()))}]\ntrust_level = "trusted"\n'
            config = "check_for_update_on_startup = false\n" + config
        (home / "config.toml").write_text(config + (root / "otel.toml").read_text())
        client = env(root)
        client["CODEX_HOME"] = str(home)
        client.update(GIT_ALLOW_PROTOCOL="file", GIT_TERMINAL_PROMPT="0")
        if interactive:
            interactive_codex(root, client)
        else:
            run = subprocess.run(
                [
                    "codex",
                    "exec",
                    "--skip-git-repo-check",
                    "--sandbox",
                    "read-only",
                    "Use the local test tool",
                ],
                cwd=root,
                env=client,
                check=False,
                capture_output=True,
                timeout=35,
            )
            assert run.returncode == 0, f"Codex exit {run.returncode}"
        page = calls(port, 1)
        assert len(page["calls"]) == 1
        call = page["calls"][0]
        assert call["tool"] == "functions.exec_command" and call["execution_success"]
        assert call["duration_ms"] is not None and call["origin"]["agent"] == "codex"
        if inspect:
            assert call["inspection"]["exit_code"] == 0
            path = f"/api/traces/call/{call['id']}?as_of={page['as_of']}&input=1"
            assert (
                json.loads(
                    request(port, path, headers={"X-Tell-Tail-Inspect": "local-input"})
                )["input"]
                == COMMAND
            )
        else:
            assert "inspection" not in call


def nested_turn(n, body):
    # The parent can resume concurrently with the child. Route by the
    # child's own first request, never by the order those requests arrive.
    if n == 1:
        return 1
    messages = body["messages"]
    if len(messages) == 1 and "PRIVATE_CHILD" in json.dumps(messages[0]):
        return 2
    return 3


def anthropic(root, n, *, denial=False, nested=False):
    stop = "tool_use" if n == 1 or (nested and n == 2) else "end_turn"
    yield (
        "message_start",
        {
            "message": dict(
                id=f"msg_test{n}",
                type="message",
                role="assistant",
                content=[],
                model="claude-sonnet-4-6",
                stop_reason=None,
                stop_sequence=None,
                usage=dict(input_tokens=11, output_tokens=1),
            )
        },
    )
    if stop == "tool_use":
        files = ["demo.log"] if nested else ["demo.log", "absent.log"]
        if denial:
            files.append("denied.log")
        for i, file in enumerate(files):
            tool = "Write" if file == "denied.log" else "Read"
            args = dict(file_path=str(root / file))
            if nested and n == 1:
                tool = "Agent"
                args = dict(
                    description="Check demo",
                    prompt="PRIVATE_CHILD Use Read to check demo.log once",
                    subagent_type="general-purpose",
                )
            if tool == "Write":
                args["content"] = "PRIVATE_BLOCKED"
            yield (
                "content_block_start",
                dict(
                    index=i,
                    content_block=dict(
                        type="tool_use", id=f"toolu_test{n}_{i}", name=tool, input={}
                    ),
                ),
            )
            yield (
                "content_block_delta",
                dict(
                    index=i,
                    delta=dict(
                        type="input_json_delta",
                        partial_json=json.dumps(args),
                    ),
                ),
            )
            yield "content_block_stop", dict(index=i)
    else:
        yield (
            "content_block_start",
            dict(index=0, content_block=dict(type="text", text="")),
        )
        yield (
            "content_block_delta",
            dict(index=0, delta=dict(type="text_delta", text="Done")),
        )
        yield "content_block_stop", dict(index=0)
    yield (
        "message_delta",
        dict(
            delta=dict(stop_reason=stop, stop_sequence=None),
            usage=dict(output_tokens=10),
        ),
    )
    yield "message_stop", {}


def claude(root, inspect, *, nested=False):
    root = root.resolve()
    with (
        collector(root, False) as (_, port, trace),
        model(
            lambda n: anthropic(root, n, denial=not nested, nested=nested),
            route=nested_turn if nested else None,
        ) as url,
    ):
        (root / "demo.log").write_text("PRIVATE_TEST")
        grants = root / "key.agents"
        grants.mkdir(mode=0o700)
        token = os.urandom(32).hex()
        grant = grants / "claude_code.grant"
        grant.write_text(
            json.dumps(
                dict(
                    agent="claude_code",
                    port=trace,
                    token=token,
                    inspect=inspect,
                    projects=str(root / ".claude/projects") if inspect else None,
                )
            )
        )
        grant.chmod(0o600)
        settings = root / ".claude/settings.json"
        settings.parent.mkdir()
        settings.write_text(
            json.dumps(
                {
                    "env": dict(
                        CLAUDE_CODE_ENABLE_TELEMETRY="1",
                        OTEL_LOGS_EXPORTER="otlp",
                        OTEL_EXPORTER_OTLP_LOGS_ENDPOINT=f"http://127.0.0.1:{trace}/v1/agents/claude_code/logs",
                        OTEL_EXPORTER_OTLP_LOGS_PROTOCOL="http/protobuf",
                        OTEL_EXPORTER_OTLP_LOGS_HEADERS=f"x-tell-tail-probe-key={token}",
                    )
                }
            )
        )
        client = env(root)
        client.update(
            ANTHROPIC_BASE_URL=url,
            ANTHROPIC_API_KEY="test",
            CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC="1",
            DISABLE_AUTOUPDATER="1",
            DISABLE_TELEMETRY="0",
            OTEL_LOGS_EXPORT_INTERVAL="500",
        )
        run = subprocess.run(
            [
                "claude",
                "-p",
                "Use Read",
                "--permission-mode",
                "dontAsk",
                "--allowedTools",
                "Read,Agent" if nested else "Read",
                "--model",
                "claude-sonnet-4-6",
                "--max-turns",
                "4",
                "--output-format",
                "json",
            ],
            cwd=root,
            env=client,
            timeout=30,
            check=False,
            capture_output=True,
        )
        assert run.returncode == 0, f"Claude Code exit {run.returncode}"
        if nested:
            # Confirm the client actually ran the Read inside its subagent.
            assert any(
                "toolu_test2_0" in path.read_text()
                for path in (root / ".claude/projects").glob("**/subagents/*.jsonl")
            )
            page = calls(port, 2)
            assert sorted(c["tool"] for c in page["calls"]) == ["Agent", "Read"]
            for c in page["calls"]:
                assert c["origin"]["agent"] == "claude_code"
                assert c["execution_success"] and c["duration_ms"] is not None
                path = f"/api/traces/call/{c['id']}?as_of={page['as_of']}"
                detail = request(port, path)
                assert b"PRIVATE" not in detail
                assert "parent_id" not in json.loads(detail)
            return
        assert not (root / "denied.log").exists()
        assert len(json.loads(run.stdout)["permission_denials"]) == 1
        page = calls(port, 3)
        assert len(page["calls"]) == 3
        (denied,) = (c for c in page["calls"] if c["tool"] == "Write")
        assert (
            denied["status"] == "denied" and denied["origin"]["agent"] == "claude_code"
        )
        assert denied["duration_ms"] is None and denied["execution_success"] is None
        results = [c for c in page["calls"] if c["tool"] == "Read"]
        if inspect:
            for c in results:
                path = f"/api/traces/call/{c['id']}?as_of={page['as_of']}&input=1"
                detail = request(
                    port, path, headers={"X-Tell-Tail-Inspect": "local-input"}
                )
                assert Path(json.loads(detail)["input"]).name == (
                    "demo.log" if c["execution_success"] else "absent.log"
                )
        else:
            assert all("inspection" not in c for c in results)
        assert len(results) == 2
        assert sorted(c["execution_success"] for c in results) == [False, True]
        assert all(
            c["duration_ms"] is not None
            and c["tool"] == "Read"
            and c["origin"]["agent"] == "claude_code"
            for c in results
        )


def pi_model(root, n):
    for name, fields in anthropic(root, n):
        if name == "content_block_start" and n == 1:
            fields["content_block"]["name"] = "bash" if fields["index"] == 0 else "read"
        if name == "content_block_delta" and n == 1:
            fields["delta"]["partial_json"] = json.dumps(
                dict(command=COMMAND)
                if fields["index"] == 0
                else dict(path=str(root / "absent.log"))
            )
        yield name, fields


def pi(root, inspect):
    root = root.resolve()
    home = root / "pi home"
    ext = home / "extensions/tell-tail.ts"
    ext.parent.mkdir(parents=True)
    with (
        collector(root, False) as (_, port, trace),
        model(lambda n: pi_model(root, n)) as url,
    ):
        grant = root / "key.agents/pi.grant"
        grant.parent.mkdir(mode=0o700)
        grant.write_text(
            json.dumps(
                dict(
                    agent="pi", token=os.urandom(32).hex(), inspect=inspect, port=trace
                )
            )
        )
        grant.chmod(0o600)
        source = (
            Path(
                os.environ.get(
                    "TELL_TAIL_TEST_PACKAGE", Path(__file__).resolve().parents[1]
                )
            )
            / "src/tool_trace/service/pi.ts"
        )
        ext.write_text(
            source.read_text().replace("__GRANT_PATH__", json.dumps(str(grant)))
        )
        (home / "models.json").write_text(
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
        client = env(root)
        client["PI_CODING_AGENT_DIR"] = str(home)
        run = subprocess.run(
            [
                "pi",
                "--offline",
                "--mode",
                "json",
                "--model",
                "probe/claude-sonnet-4-6",
                *(["--no-session"] if inspect else []),
                "-p",
                "Use the local test tools",
            ],
            cwd=root,
            env=client,
            check=False,
            capture_output=True,
            timeout=30,
        )
        assert run.returncode == 0, f"Pi exit {run.returncode}"
        page = calls(port, 2)
        results = page["calls"]
        assert len(results) == 2 and all(c["origin"]["agent"] == "pi" for c in results)
        assert sorted(c["tool_error"] for c in results) == [False, True]
        assert all(c["duration_ms"] is not None for c in results)
        assert any("inspection" in c for c in results) == inspect
        assert bool(list(home.glob("sessions/**/*.jsonl"))) != inspect


if __name__ == "__main__":
    clients = {"codex": codex, "claude": claude, "pi": pi}
    for probe in sys.argv[1:] or ["codex"]:
        name = {"codex-tui": "codex", "claude-nested": "claude"}.get(probe, probe)
        if name not in clients:
            raise SystemExit(f"Unknown client probe {probe}")
        assert shutil.which(name), f"{name} not installed"
        for inspect in (False, True):
            with tempfile.TemporaryDirectory(prefix="agent smoke ") as tmp:
                root = Path(tmp)
                version = subprocess.check_output(
                    [name, "--version"],
                    cwd=root,
                    env=env(root),
                    stderr=subprocess.DEVNULL,
                    text=True,
                ).strip()
                if probe == "codex-tui":
                    codex(root, inspect, interactive=True)
                elif probe == "claude-nested":
                    claude(root, inspect, nested=True)
                else:
                    clients[name](root, inspect)
                print(probe, version, "inspection", inspect, "passed")
