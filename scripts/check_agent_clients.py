"""Opt-in offline client probes. No inherited keys, prompts or user settings."""
from contextlib import contextmanager
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import threading
import time

from check_attached_terminal import collector, request

COMMAND = "printf PRIVATE_PROBE"


def env(root):
    return {"HOME": str(root), "PATH": os.environ["PATH"], "TERM": "xterm-256color",
            "XDG_CONFIG_HOME": str(root / "config"), "XDG_DATA_HOME": str(root / "data"),
            "TELL_TAIL_HISTORY_DIR": str(root / "history")}


class Model(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_POST(self):
        self.rfile.read(int(self.headers.get("Content-Length", 0)))
        if self.path.split("?")[0] not in ("/v1/responses", "/v1/messages", "/v1/chat/completions"):
            self.send_response(204)
            self.end_headers()
            return
        self.server.turn += 1
        n = self.server.turn
        if n > 4:
            self.send_error(400)
            return
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.end_headers()
        for name, fields in self.server.events(n):
            data = json.dumps(dict(type=name, **fields))
            self.wfile.write(f"event: {name}\ndata: {data}\n\n".encode())


@contextmanager
def model(events):
    with ThreadingHTTPServer(("127.0.0.1", 0), Model) as server:
        server.turn = 0
        server.events = events
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            yield f"http://127.0.0.1:{server.server_port}"
        finally:
            server.shutdown()
            thread.join()


def responses(n):
    item = (dict(type="function_call", name="exec_command", call_id="call_probe", id="fc_probe",
                 arguments=json.dumps({"cmd": COMMAND})) if n == 1 else
            dict(type="message", role="assistant", id="msg_probe",
                 content=[dict(type="output_text", text="Done")]))
    response = dict(id=f"resp_{n}", object="response", status="in_progress", output=[])
    yield "response.created", {"response": response}
    yield "response.output_item.done", {"output_index": 0, "item": item}
    yield "response.completed", {"response": dict(response, status="completed", output=[item])}


def calls(port, count):
    until = time.monotonic() + 6
    while True:
        raw = request(port, "/api/traces/calls")
        assert b"PRIVATE" not in raw
        page = json.loads(raw)
        if len(page["calls"]) >= count:
            return page
        assert time.monotonic() < until, "missing tool results"
        time.sleep(.1)


def codex(root, inspect):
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
        (home / "config.toml").write_text(config + (root / "otel.toml").read_text())
        client = env(root)
        client["CODEX_HOME"] = str(home)
        run = subprocess.run(["codex", "exec", "--skip-git-repo-check", "--sandbox", "read-only",
                              "Use the local test tool"], cwd=root, env=client, capture_output=True, timeout=35)
        assert run.returncode == 0, f"Codex exit {run.returncode}"
        page = calls(port, 1)
        assert len(page["calls"]) == 1
        call = page["calls"][0]
        assert call["tool"] == "functions.exec_command" and call["execution_success"]
        assert call["duration_ms"] is not None and call["origin"]["agent"] == "codex"
        if inspect:
            assert call["inspection"]["exit_code"] == 0
            path = f'/api/traces/call/{call["id"]}?as_of={page["as_of"]}&input=1'
            assert json.loads(request(port, path, headers={"X-Tell-Tail-Inspect": "local-input"}))["input"] == COMMAND
        else:
            assert "inspection" not in call


if __name__ == "__main__":
    for name in sys.argv[1:] or ["codex"]:
        assert shutil.which(name), f"{name} not installed"
        for inspect in (False, True):
            with tempfile.TemporaryDirectory(prefix="agent smoke ") as tmp:
                root = Path(tmp)
                version = subprocess.check_output([name, "--version"], cwd=root, env=env(root), stderr=subprocess.DEVNULL, text=True).strip()
                globals()[name](root, inspect)
                print(version, "inspection", inspect, "passed")
