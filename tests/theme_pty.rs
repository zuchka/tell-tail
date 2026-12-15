//! Real-PTY end-to-end tests for TUI OSC 11 + DA1 auto-detection, `--theme` / `TT_THEME`,
//! live `t` theme cycling, and `NO_COLOR` precedence against the compiled `tt` binary.

#[cfg(unix)]
#[test]
fn real_pty_auto_detection_presets_live_cycle_and_no_color() {
    use std::process::Command;

    let bin = env!("CARGO_BIN_EXE_tt");

    // Verify invalid TT_THEME fails fast before entering alt-screen
    let invalid = Command::new(bin)
        .args(["demo"])
        .env("TT_THEME", "not-a-real-theme")
        .output()
        .expect("spawn tt demo with invalid TT_THEME");
    assert!(!invalid.status.success());
    let stderr = String::from_utf8_lossy(&invalid.stderr);
    assert!(
        stderr.contains("invalid TT_THEME='not-a-real-theme'"),
        "expected helpful TT_THEME error, got: {stderr}"
    );

    // Drive the compiled `tt` binary inside a real Unix PTY (`openpty` + `TIOCSCTTY`),
    // catching OS-specific TTY bugs such as Darwin `poll(2)` returning `POLLNVAL` on `/dev/tty`.
    let py = r#"
import os, pty, select, subprocess, sys, time, termios, fcntl, struct

BIN = sys.argv[1]

def run_pty_case(name, args, env_extra, reply_delay_ms, reply_bytes, send_keys=b"q"):
    master, slave = pty.openpty()
    fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", 28, 100, 0, 0))
    env = os.environ.copy()
    for k in ("NO_COLOR", "TT_THEME", "COLORFGBG"):
        env.pop(k, None)
    env["TERM"] = "xterm-256color"
    env.update(env_extra)

    def child_setup():
        os.setsid()
        fcntl.ioctl(slave, termios.TIOCSCTTY, 0)

    t0 = time.monotonic()
    proc = subprocess.Popen(
        [BIN] + args,
        stdin=slave, stdout=slave, stderr=slave,
        env=env, preexec_fn=child_setup, close_fds=True,
    )
    os.close(slave)

    buf = b""
    responded = False
    keys_sent = False
    deadline = time.monotonic() + 3.0
    while time.monotonic() < deadline:
        r, _, _ = select.select([master], [], [], 0.005)
        if r:
            try:
                chunk = os.read(master, 8192)
            except OSError:
                break
            if not chunk:
                break
            buf += chunk
            if not responded and b"\x1b]11;?" in buf:
                responded = True
                if reply_delay_ms > 0:
                    time.sleep(reply_delay_ms / 1000.0)
                if reply_bytes:
                    os.write(master, reply_bytes)
        if not keys_sent and (time.monotonic() - t0) >= 0.45:
            keys_sent = True
            for ch in send_keys:
                try:
                    os.write(master, bytes([ch]))
                except OSError:
                    pass
                time.sleep(0.05)
        if proc.poll() is not None:
            break

    if proc.poll() is None:
        proc.kill()
        proc.wait()
    os.close(master)
    if proc.returncode != 0:
        raise AssertionError(f"{name}: expected exit 0, got {proc.returncode} (leaked OSC bytes?)")
    return buf

# 1. Light terminal OSC 11 + DA1 -> Alabaster #F7F6F2 + Warm Sage-Stone rail #ECEEE8
out = run_pty_case("auto light", ["demo"], {}, 1, b"\x1b]11;rgb:ffff/ffff/ffff\x1b\\\x1b[?62;22c")
assert b"\x1b]11;?" in out and b"48;2;247;246;242" in out and b"48;2;236;238;232" in out

# 2. 65ms delayed SSH light reply -> still detected cleanly without leaking `/` into Search
out = run_pty_case("auto light ssh", ["demo"], {}, 65, b"\x1b]11;rgb:fdfd/f6f6/e3e3\x07\x1b[?62;22c")
assert b"48;2;247;246;242" in out

# 3. Dark terminal OSC 11 + DA1 -> Ding Dark rail #121713, no Alabaster
out = run_pty_case("auto dark", ["demo"], {}, 1, b"\x1b]11;rgb:1717/1c1c/1919\x07\x1b[?62;22c")
assert b"48;2;18;23;19" in out and b"48;2;247;246;242" not in out

# 4. DA1-only (older tmux without OSC 11 passthrough) -> dark fallback
out = run_pty_case("auto da1-only", ["demo"], {}, 1, b"\x1b[?62;c")
assert b"48;2;18;23;19" in out

# 5. Silent PTY + COLORFGBG=0;15 -> light fallback
out = run_pty_case("auto colorfgbg", ["demo"], {"COLORFGBG": "0;15"}, 0, b"")
assert b"48;2;247;246;242" in out

# 6. Explicit --theme catppuccin -> Mocha Base #1E1E2E + Mauve #CBA6F7, zero OSC 11 probe
out = run_pty_case("catppuccin", ["demo", "--theme", "catppuccin"], {}, 0, b"")
assert b"\x1b]11;?" not in out and b"48;2;30;30;46" in out and b"203;166;247" in out

# 7. Live `t` cycle dark -> light -> catppuccin
out = run_pty_case("live cycle", ["demo", "--theme", "dark"], {}, 0, b"", send_keys=b"ttq")
assert b"48;2;18;23;19" in out and b"48;2;247;246;242" in out and b"48;2;30;30;46" in out

# 8. NO_COLOR=1 disables all RGB; NO_COLOR="" preserves color per no-color.org
out = run_pty_case("no_color=1", ["demo", "--theme", "light"], {"NO_COLOR": "1"}, 0, b"")
assert b"38;2;" not in out and b"48;2;" not in out
out = run_pty_case("no_color=empty", ["demo", "--theme", "light"], {"NO_COLOR": ""}, 0, b"")
assert b"48;2;247;246;242" in out
"#;

    let out = Command::new("python3")
        .args(["-c", py, bin])
        .output()
        .expect("run python3 PTY harness");
    assert!(
        out.status.success(),
        "real PTY test failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}
