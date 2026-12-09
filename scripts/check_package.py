#!/usr/bin/env python3
"""Verify the Cargo source package and install tt cleanly in a temporary directory."""
import argparse
import hashlib
import http.client
import json
import os
import pathlib
import selectors
import shutil
import signal
import subprocess
import tarfile
import tempfile
import time
import tomllib
import urllib.parse


def check_web_install(binary, directory):
    """Exercise authenticated ephemeral --web output from the installed tt binary."""
    env = {
        **os.environ,
        'TT_DATA_DIR': str(directory / 'tt-data'),
        'TT_SOCKET': str(directory / 'tt.sock'),
    }
    child = subprocess.Popen(
        [str(binary), 'demo', '--web'],
        cwd=directory,
        env=env,
        stdin=subprocess.DEVNULL,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
    )
    try:
        output = bytearray()
        deadline = time.monotonic() + 5
        url = None
        with selectors.DefaultSelector() as selector:
            selector.register(child.stdout, selectors.EVENT_READ)
            while url is None:
                assert time.monotonic() < deadline, f'installed web server did not print launch URL: {output!r}'
                if selector.select(0.1):
                    part = os.read(child.stdout.fileno(), 4096)
                    assert part, f'installed server exited early: {output!r}'
                    output.extend(part)
                    for word in output.decode(errors='replace').split():
                        if word.startswith('http://127.0.0.1:') and '/auth?t=' in word:
                            url = word
                            break
        loc = urllib.parse.urlsplit(url)
        assert loc.hostname == '127.0.0.1' and loc.port

        # 1. Unauthenticated /api/query must fail closed (401)
        conn = http.client.HTTPConnection(loc.hostname, loc.port, timeout=2)
        try:
            conn.request('GET', '/api/query')
            resp = conn.getresponse()
            assert resp.status == 401, f'expected 401 unauthenticated, got {resp.status}'
            resp.read()
        finally:
            conn.close()

        # 2. Redeem one-time /auth?t=... -> 200 OK + HttpOnly SameSite=Strict cookie
        conn = http.client.HTTPConnection(loc.hostname, loc.port, timeout=2)
        try:
            conn.request('GET', f'{loc.path}?{loc.query}')
            resp = conn.getresponse()
            assert resp.status == 200, f'expected 200 on /auth, got {resp.status}'
            set_cookie = resp.getheader('Set-Cookie') or ''
            assert 'tt_session=' in set_cookie and 'HttpOnly' in set_cookie and 'SameSite=Strict' in set_cookie
            cookie = set_cookie.split(';', 1)[0]
            resp.read()
        finally:
            conn.close()

        # 3. Verify authenticated API & embedded static assets (including brand SVGs)
        checks = [
            ('/', 'text/html', b'src="/app.mjs"'),
            ('/app.mjs', 'text/javascript', b'EventSource'),
            ('/style.css', 'text/css', b'--canvas'),
            ('/logo.svg', 'image/svg+xml', b'<svg'),
            ('/favicon.svg', 'image/svg+xml', b'<svg'),
            ('/api/query', 'application/json', b'"schema_version":1'),
        ]
        for path, mime, marker in checks:
            conn = http.client.HTTPConnection(loc.hostname, loc.port, timeout=2)
            try:
                conn.request('GET', path, headers={'Cookie': cookie})
                resp = conn.getresponse()
                assert resp.status == 200, f'{path} returned {resp.status}'
                assert (resp.getheader('Content-Type') or '').startswith(mime), path
                assert resp.getheader('Cache-Control') == 'no-store', path
                assert "script-src 'self'" in (resp.getheader('Content-Security-Policy') or ''), path
                body = resp.read()
                assert marker in body, f'{path} missing {marker!r}'
            finally:
                conn.close()

        child.send_signal(signal.SIGINT)
        child.wait(timeout=3)
    finally:
        if child.poll() is None:
            child.kill()
            child.wait()
        child.stdout.close()
        child.stderr.close()


ROOT = pathlib.Path(__file__).resolve().parents[1]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--allow-dirty', action='store_true', help='local development only; recorded in the result')
    args = parser.parse_args()
    manifest = tomllib.loads((ROOT / 'Cargo.toml').read_text())['package']
    package_name = f"{manifest['name']}-{manifest['version']}"
    command = ['cargo', 'publish', '--dry-run', '--locked']
    if args.allow_dirty:
        command.append('--allow-dirty')
    subprocess.run(command, cwd=ROOT, check=True)
    metadata = json.loads(subprocess.check_output(['cargo', 'metadata', '--no-deps', '--format-version', '1'], cwd=ROOT))
    archive = pathlib.Path(metadata['target_directory']) / 'package' / (package_name + '.crate')
    with tempfile.TemporaryDirectory(prefix='tell-tail-package-') as directory:
        directory = pathlib.Path(directory)
        with tarfile.open(archive) as tar:
            names = tar.getnames()
            assert all(name.startswith(package_name + '/') and '..' not in pathlib.PurePosixPath(name).parts
                       for name in names), 'unexpected archive paths'
            assert all(member.isfile() or member.isdir() for member in tar.getmembers()), 'unexpected archive links'
            assert not any('/work/' in name or '/site/' in name or '__pycache__' in name for name in names)
            assert package_name + '/LICENSE' in names
            assert package_name + '/Cargo.lock' in names
            assert package_name + '/src/web/mod.rs' in names
            for asset in ['index.html', 'style.css', 'app.mjs', 'logo.svg', 'favicon.svg']:
                assert package_name + '/web/' + asset in names, f'missing web/{asset}'
            for member in tar.getmembers():
                destination = directory / member.name
                if member.isdir():
                    destination.mkdir(parents=True, exist_ok=True)
                else:
                    destination.parent.mkdir(parents=True, exist_ok=True)
                    with tar.extractfile(member) as source_file, destination.open('wb') as output_file:
                        shutil.copyfileobj(source_file, output_file)
                    destination.chmod(member.mode & 0o777)
        source = directory / package_name
        install = directory / 'installed'
        subprocess.run(['cargo', 'install', '--path', str(source), '--root', str(install), '--locked', '--offline'],
                       cwd=source, check=True,
                       env={**os.environ, 'CARGO_TARGET_DIR': str(directory / 'build')})
        binary = install / 'bin/tt'
        assert subprocess.check_output([str(binary), '--version'], text=True).strip() == f"tt {manifest['version']}"
        output = subprocess.check_output(
            [str(binary), 'tail', '-', '--json', '--ephemeral'],
            cwd=directory,
            input=b'INFO first\nWARN second\nERROR third\n',
            timeout=5,
        )
        events = [json.loads(line) for line in output.splitlines() if line.strip()]
        assert len(events) == 3 and events[1]['verdict'] == 'warn' and events[2]['verdict'] == 'failed'
        check_web_install(binary, directory)
    print(json.dumps({'package': package_name, 'files': len(names), 'bytes': archive.stat().st_size,
                      'sha256': hashlib.sha256(archive.read_bytes()).hexdigest(),
                      'allow_dirty': args.allow_dirty, 'publish_dry_run': 'passed',
                      'clean_install_smoke': 'passed', 'offline_install': True,
                      'installed_web_smoke': 'passed'}))


if __name__ == '__main__':
    main()
