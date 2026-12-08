"""Run the installed observer against synthetic input and a real isolated receiver."""

import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

from check_agent_clients import calls, env
from check_attached_terminal import BINARY, collector


def exercise(root):
    binary = root / "copied observer"
    shutil.copy2(BINARY, binary)
    with collector(root, False) as (child, port, trace):
        grants = root / "key.agents"
        grants.mkdir(mode=0o700)
        (root / "trace.agents").symlink_to(grants)

        def enable(agent):
            grant = grants / f"{agent}.grant"
            grant.write_text(
                json.dumps(
                    dict(
                        agent=agent,
                        port=trace,
                        token=os.urandom(32).hex(),
                        inspect=True,
                    )
                )
            )
            grant.chmod(0o600)

        def invoke(raw, agent="cursor_editor", **extra):
            proc = subprocess.run(
                [binary, f"--internal-observe-{agent}"],
                input=raw,
                capture_output=True,
                timeout=3,
                cwd=root,
                env={**env(root), **extra},
            )
            assert (proc.returncode, proc.stdout, proc.stderr) == (0, b"", b"")

        enable("cursor_editor")
        event = dict(
            hook_event_name="postToolUseFailure",
            tool_name="Shell",
            tool_use_id="PRIVATE_ID",
            conversation_id="PRIVATE_SESSION",
            duration=120,
            failure_type="timeout",
            workspace_roots=[str(root)],
            tool_input=dict(command="echo PRIVATE"),
        )
        body = json.dumps(event).encode()
        for raw in [b"{", b"x" * 262145, body, body]:
            invoke(raw)
        page = calls(port, 1)
        assert len(page["calls"]) == 1
        call = page["calls"][0]
        assert call["duration_ms"] == 120 and call["status"] == "failed"
        assert call["origin"]["agent"] == "cursor_editor"
        child.terminate()
        child.wait(timeout=4)
        invoke(body)


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="passive hooks ") as folder:
        exercise(Path(folder))
    print("Passive hook fixtures passed")
