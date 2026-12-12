#!/usr/bin/env python3
"""Unit and integration tests for Tell-Tail's zero-telemetry metrics collector & dashboard."""
from __future__ import annotations

import datetime as dt
import json
import pathlib
import sys
import tempfile
import unittest
from unittest import mock

SCRIPT_DIR = pathlib.Path(__file__).resolve().parent
if str(SCRIPT_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPT_DIR))

import collect  # noqa: E402
import render  # noqa: E402


class MetricsCollectorTest(unittest.TestCase):
    def test_release_channel_split_and_clamping(self) -> None:
        normal = collect.normalize_release_entry({
            "tag_name": "v0.8.0",
            "published_at": "2026-12-09T19:51:00Z",
            "prerelease": False,
            "assets": [
                {"name": "tell-tail-0.8.0-aarch64-apple-darwin.tar.gz", "download_count": 100},
                {"name": "tell-tail-0.8.0-x86_64-unknown-linux-musl.tar.gz", "download_count": 40},
                {"name": "tell-tail-0.8.0-aarch64-unknown-linux-musl.tar.gz", "download_count": 10},
                {"name": "SHA256SUMS", "download_count": 65},
            ],
        })
        self.assertEqual(normal["tarballs_total"], 150)
        self.assertEqual(normal["install_sh_est"], 65)
        self.assertEqual(normal["homebrew_est"], 85)
        self.assertEqual(normal["darwin_arm64"], 100)
        self.assertEqual(normal["linux_x86_64"], 40)
        self.assertEqual(normal["linux_arm64"], 10)

        # Extra SHA256SUMS fetches must clamp cleanly (never produce negative Homebrew counts).
        clamped = collect.normalize_release_entry({
            "tag_name": "v0.8.1",
            "published_at": "2026-12-12T00:00:00Z",
            "assets": [
                {"name": "tell-tail-0.8.1-aarch64-apple-darwin.tar.gz", "download_count": 10},
                {"name": "SHA256SUMS", "download_count": 25},
            ],
        })
        self.assertEqual(clamped["install_sh_est"], 10)
        self.assertEqual(clamped["homebrew_est"], 0)

    def test_upsert_snapshot_is_idempotent_by_day(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            ledger = pathlib.Path(tmp) / "data" / "snapshots.jsonl"
            s1 = {"date": "2026-12-10", "v": 1}
            s2 = {"date": "2026-12-11", "v": 2}
            s2_updated = {"date": "2026-12-11", "v": 3}

            collect.upsert_snapshot(ledger, s2)
            collect.upsert_snapshot(ledger, s1)
            ordered = collect.upsert_snapshot(ledger, s2_updated)

            self.assertEqual([s["date"] for s in ordered], ["2026-12-10", "2026-12-11"])
            self.assertEqual(ordered[-1]["v"], 3)
            reloaded = collect.load_snapshots(ledger)
            self.assertEqual(len(reloaded), 2)
            self.assertEqual(reloaded[-1]["v"], 3)

    def test_multi_snapshot_merge_preserves_homebrew_tap_history_past_14_days(self) -> None:
        snaps = collect.build_demo_snapshots(end_date=dt.date(2026, 12, 12), days=35)
        # Every single raw snapshot only holds GitHub's 14-day rolling tap window.
        self.assertLessEqual(len(snaps[-1]["homebrew_tap"]["clones_daily"]), 14)
        report = collect.build_report(snaps)
        # Merged history across snapshots must preserve all 35 days!
        self.assertEqual(report["kpis"]["homebrew_tap"]["days_tracked"], 35)
        self.assertEqual(len(report["daily_series"]), 35)
        self.assertGreater(report["kpis"]["homebrew_tap"]["peak_30d_uniques"], 0)

    def test_release_waves_7d_and_30d_accuracy(self) -> None:
        snaps = collect.build_demo_snapshots(end_date=dt.date(2026, 12, 12), days=35)
        report = collect.build_report(snaps)
        waves = {w["tag"]: w for w in report["release_waves"]}
        self.assertEqual(set(waves), {"v0.8.0", "v0.8.1", "v0.8.2"})

        # v0.8.0 is 34 days old -> both 7d and 30d waves completed.
        self.assertFalse(waves["v0.8.0"]["wave_7d"]["in_progress"])
        self.assertFalse(waves["v0.8.0"]["wave_30d"]["in_progress"])
        self.assertGreaterEqual(waves["v0.8.0"]["wave_30d"]["total"], waves["v0.8.0"]["wave_7d"]["total"])

        # v0.8.1 is 20 days old -> 7d completed, 30d still in progress.
        self.assertFalse(waves["v0.8.1"]["wave_7d"]["in_progress"])
        self.assertTrue(waves["v0.8.1"]["wave_30d"]["in_progress"])

        # v0.8.2 is 6 days old -> both 7d and 30d still in progress.
        self.assertTrue(waves["v0.8.2"]["wave_7d"]["in_progress"])
        self.assertTrue(waves["v0.8.2"]["wave_30d"]["in_progress"])

    def test_github_repo_uses_subscribers_count_for_watchers(self) -> None:
        fake_meta = {
            "stargazers_count": 80,
            "forks_count": 12,
            "watchers_count": 80,  # GitHub alias for stars — must NOT be used for watchers!
            "subscribers_count": 7,
            "open_issues_count": 2,
        }
        with mock.patch.object(collect, "http_json", return_value=(200, fake_meta)):
            status, data = collect.collect_github_repo("zuchka", "tell-tail", token=None)
        self.assertEqual(status["status"], "ok")
        self.assertEqual(status["traffic_status"], "skipped_no_token")
        self.assertEqual(data["stars"], 80)
        self.assertEqual(data["watchers"], 7)

    def test_cloudflare_sql_parsing_and_dataset_validation(self) -> None:
        bad_status, _ = collect.collect_cloudflare_site("acct", "bad; DROP TABLE x", "tok")
        self.assertEqual(bad_status["status"], "error")

        fake_resp = {
            "data": [
                {"day": "2026-12-11 00:00:00", "route": "install.sh", "hits": 42.6},
                {"day": "2026-12-11 00:00:00", "route": "home", "hits": "310"},
            ]
        }
        with mock.patch.object(collect, "http_json", return_value=(200, fake_resp)) as mocked:
            status, data = collect.collect_cloudflare_site("acct", "tell_tail_site_events", "tok")
        self.assertEqual(status["status"], "ok")
        self.assertEqual(data["daily_by_route"], {"2026-12-11": {"install.sh": 43, "home": 310}})
        sent_sql = mocked.call_args.kwargs["data"].decode("utf-8")
        self.assertIn("SUM(_sample_interval)", sent_sql)
        self.assertIn("FORMAT JSON", sent_sql)

    def test_rendered_dashboard_is_self_contained_and_xss_safe(self) -> None:
        snaps = collect.build_demo_snapshots(end_date=dt.date(2026, 12, 12), days=10)
        snaps[-1]["github_repo"]["referrers"].insert(
            0,
            {"referrer": "</script><img src=x onerror=alert(1)>", "count": 9, "uniques": 5},
        )
        report = collect.build_report(snaps)
        html = render.render_html(report)
        md = render.render_markdown(report)

        # Script-tag breakout must be escaped; zero raw innerHTML or external CDNs.
        self.assertNotIn("</script><img", html)
        self.assertIn("\\u003c/script\\u003e\\u003cimg", html)
        self.assertNotIn("innerHTML", html)
        self.assertNotIn("https://cdn", html)
        self.assertNotIn("fonts.googleapis", html)
        self.assertIn('id="metrics-data"', html)

        # Embedded JSON must parse cleanly back to the exact report payload.
        marker = '<script id="metrics-data" type="application/json">'
        start = html.index(marker) + len(marker)
        end = html.index("</script>", start)
        parsed = json.loads(html[start:end])
        self.assertEqual(parsed["as_of_date"], "2026-12-12")
        self.assertEqual(parsed["referrers"][0]["referrer"], "</script><img src=x onerror=alert(1)>")

        # Markdown renders clean tables + Mermaid chart.
        self.assertIn("```mermaid", md)
        self.assertIn("## Release Upgrade Waves", md)
        self.assertIn("homebrew-core", md)

    def test_cli_demo_and_render_only_roundtrip(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            out_dir = pathlib.Path(tmp)
            rc1 = collect.main(["--demo", "--dir", str(out_dir)])
            self.assertEqual(rc1, 0)
            self.assertTrue((out_dir / "data" / "snapshots.jsonl").exists())
            self.assertTrue((out_dir / "dashboard" / "index.html").exists())
            self.assertTrue((out_dir / "README.md").exists())

            rc2 = collect.main(["--render-only", "--dir", str(out_dir)])
            self.assertEqual(rc2, 0)


if __name__ == "__main__":
    unittest.main()
