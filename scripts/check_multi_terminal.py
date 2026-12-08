#!/usr/bin/env python3
"""Exercise visible 48 × 14 frames with real followers and a controlling terminal."""
import fcntl
import os
from pathlib import Path
import pty
import select
import signal
import struct
import subprocess
import tempfile
import termios
import time

import pyte

BINARY = Path(os.environ.get("TELL_TAIL_TEST_BINARY", Path(__file__).resolve().parents[1] / "target/debug/tell-tail")).resolve()


class Pane:
    def __init__(self, cwd, *args, color=True):
        self.master, self.slave = pty.openpty()
        self.screen = pyte.Screen(48, 14)
        self.stream = pyte.ByteStream(self.screen)
        self.raw = bytearray()
        self.resize(48, 14)

        def setup():
            os.setsid()
            fcntl.ioctl(self.slave, termios.TIOCSCTTY, 0)

        self.proc = subprocess.Popen([BINARY, *args], cwd=cwd, stdin=subprocess.PIPE,
                                     stdout=self.slave, stderr=self.slave, preexec_fn=setup,
                                     env={**os.environ, "HOME": str(cwd), "TERM": "xterm-256color",
                                          "NO_COLOR": "" if color else "1"})

    def resize(self, width, height):
        self.screen.resize(lines=height, columns=width)
        fcntl.ioctl(self.slave, termios.TIOCSWINSZ, struct.pack("HHHH", height, width, 0, 0))
        if hasattr(self, "proc"):
            os.kill(self.proc.pid, signal.SIGWINCH)

    def drain(self, seconds):
        deadline = time.monotonic() + seconds
        while time.monotonic() < deadline:
            if select.select([self.master], [], [], .02)[0]:
                try:
                    data = os.read(self.master, 65536)
                except OSError:
                    break
                if not data:
                    break
                self.raw.extend(data)
                self.stream.feed(data)

    def expect(self, *parts, key=None, absent=()):
        if key:
            os.write(self.master, key)
        deadline = time.monotonic() + 5
        while True:
            text = "\n".join(self.screen.display)
            if all(p in text for p in parts) and not any(p in text for p in absent):
                return text
            assert self.proc.poll() is None and time.monotonic() < deadline, (parts, text)
            self.drain(.03)

    def quit(self, eof=False):
        if eof:
            self.proc.stdin.close()
        else:
            os.write(self.master, b"q")
        deadline = time.monotonic() + 3
        while self.proc.poll() is None and time.monotonic() < deadline:
            self.drain(.04)
        self.drain(.08)
        assert self.proc.poll() == 0 and b"\x1b[?1049l" in self.raw, self.raw[-500:]

    def __enter__(self):
        return self

    def __exit__(self, *args):
        if self.proc.poll() is None:
            self.proc.kill()
            self.proc.wait()
        self.proc.stdin.close()
        os.close(self.master)
        os.close(self.slave)


def append(path, line):
    with path.open("a") as f:
        print(line, file=f)


def files(root):
    paths = [root / name for name in ("api.log", "worker.log", "cache.log", "auth.log", "queue.log")]
    for p in paths:
        p.touch()
    with Pane(root, "api.log") as t:
        t.expect("Following file", "↑↓ Error")
        t.expect("Add file", key=b"a")
        t.expect("already monitored", key=b"api.log\r")
        t.expect("› worker.log", "↑↓ Focus", key=b"aworker.log\r")
        for p in paths[2:]:
            t.expect("› " + p.name, key=b"a" + p.name.encode() + b"\r")
        t.expect("5/5", "› queue.log", absent=["api.log"])
        t.expect("› api.log", "1/5", key=b"\x1b[H")
        for p in paths:
            append(p, "ERROR " + p.stem + " timeout")
        t.expect("ERROR api timeout", "1 error")
        assert t.screen.display[10].startswith("─" * 16 + " 2s per mark ")
        assert t.screen.display[13] == "↑↓ Focus   Enter Inspect            Space Freeze"
        t.expect("› worker.log", "LIVE", "ERROR worker timeout", key=b"\x1b[B")
        frozen = t.expect("FROZEN", "ERROR #1", "worker timeout", key=b"\r")
        append(paths[0], "INFO request")
        append(paths[1], "FATAL new event")
        t.drain(.4)
        assert "\n".join(t.screen.display) == frozen
        t.resize(47, 13)
        t.expect("Resize to 48")
        t.resize(48, 14)
        assert t.expect("ERROR #1", "Esc Back") == frozen
        t.expect("FROZEN", "› worker.log", key=b"\x1b", absent=["new event"])
        t.expect("LIVE", "› worker.log", "new event", key=b" ")
        t.expect("Paused", key=b"p")
        t.expect("Following", key=b"p", absent=["Paused"])
        t.expect("› worker-2", key=b"rworker-2\r")
        for n in ("cache.log", "auth.log", "queue.log"):
            t.expect("› " + n, key=b"d")
        t.expect("↑↓ Error", "api timeout", key=b"d")
        t.quit()
        assert b"final source=api.log" in t.raw and b"records=2 " in t.raw
    with Pane(root, "-", "--add-source", "worker.log", color=False) as t:
        t.expect("› stdin", "worker.log", "Following")
        t.proc.stdin.write(b"ERROR first\n")
        t.proc.stdin.flush()
        t.expect("ERROR first")
        t.expect("FROZEN", "ERROR #1", key=b"\r")
        assert all(c.fg == c.bg == "default" for row in t.screen.buffer.values() for c in row.values())
        t.quit(eof=True)
        assert b"final source=stdin" in t.raw and b"records=1 " in t.raw
    print("File and stdin: 1 → 2 → 4 → 5 → 1, focus, Inspect, resize, pause, rename, EOF and quit passed")


def agents(root):
    for mode in ("ai", "mcp"):
        with Pane(root, mode, "--demo", "--output=tui", "--add-source=api.log",
                  "--add-source=worker.log") as t:
            t.expect("DEMO", "api.log", "worker.log", "demo-calend")
            if mode == "ai":
                t.expect("4 calls", "1 failed")
                t.expect("› Codex", key=b"\x1b[B\x1b[B")
                t.expect("Host ", "FROZEN", key=b"\r")
                t.expect("› Codex", "LIVE", key=b" ")
            else:
                t.expect("› demo-calend", key=b"\x1b[B\x1b[B")
                t.expect("FROZEN", "Client ", key=b"\r")
            t.quit()
    print("AI and MCP: synthetic collectors with two real files passed")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        files(Path(tmp))
        agents(Path(tmp))
