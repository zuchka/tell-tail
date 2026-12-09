#!/usr/bin/env python3
"""Reproducible Tell-Tail 0.8.0 benchmark suite (real binary, real scrubber, real SQLite FTS5)."""
import argparse
import hashlib
import json
import os
import pathlib
import platform
import signal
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
            open_fds = None
            try:
                out = subprocess.check_output(['lsof', '-p', str(proc.pid)], text=True, stderr=subprocess.DEVNULL)
                # Count numeric FD rows (REG, unix, KQUEUE, PIPE, etc.)
                open_fds = sum(
                    1 for line in out.splitlines()[1:]
                    if len(line.split()) >= 4 and line.split()[3][0].isdigit()
                )
            except Exception:
                proc_fd = pathlib.Path(f'/proc/{proc.pid}/fd')
                if proc_fd.exists():
                    open_fds = len(list(proc_fd.iterdir()))
        finally:
            proc.send_signal(signal.SIGINT)
            try:
                proc.wait(timeout=3)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait()
        return {'rss_kib': rss_kib, 'rss_mib': round(rss_kib / 1024.0, 2), 'open_fds': open_fds}


def measure_ingest_throughput(binary, lines_per_run=25_000, runs=3):
    payload = make_mixed_payload(lines_per_run)
    payload_bytes = len(payload)
    rates = []
    mb_rates = []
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
                [str(binary), 'tail', '-', '--ephemeral', '--json'],
                input=payload,
                stdout=subprocess.DEVNULL,
                stderr=subprocess.PIPE,
                env=env,
                check=True,
            )
            dt = time.perf_counter() - t0
            assert res.returncode == 0
            rates.append(lines_per_run / dt)
            mb_rates.append((payload_bytes / (1024 * 1024)) / dt)
    return {
        'records_per_run': lines_per_run,
        'payload_bytes': payload_bytes,
        'runs': runs,
        'median_records_per_sec': round(statistics.median(rates)),
        'min_records_per_sec': round(min(rates)),
        'max_records_per_sec': round(max(rates)),
        'median_mib_per_sec': round(statistics.median(mb_rates), 2),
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
