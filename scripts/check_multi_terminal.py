#!/usr/bin/env python3
"""Exercise compact and standard frames with real followers and a controlling terminal."""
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
    def __init__(self, cwd, *args, color=True, home=None):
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
                                     env={**os.environ, "HOME": str(home or cwd), "TERM": "xterm-256color",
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

    def expect(self, *parts, key=None, absent=(), timeout=5):
        if key:
            os.write(self.master, key)
        deadline = time.monotonic() + timeout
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
        self.proc.stdin.close()
        # Release the PTY before waiting. A failed resize check may leave
        # output queued while the child is restoring its terminal.
        os.close(self.master)
        os.close(self.slave)
        self.proc.wait(timeout=4)


def append(path, line):
    with path.open("a") as f:
        print(line, file=f)


def review(t, evidence, watch, during_review):
    """Replay the same keys against the file and source-list navigation paths."""
    pinned = t.expect("FROZEN", "ERROR #1", evidence, "Esc Back", "Space Live", key=b"\r")
    during_review()
    t.resize(80, 24)
    t.expect("FROZEN", "Recent evidence", evidence, "Space Live")
    t.resize(48, 14)
    t.expect(pinned)
    bottom = t.expect("Esc Back", "Space Live", key=b"\x1b[F", absent=["Received ", "↑↓ 1–"])
    t.expect("Esc Close help", key=b"?")
    t.expect(bottom, key=b"\x1b")
    t.expect(pinned, key=b"\x1b[H")
    t.expect("FROZEN", watch, "Enter Inspect", key=b"\x1b", absent=["burst"])
    t.expect("LIVE", watch, "Space Freeze", key=b" ")


def handoff(root, source):
    primary, worker = root / source, root / "peer.log"
    if source != "-":
        primary.touch()
    worker.touch()
    with Pane(root, source, color=source != "-") as t:
        def feed(line):
            if source == "-":
                t.proc.stdin.write((line + "\n").encode())
                t.proc.stdin.flush()
            else:
                append(primary, line)

        t.expect("↑↓ Error", "Space Freeze")
        feed("ERROR original\nFATAL second")
        t.expect("FATAL second", "ERROR original")
        os.write(t.master, b"\x1b[B")
        review(t, "original", "↑↓ Error", lambda: feed("INFO third"))
        t.expect("› peer.log", "↑↓ Focus", key=b"apeer.log\r")
        append(worker, "ERROR worker")
        t.expect("ERROR worker")

        def burst():
            feed("ERROR primary burst\nINFO fifth")
            append(worker, "FATAL worker burst")

        review(t, "worker", "› peer.log", burst)
        t.expect("worker burst")
        t.resize(80, 24)
        t.expect("Fatal only", "worker burst", key=b"f")
        t.expect("↑↓ Error", "primary burst", "ERROR original", key=b"d", absent=["peer.log"])
        t.expect("Select an added file first", key=b"r", absent=["Rename"])
        t.expect("› peer.log", key=b"apeer.log\r")
        append(worker, "ERROR fresh reader")
        t.expect("fresh reader", absent=["Fatal only"])
        t.expect("↑↓ Error", key=b"d")
        t.resize(48, 14)
        t.expect("2s / mark", "↑↓ Error")
        t.expect("ERROR #1", "ERROR original", "3/3", key=b"\r")
        t.quit()
        assert b"records=5 " in t.raw, t.raw[-500:]


def files(root):
    paths = [root / name for name in ("api.log", "worker.log", "cache.log", "auth.log", "queue.log")]
    for p in paths:
        p.touch()
    with Pane(root, "api.log") as t:
        t.expect("Following file", "↑↓ Error")
        t.expect("Add file", key=b"a")
        t.expect("already monitored", key=b"api.log\r")
        t.expect("› worker.log", "↑↓ Focus", key=b"aworker.log\r")
        t.resize(80, 24)
        t.expect("› worker.log", "Last receipt", "Observation")
        assert t.screen.display[13].startswith("  worker.log")
        t.expect("Rename", key=b"r")
        assert t.screen.display[-1].startswith("Rename")
        t.expect("Space Freeze", key=b"\x1b")
        for p in paths[2:]:
            t.expect("› " + p.name, key=b"a" + p.name.encode() + b"\r")
        t.expect("5/5", "› queue.log", absent=["api.log"])
        for width, height in [(120, 40), (80, 24), (80, 23), (79, 24), (79, 23),
                              (60, 18), (59, 17), (48, 14)]:
            t.resize(width, height)
            standard = width >= 80 and height >= 24
            deadline = time.monotonic() + 4
            while True:
                rows = t.screen.display
                if (rows[-1].endswith("Space Freeze")
                        and ("Observation" in rows[-8] if standard else "2s per mark" in rows[-4])
                        and any(row.startswith("› queue.log") for row in rows)):
                    break
                assert time.monotonic() < deadline, (width, height, rows)
                t.drain(.03)
            if height == 40:
                assert "api.log" in t.screen.display[3]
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
        t.resize(80, 24)
        wide = t.expect("FROZEN", "Recent evidence", "worker timeout", absent=["new event"])
        t.expect("Publication", "Backlog", key=b"\x1b[F")
        assert t.expect("Recent evidence", key=b"\x1b[H") == wide
        t.expect("Close help", key=b"?")
        assert t.screen.display[-1].strip() == "Esc Close help"
        t.expect("Recent evidence", key=b"\x1b")
        t.resize(47, 13)
        t.expect("Resize to 48")
        t.resize(48, 14)
        assert t.expect("ERROR #1", "Esc Back") == frozen
        t.expect("FROZEN", "› worker.log", key=b"\x1b", absent=["new event"])
        t.expect("LIVE", "› worker.log", "new event", key=b" ")
        t.resize(80, 24)
        t.expect("Fatal only", "new event", "FATAL", key=b"f", absent=["worker timeout"])
        t.expect("worker timeout", key=b"f")
        t.expect("Paused", key=b"p")
        t.expect("Following", key=b"p", absent=["Paused"])
        t.expect("› worker-2", key=b"rworker-2\r")
        for n in ("cache.log", "auth.log", "queue.log"):
            t.expect("› " + n, key=b"d")
        t.expect("↑↓ Error", "api timeout", "2s averages", key=b"d")
        t.quit()
        assert b"final source=api.log" in t.raw and b"records=2 " in t.raw
    with Pane(root, "-", "--add-source", "worker.log", color=False) as t:
        t.expect("› stdin", "worker.log", "Following")
        t.proc.stdin.write(b"ERROR first\n")
        t.proc.stdin.flush()
        t.expect("ERROR first")
        t.resize(80, 24)
        t.expect("first", "ERROR", "Last receipt", "↑↓ Focus")
        t.expect("FROZEN", "Recent evidence", "ERROR #1", key=b"\r")
        assert all(c.fg == c.bg == "default" for row in t.screen.buffer.values() for c in row.values())
        t.quit(eof=True)
        assert b"final source=stdin" in t.raw and b"records=1 " in t.raw
    print("File and stdin: 1 → 2 → 4 → 5 → 1, focus, Inspect, resize, pause, rename, EOF and quit passed")


def agents(root):
    for mode in ("ai", "mcp"):
        with Pane(root, mode, "--demo", "--output=tui", "--add-source=api.log",
                  "--add-source=worker.log") as t:
            compact = t.expect("DEMO", "api.log", "worker.log", "demo-calend")
            if mode == "ai":
                # The four visible slots must include the seeded call row,
                # even if the MCP worker published a server event first.
                assert compact.index("worker.log") < compact.index("Codex") < compact.index("demo-calend"), compact
            t.resize(80, 24)
            t.expect("DEMO", "Observation", "↑↓ Focus")
            if mode == "ai":
                t.expect("4 calls", "1 failed")
                t.expect("› Codex", key=b"\x1b[B\x1b[B")
                t.expect("Host ", "FROZEN", key=b"\r")
                t.expect("› Codex", "LIVE", key=b" ")
            else:
                t.expect("› demo-calend", key=b"\x1b[B\x1b[B")
                t.expect("FROZEN", "Recent evidence", key=b"\r")
                t.expect("Client ", key=b"\x1b[F")
            t.quit()
    print("AI and MCP: synthetic collectors with two real files passed")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        for source in ("primary.log", "-"):
            handoff(Path(tmp), source)
        print("File and stdin retained their selected record through 1 → 2 → 1 and new intake")
        files(Path(tmp))
        agents(Path(tmp))
