#!/usr/bin/env python3
"""Project setup and resume in a real terminal with a disposable home."""
from pathlib import Path
import os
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


if __name__ == "__main__":
    for check in (project, empty):
        with tempfile.TemporaryDirectory() as tmp:
            os.environ["XDG_CONFIG_HOME"] = str(Path(tmp) / ".config")
            check(Path(tmp))
            print(f"{check.__name__} passed")
