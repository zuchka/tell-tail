#!/usr/bin/env python3
"""Verify Tell-Tail links zero TLS, outbound HTTP client, or telemetry crates."""
from __future__ import annotations

import argparse
import pathlib
import sys
import tomllib

FORBIDDEN_CRATES = frozenset({
    # TLS stacks & cert stores
    "rustls",
    "rustls-webpki",
    "webpki-roots",
    "rustls-native-certs",
    "tokio-rustls",
    "hyper-rustls",
    "native-tls",
    "tokio-native-tls",
    "hyper-tls",
    "openssl",
    "openssl-sys",
    "boring",
    "boring-sys",
    "security-framework",
    "security-framework-sys",
    "schannel",
    # Outbound HTTP clients
    "reqwest",
    "ureq",
    "isahc",
    "surf",
    "awc",
    "curl",
    "curl-sys",
    "attohttpc",
    "minreq",
    "nyquest",
    # Telemetry / analytics SDKs
    "sentry",
    "sentry-core",
    "posthog-rs",
    "opentelemetry-otlp",
    "segment",
    "mixpanel",
})


def find_violations(cargo_toml: pathlib.Path, cargo_lock: pathlib.Path) -> list[str]:
    violations: list[str] = []

    lock = tomllib.loads(cargo_lock.read_text(encoding="utf-8"))
    packages = {pkg["name"] for pkg in lock.get("package", [])}
    found = sorted(packages & FORBIDDEN_CRATES)
    for crate in found:
        violations.append(f"Cargo.lock includes forbidden TLS/HTTP-client/telemetry crate: {crate}")

    manifest = tomllib.loads(cargo_toml.read_text(encoding="utf-8"))
    for section in ("dependencies", "dev-dependencies", "build-dependencies"):
        deps = manifest.get(section, {})
        for dep_name, spec in deps.items():
            if dep_name in FORBIDDEN_CRATES:
                violations.append(f"Cargo.toml [{section}] declares forbidden crate: {dep_name}")
            if dep_name in ("hyper", "hyper-util") and isinstance(spec, dict):
                features = set(spec.get("features", []))
                if "client" in features or "client-legacy" in features:
                    violations.append(
                        f"Cargo.toml [{section}] enables client feature on {dep_name}: {sorted(features)}"
                    )

    return violations


def main() -> int:
    root = pathlib.Path(__file__).resolve().parents[1]
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cargo-toml", type=pathlib.Path, default=root / "Cargo.toml")
    parser.add_argument("--cargo-lock", type=pathlib.Path, default=root / "Cargo.lock")
    args = parser.parse_args()

    violations = find_violations(args.cargo_toml, args.cargo_lock)
    if violations:
        for item in violations:
            print(f"FAIL: {item}", file=sys.stderr)
        return 1

    lock = tomllib.loads(args.cargo_lock.read_text(encoding="utf-8"))
    total = len({pkg["name"] for pkg in lock.get("package", [])})
    print(f"OK: verified {total} crates in Cargo.lock — zero TLS, outbound HTTP client, or telemetry crates.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
