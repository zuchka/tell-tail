#!/usr/bin/env python3
"""Two real files and synthetic tool/MCP receipts on an isolated loopback collector."""
from contextlib import contextmanager
import http.client
import json
import os
from pathlib import Path
import re
import select
import subprocess
import tempfile
import time

from check_multi_terminal import BINARY, Pane, append, review


def request(port, path, body=None, headers=None):
    conn = http.client.HTTPConnection("127.0.0.1", port, timeout=3)
    try:
        conn.request("GET" if body is None else "POST", path, body, headers or {})
        response = conn.getresponse()
        data = response.read()
        assert response.status in (200, 201, 204), (response.status, data[:100])
        return data
    finally:
        conn.close()


def manage(port, path, payload):
    return json.loads(request(port, "/api/log-sources" + path, json.dumps(payload), {
        "Content-Type": "application/json", "Origin": f"http://127.0.0.1:{port}",
        "X-Tell-Tail-Action": "manage-sources"}))


def snapshot(port):
    data = request(port, "/api/monitor/snapshot", headers={"X-Tell-Tail-Monitor": "1"})
    assert b"PRIVATE" not in data and len(data) <= 512 * 1024
    return json.loads(data)


def message(number, data):
    def varint(n):
        return bytes([n]) if n < 128 else bytes([128 | (n & 127)]) + varint(n >> 7)
    return varint(8 * number + 2) + varint(len(data)) + data


def result(root, trace, index, exit_code=0):
    fields = {"event.name": "codex.tool_result", "tool_namespace": "functions",
              "tool_name": "exec_command", "conversation.id": "PRIVATE_CHAT",
              "call_id": f"PRIVATE_CALL_{index}", "success": "true",
              "arguments": '{"cmd":"echo PRIVATE"}',
              "output": f"Chunk ID: abc\nWall time: 0.1 seconds\nProcess exited with code {exit_code}\nOutput:\nPRIVATE"}
    attrs = b"".join(message(6, message(1, k.encode()) + message(2, message(1, v.encode())))
                     for k, v in fields.items())
    request(trace, "/v1/logs", message(1, message(2, message(2, attrs))), {
        "Content-Type": "application/x-protobuf",
        "X-Tell-Tail-Probe-Key": (root / "key").read_text().strip()})


def event(root, second, run, status):
    append(root / "desktop" / "events.log",
           f"2026-12-07T10:42:{second:02}Z info [AppServerConnection] "
           f"mcp_server_startup_status_updated server=docs status={status} "
           f"threadId=PRIVATE_{run} hostId=local")


@contextmanager
def collector(root, inspect=True):
    (root / "desktop").mkdir()
    (root / "desktop" / "events.log").touch()
    (root / "empty-index").touch()
    for name in ("api.log", "worker.log"):
        (root / name).touch()
    child = subprocess.Popen([BINARY, "ai", "--source=codex-desktop", "--log-dir", root / "desktop",
                              "--output=web", "--trace-port=0", "--trace-token-file", root / "key",
                              *(["--inspect-chat-index", root / "empty-index"] if inspect else []),
                              "--trace-config-out", root / "otel.toml", "--sources-file", root / "registry.json"],
                             cwd=root, env={**os.environ, "HOME": str(root), "TELL_TAIL_HISTORY_DIR": str(root / "history")}, stdout=subprocess.DEVNULL,
                             stderr=subprocess.PIPE, bufsize=0)
    try:
        ports = {}
        for _ in range(8):
            assert select.select([child.stderr], [], [], 5)[0], "Collector startup timed out"
            line = child.stderr.readline()
            assert line, child.poll()
            match = re.search(rb"127.0.0.1:(\d+)", line)
            if match:
                ports["trace" if b"intake" in line else "web"] = int(match[1])
            if len(ports) == 2:
                break
        yield child, ports["web"], ports["trace"]
    finally:
        if child.poll() is None:
            child.terminate()
        child.wait(timeout=4)
        child.stderr.close()


