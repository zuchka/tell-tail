#!/usr/bin/env python3
"""Unit tests for check_no_phone_home.py."""
from __future__ import annotations

import pathlib
import tempfile
import unittest

import check_no_phone_home


class CheckNoPhoneHomeTest(unittest.TestCase):
    def test_repo_passes(self) -> None:
        root = pathlib.Path(__file__).resolve().parents[1]
        violations = check_no_phone_home.find_violations(root / "Cargo.toml", root / "Cargo.lock")
        self.assertEqual(violations, [])

    def test_catches_forbidden_tls_and_http_crates_in_lockfile(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp)
            (root / "Cargo.toml").write_text(
                '[package]\nname = "demo"\nversion = "0.1.0"\n[dependencies]\n',
                encoding="utf-8",
            )
            (root / "Cargo.lock").write_text(
                '[[package]]\nname = "demo"\nversion = "0.1.0"\n'
                '[[package]]\nname = "rustls"\nversion = "0.23.0"\n'
                '[[package]]\nname = "reqwest"\nversion = "0.12.0"\n'
                '[[package]]\nname = "posthog-rs"\nversion = "0.3.0"\n',
                encoding="utf-8",
            )
            violations = check_no_phone_home.find_violations(root / "Cargo.toml", root / "Cargo.lock")
            self.assertEqual(len(violations), 3)
            joined = "\n".join(violations)
            self.assertIn("rustls", joined)
            self.assertIn("reqwest", joined)
            self.assertIn("posthog-rs", joined)

    def test_catches_hyper_client_feature(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp)
            (root / "Cargo.toml").write_text(
                '[package]\nname = "demo"\nversion = "0.1.0"\n'
                '[dependencies]\nhyper = { version = "1", features = ["http1", "client"] }\n',
                encoding="utf-8",
            )
            (root / "Cargo.lock").write_text(
                '[[package]]\nname = "demo"\nversion = "0.1.0"\n',
                encoding="utf-8",
            )
            violations = check_no_phone_home.find_violations(root / "Cargo.toml", root / "Cargo.lock")
            self.assertEqual(len(violations), 1)
            self.assertIn("hyper", violations[0])


if __name__ == "__main__":
    unittest.main()
