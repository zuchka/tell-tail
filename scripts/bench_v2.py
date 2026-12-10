#!/usr/bin/env python3
"""Reproducible Tell-Tail 0.8.0 benchmark suite (real binary, real scrubber, real SQLite FTS5)."""
import argparse
import hashlib
import json
import os
import pathlib
import platform
import resource
import signal
import sqlite3
import statistics
import subprocess
import tempfile
import time


def cpu_brand():
    if platform.system() == 'Darwin':
        try:
            return subprocess.check_output(['sysctl', '-n', 'machdep.cpu.brand_string'], text=True).strip()
        except Exception:
            pass
    return platform.processor() or platform.machine()


def make_mixed_payload(count):
    lines = []
    for i in range(count):
        m = i % 10
        if m == 0:
            lines.append(
                f'{{"ts":"2026-12-09T10:42:00Z","level":"error","route":"/checkout","status":504,'
                f'"req":"req-{i}","msg":"upstream timeout token=sk-proj-benchcanary0123456789abcdef"}}\n'
            )
        elif m == 1:
            lines.append(f'level=warn service=worker job={i} retry=2 msg="slow queue drain"\n')
        else:
            lines.append(f'2026-12-09T10:42:00Z INFO api request_id=r{i} method=GET path=/items/{i} status=200 latency=14ms\n')
    return ''.join(lines).encode('utf-8')


def count_open_fds(pid):
    try:
        out = subprocess.check_output(['lsof', '-p', str(pid)], text=True, stderr=subprocess.DEVNULL)
        rows = [
            line.split() for line in out.splitlines()[1:]
            if len(line.split()) >= 5 and line.split()[3][0].isdigit()
        ]
        by_type = {}
        for cols in rows:
            t = cols[4]
            by_type[t] = by_type.get(t, 0) + 1
        return len(rows), by_type
    except Exception:
        proc_fd = pathlib.Path(f'/proc/{pid}/fd')
        if proc_fd.exists():
            return len(list(proc_fd.iterdir())), {}
        return None, {}