def exercise(root):
    with collector(root) as (child, port, trace):
        manage(port, "", {"name": "api.log", "path": str(root / "api.log")})
        append(root / "api.log", "ERROR GET /checkout 504")
        with Pane(root, "--attach", str(port)) as t:
            t.expect("api.log", "Following file", "↑↓ Error", "GET /checkout")
            t.expect("Read-only attachment", "Esc Close help", key=b"a?")
            t.expect("↑↓ Error", "Space Freeze", key=b"\x1b")
            review(t, "GET /checkout", "↑↓ Error", lambda: append(root / "api.log", "INFO next"))
            t.resize(80, 24)
            t.expect("2s averages", "GET /checkout", "↑↓ Error")
            manage(port, "", {"name": "worker.log", "path": str(root / "worker.log")})
            append(root / "worker.log", "INFO working")
            t.expect("› api.log", "worker.log", "↑↓ Focus")
            result(root, trace, 1, 1)
            result(root, trace, 1, 1)
            t.expect("Codex", "1 failed")
            event(root, 13, "A", "failed")
            event(root, 25, "B", "ready")
            t.expect("api.log", "worker.log", "Codex", "docs MCP", "Unresolved", "1 failed")
            first = snapshot(port)
            assert [r["label"] for r in first["rows"]] == ["api.log", "worker.log", "Codex", "docs MCP"]
            assert first["rows"][2]["measure"]["Calls"]["calls"] == 1
            for scope, expected in [("tools", ["Codex"]), ("tools,codex", ["Codex", "docs MCP"])]:
                data = request(port, "/api/monitor/snapshot", headers={
                    "X-Tell-Tail-Monitor": "1", "X-Tell-Tail-Agents": scope})
                assert [r["label"] for r in json.loads(data)["rows"]] == expected
                assert b"checkout" not in data and b"PRIVATE" not in data
            assert len(snapshot(port)["rows"]) == 4
            t.expect("› Codex", "Exit 1", "Host completed", key=b"\x1b[B\x1b[B")
            t.expect("FROZEN", "Recent evidence", "Exit 1", key=b"\r")
            t.resize(48, 14)
            t.expect("Host Completed", "Process exit 1", "Esc Back")
            t.resize(80, 24)
            t.expect("Recent evidence", "FROZEN")
            end = t.expect("Publication", "Host Completed", "Process exit 1", "Space Live",
                           key=b"\x1b[F", absent=["↑↓ 1–"])
            t.expect("Read-only attachment", "Esc Close help", key=b"?")
            t.expect(end, key=b"\x1b")
            event(root, 31, "A", "ready")
            t.expect("FROZEN", "Unresolved", key=b"\x1b")
            t.expect("Recovered", "LIVE", key=b" ")
            t.expect("18s", "› docs MCP", key=b"\x1b[B")
            t.expect("Recovered after 18s", key=b"\r")
            t.expect("Other run", "no recovery evidence", key=b"\x1b[D")
            t.resize(48, 14)
            t.expect("Other run", "2/3", "FROZEN")
            t.quit()
        assert child.poll() is None
        with Pane(root, "--attach", str(port)) as t:
            t.expect("api.log", "Recovered", "1 failed")
            second = snapshot(port)
            assert [r["revision"] for r in first["rows"]] == [r["revision"] for r in second["rows"]]
            t.expect("FROZEN", "GET /checkout", key=b"\r")
            t.resize(80, 24)
            t.expect("FROZEN", "Recent evidence", "GET /checkout")
            manage(port, "/1", {"action": "pause"})
            t.expect("Paused", "FROZEN")
            manage(port, "/1", {"action": "resume"})
            append(root / "api.log", "ERROR replacement")
            original = second["rows"][0]
            deadline = time.monotonic() + 5
            while True:
                restarted = snapshot(port)["rows"][0]
                if restarted["revision"] != original["revision"] and restarted["notes"]:
                    break
                assert time.monotonic() < deadline, "Expected a new reader with a fresh error"
                t.drain(.05)
            assert restarted["notes"][0]["id"] == original["notes"][0]["id"]
            assert "replacement" in restarted["notes"][0]["title"]
            t.expect("Restarted", "FROZEN", "GET /checkout", absent=["replacement"])
            child.terminate()
            child.wait(timeout=4)
            t.expect("Disconnected", "FROZEN", "GET /checkout", absent=["replacement"])
            t.quit()
        print("Two attachments, single ownership, typed outcomes, scoped recovery, restart and disconnect passed")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        exercise(Path(tmp))
