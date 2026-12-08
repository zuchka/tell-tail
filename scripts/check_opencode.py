"""Run a real OpenCode 2 service in a disposable home with local mock inference."""

import json, os, shutil, subprocess, tempfile, time
from pathlib import Path
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import threading
from check_multi_terminal import Pane


class Local(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_POST(self):
        data = json.loads(self.rfile.read(int(self.headers.get("Content-Length", 0))))
        tools = data.get("tools", [])
        first = tools and not any(m["role"] == "tool" for m in data["messages"])
        calls = [
            dict(
                index=i,
                id=f"test{i}",
                type="function",
                function=dict(
                    name="read",
                    arguments=json.dumps(dict(path=str(self.server.project / file))),
                ),
            )
            for i, file in enumerate(["demo.log", "absent.log"])
        ]
        calls.append(
            dict(
                index=2,
                id="test2",
                type="function",
                function=dict(
                    name="shell",
                    arguments=json.dumps(
                        dict(
                            command="printf INSPECT_TEST",
                            description="test local command",
                        )
                    ),
                ),
            )
        )
        text = dict(role="assistant", content="done")
        self.send_response(200)
        if not data.get("stream"):
            self.send_header("Content-Type", "application/json")
            self.end_headers()
            self.wfile.write(
                json.dumps(
                    dict(
                        id="test",
                        model="coder",
                        choices=[dict(index=0, message=text, finish_reason="stop")],
                    )
                ).encode()
            )
            return
        self.send_header("Content-Type", "text/event-stream")
        self.end_headers()
        for delta, reason in [
            (dict(role="assistant", tool_calls=calls) if first else text, None),
            ({}, "tool_calls" if first else "stop"),
        ]:
            payload = dict(
                id="chatcmpl-test",
                object="chat.completion.chunk",
                created=1,
                model="coder",
                choices=[dict(index=0, delta=delta, finish_reason=reason)],
            )
            self.wfile.write(f"data: {json.dumps(payload)}\n\n".encode())
        self.wfile.write(b"data: [DONE]\n\n")


def run(home, model):
    project = home / "project"
    project.mkdir()
    model.project = project
    (project / "demo.log").write_text("PRIVATE")
    config = home / ".config/opencode/opencode.json"
    config.parent.mkdir(parents=True)
    config.write_text(
        json.dumps(
            dict(
                model="probe/coder",
                providers=dict(
                    probe=dict(
                        env=["PROBE_KEY"],
                        package="@opencode/ai/providers/openai-compatible",
                        settings=dict(
                            baseURL=f"http://127.0.0.1:{model.server_port}/v1"
                        ),
                        models=dict(coder=dict(modelID="coder")),
                    )
                ),
            )
        )
    )
    binary = shutil.which("opencode2") or shutil.which("opencode")
    assert binary
    os.environ.clear()
    os.environ.update(
        HOME=str(home),
        XDG_STATE_HOME=str(home / ".local/state"),
        XDG_CONFIG_HOME=str(home / ".config"),
        XDG_DATA_HOME=str(home / ".local/share"),
        XDG_CACHE_HOME=str(home / ".cache"),
        TELL_TAIL_HISTORY_DIR=str(home / "history"),
        PATH="/usr/bin:/bin",
        PROBE_KEY="test",
        OPENCODE_DISABLE_AUTOUPDATE="1",
        OPENCODE_DISABLE_MODELS_FETCH="1",
    )
    version = subprocess.check_output(
        [binary, "--version"], cwd=project, text=True
    ).strip()
    assert "2." in version, version

    def start():
        child = subprocess.Popen(
            [binary, "serve", "--service", "--hostname", "127.0.0.1", "--port", "0"],
            cwd=project,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
        until = time.monotonic() + 10
        while not (home / ".local/state/opencode/service.json").exists():
            assert child.poll() is None and time.monotonic() < until
            time.sleep(0.05)
        return child

    child = start()
    try:
        with Pane(home, "project") as t:
            t.expect("OpenCode", "demo.log")
            t.expect("commands on", "Private commands", key=b"\x1b[Fi")
            t.expect("Command inspection off", key=b"i")
            t.expect("0 selected", key=b"c")
            t.expect(
                "LIVE", "OpenCode", "No results", key=b"\x1b[Fi\r", absent=["PRIVATE"]
            )
            result = subprocess.run(
                [
                    binary,
                    "run",
                    "--format",
                    "json",
                    "--model",
                    "probe/coder",
                    "Use the local read and shell tools",
                ],
                cwd=project,
                capture_output=True,
                timeout=30,
            )
            assert result.returncode == 0, (result.returncode, result.stderr[:300])
            states = [
                entry["part"]["state"]["status"]
                for entry in map(json.loads, result.stdout.splitlines())
                if entry["type"] == "tool_use"
            ]
            assert sorted(states) == ["completed", "completed", "error"], states
            t.expect("1 failed", "3 calls", absent=["PRIVATE", "INSPECT_TEST"])
            t.resize(104, 42)
            t.expect("3 calls", "Last 60s", absent=["INSPECT_TEST"])
            t.expect("FROZEN", "1/3", "Commands in Inspect", key=b"\r")
            for i in (2, 3):
                if "Command · printf INSPECT_TEST" in "\n".join(t.screen.display):
                    break
                t.expect(f"{i}/3", key=b"\x1b[C")
            t.expect("Command · printf INSPECT_TEST", " ms", absent=["PRIVATE"])
            t.expect("LIVE", key=b" ", absent=["INSPECT_TEST"])
            child.terminate()
            child.wait(timeout=8)
            t.expect("Offline")
            child = start()
            t.expect("1 failed", absent=["PRIVATE", "INSPECT_TEST"])
            t.expect("commands on", key=b"s")
            t.expect("Command inspection off", key=b"\x1b[Fi")
            t.expect("LIVE", "Historical", key=b"\r", absent=["INSPECT_TEST"])
            t.quit()
        with Pane(home, "project") as t:
            t.expect("LIVE", "Historical", absent=["INSPECT_TEST"])
            t.expect("OpenCode", key=b"s", absent=["commands on"])
            t.quit()
        print(version, "service, tools and restart passed")
    finally:
        if child.poll() is None:
            child.terminate()
        child.wait(timeout=8)


if __name__ == "__main__":
    with (
        tempfile.TemporaryDirectory() as tmp,
        ThreadingHTTPServer(("127.0.0.1", 0), Local) as model,
    ):
        threading.Thread(target=model.serve_forever, daemon=True).start()
        try:
            run(Path(tmp).resolve(), model)
        finally:
            model.shutdown()