def measure_idle_footprint(binary):
    with tempfile.TemporaryDirectory(prefix='tt-bench-idle-') as tmp:
        root = pathlib.Path(tmp)
        env = {
            **os.environ,
            'HOME': str(root / 'home'),
            'TT_DATA_DIR': str(root / 'data'),
            'TT_SOCKET': str(root / 'tt.sock'),
        }
        (root / 'home').mkdir()
        proc = subprocess.Popen(
            [str(binary), 'tail', '--ephemeral'],
            env=env,
            stdin=subprocess.DEVNULL,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
        try:
            time.sleep(1.5)
            rss_kib = int(subprocess.check_output(['ps', '-o', 'rss=', '-p', str(proc.pid)], text=True).strip())
            open_fds, fd_types = count_open_fds(proc.pid)
        finally:
            proc.send_signal(signal.SIGINT)
            try:
                proc.wait(timeout=3)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait()
        return {
            'rss_kib': rss_kib,
            'rss_mib': round(rss_kib / 1024.0, 2),
            'open_fds': open_fds,
            'fd_types': fd_types,
        }


def measure_populated_watch_footprint(binary):
    """Measure real `tt watch <proj> --web` RSS & FDs under stock macOS `ulimit -n 256`
    with 380 files populated across all 5 passive sources (Codex, Claude, Antigravity, Cursor, logs)."""
    with tempfile.TemporaryDirectory(prefix='tt-bench-populated-') as tmp:
        root = pathlib.Path(tmp)
        home = root / 'home'
        proj = root / 'proj'
        (proj / '.git').mkdir(parents=True)
        for i in range(40):
            (proj / f'svc-{i:02d}.log').write_text(f'2026-12-09T10:00:00Z INFO ok {i}\n')
        for i in range(120):
            p = home / '.codex' / 'sessions' / '2026' / '12' / f'r-{i:03d}.jsonl'
            p.parent.mkdir(parents=True, exist_ok=True)
            p.write_text('{"type":"session_meta","payload":{"id":"s"}}\n')
        for i in range(120):
            p = home / '.claude' / 'projects' / f'p-{i % 12}' / f's-{i:03d}.jsonl'
            p.parent.mkdir(parents=True, exist_ok=True)
            p.write_text('{"type":"user","sessionId":"c"}\n')
        for i in range(40):
            p = home / '.gemini' / 'antigravity' / 'brain' / f'conv-{i:02d}' / '.system_generated' / 'logs' / 'transcript_full.jsonl'
            p.parent.mkdir(parents=True, exist_ok=True)
            p.write_text('{"step_index":0,"type":"USER_INPUT","content":"hi"}\n')
        for i in range(60):
            p = home / '.cursor' / 'projects' / f'ws-{i % 10}' / 'agent-transcripts' / f't-{i:02d}.jsonl'
            p.parent.mkdir(parents=True, exist_ok=True)
            p.write_text('{"role":"user"}\n')
        vscdb = root / 'state.vscdb'
        conn = sqlite3.connect(str(vscdb))
        conn.execute('CREATE TABLE cursorDiskKV (key TEXT PRIMARY KEY, value TEXT)')
        conn.commit()
        conn.close()

        env = {
            **os.environ,
            'HOME': str(home),
            'TT_DATA_DIR': str(root / 'data'),
            'TT_SOCKET': str(root / 'tt.sock'),
            'CURSOR_STATE_DB': str(vscdb),
        }

        def set_nofile_256():
            soft, hard = resource.getrlimit(resource.RLIMIT_NOFILE)
            resource.setrlimit(resource.RLIMIT_NOFILE, (min(256, hard), hard))

        proc = subprocess.Popen(
            [str(binary), 'watch', str(proj), '--web'],
            env=env,
            stdin=subprocess.DEVNULL,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.PIPE,
            preexec_fn=set_nofile_256,
        )
        try:
            time.sleep(2.0)
            assert proc.poll() is None, 'tt watch exited unexpectedly under ulimit -n 256'
            rss_kib = int(subprocess.check_output(['ps', '-o', 'rss=', '-p', str(proc.pid)], text=True).strip())
            open_fds, fd_types = count_open_fds(proc.pid)
        finally:
            proc.send_signal(signal.SIGINT)
            try:
                _, stderr_bytes = proc.communicate(timeout=4)
            except subprocess.TimeoutExpired:
                proc.kill()
                _, stderr_bytes = proc.communicate()
        assert b'Too many open files' not in stderr_bytes
        return {
            'populated_files': 380,
            'rlimit_nofile': 256,
            'rss_kib': rss_kib,
            'rss_mib': round(rss_kib / 1024.0, 2),
            'open_fds': open_fds,
            'fd_types': fd_types,
        }


def measure_ingest_throughput(binary, lines_per_run=25_000, runs=3):
    """Measure real durable SQLite WAL + FTS5 ingestion (NOT --ephemeral :memory:)."""
    payload = make_mixed_payload(lines_per_run)
    payload_bytes = len(payload)
    rates = []
    mb_rates = []
    db_bytes_runs = []
    for _ in range(runs):
        with tempfile.TemporaryDirectory(prefix='tt-bench-ingest-') as tmp:
            root = pathlib.Path(tmp)
            env = {
                **os.environ,
                'HOME': str(root / 'home'),
                'TT_DATA_DIR': str(root / 'data'),
                'TT_SOCKET': str(root / 'tt.sock'),
            }
            (root / 'home').mkdir()
            t0 = time.perf_counter()
            res = subprocess.run(
                [str(binary), 'tail', '-', '--json'],
                input=payload,
                stdout=subprocess.DEVNULL,
                stderr=subprocess.PIPE,
                env=env,
                check=True,
            )
            dt = time.perf_counter() - t0
            assert res.returncode == 0
            db_path = root / 'data' / 'events.sqlite3'
            assert db_path.is_file() and db_path.stat().st_size > 0, 'durable WAL DB must exist'
            db_bytes_runs.append(db_path.stat().st_size)
            rates.append(lines_per_run / dt)
            mb_rates.append((payload_bytes / (1024 * 1024)) / dt)
    return {
        'mode': 'durable_sqlite_wal_fts5',
        'records_per_run': lines_per_run,
        'payload_bytes': payload_bytes,
        'runs': runs,
        'median_records_per_sec': round(statistics.median(rates)),
        'min_records_per_sec': round(min(rates)),
        'max_records_per_sec': round(max(rates)),
        'median_mib_per_sec': round(statistics.median(mb_rates), 2),
        'median_db_bytes': round(statistics.median(db_bytes_runs)),
    }


def measure_fts_query_latency(binary, total_events=10_000, runs=5):
    payload = make_mixed_payload(total_events)
    with tempfile.TemporaryDirectory(prefix='tt-bench-query-') as tmp:
        root = pathlib.Path(tmp)
        env = {
            **os.environ,
            'HOME': str(root / 'home'),
            'TT_DATA_DIR': str(root / 'data'),
            'TT_SOCKET': str(root / 'tt.sock'),
        }
        (root / 'home').mkdir()
        subprocess.run(
            [str(binary), 'tail', '-', '--json'],
            input=payload,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.PIPE,
            env=env,
            check=True,
        )
        db_bytes = (root / 'data' / 'events.sqlite3').stat().st_size
        latencies_ms = []
        matched = 0
        for _ in range(runs):
            t0 = time.perf_counter()
            out = subprocess.check_output(
                [str(binary), 'query', '--failed', '--text', 'upstream', '--limit', '50', '--json'],
                env=env,
            )
            dt_ms = (time.perf_counter() - t0) * 1000.0
            doc = json.loads(out)
            matched = doc['count']
            assert matched == 50
            # Verify canary secret was scrubbed before hitting SQLite!
            assert b'benchcanary' not in out
            latencies_ms.append(dt_ms)
        return {
            'archive_events': total_events,
            'db_bytes': db_bytes,
            'runs': runs,
            'matched_limit': matched,
            'median_ms': round(statistics.median(latencies_ms), 2),
            'min_ms': round(min(latencies_ms), 2),
            'max_ms': round(max(latencies_ms), 2),
        }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--binary', type=pathlib.Path, default=pathlib.Path('target/release/tt'))
    parser.add_argument('--report', type=pathlib.Path)
    args = parser.parse_args()
    binary = args.binary.resolve()
    version = subprocess.check_output([str(binary), '--version'], text=True).strip()
    binary_bytes = binary.stat().st_size
    binary_sha256 = hashlib.sha256(binary.read_bytes()).hexdigest()

    report = {
        'version': version,
        'binary_bytes': binary_bytes,
        'binary_mib': round(binary_bytes / (1024 * 1024), 2),
        'binary_sha256': binary_sha256,
        'platform': platform.platform(),
        'machine': platform.machine(),
        'cpu': cpu_brand(),
        'idle': measure_idle_footprint(binary),
        'populated_watch': measure_populated_watch_footprint(binary),
        'ingest_mixed_scrubbed_fts5': measure_ingest_throughput(binary),
        'query_fts5_10k': measure_fts_query_latency(binary),
    }
    encoded = json.dumps(report, indent=2) + '\n'
    if args.report:
        args.report.parent.mkdir(parents=True, exist_ok=True)
        args.report.write_text(encoded)
    print(encoded)


if __name__ == '__main__':
    main()
