#!/usr/bin/env python3
"""Zero-telemetry metrics collector & aggregator for Tell-Tail.

Combines public distribution signals and private repo/edge traffic into one
canonical append-only ledger (`snapshots.jsonl`) and renders a single unified
HTML dashboard (`dashboard/index.html`) plus a GitHub-friendly `README.md`.

Tell-Tail's `tt` binary itself makes zero outbound network calls.
"""
from __future__ import annotations

import argparse
import datetime as dt
import json
import os
import pathlib
import sys
import urllib.error
import urllib.request
import webbrowser
from typing import Any

# Support running either as `python3 scripts/metrics/collect.py` or imported in tests.
SCRIPT_DIR = pathlib.Path(__file__).resolve().parent
if str(SCRIPT_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPT_DIR))

import render  # noqa: E402

SCHEMA_VERSION = 1
DEFAULT_OWNER = "zuchka"
DEFAULT_REPO = "tell-tail"
DEFAULT_TAP_REPO = "homebrew-tell-tail"
DEFAULT_CRATE = "tell-tail"
DEFAULT_CF_ACCOUNT_ID = "b5a19010c0fa72255f749f63b2ec0962"
DEFAULT_CF_DATASET = "tell_tail_site_events"
USER_AGENT = "tell-tail-metrics/1.0 (+https://github.com/zuchka/tell-tail)"
HTTP_TIMEOUT_SECS = 20

HOMEBREW_CORE_THRESHOLDS = {
    "community": {"stars": 75, "forks": 30, "watchers": 30},
    "self": {"stars": 225, "forks": 90, "watchers": 90},
}


def utc_now() -> dt.datetime:
    return dt.datetime.now(dt.timezone.utc)


def iso_utc(ts: dt.datetime) -> str:
    return ts.astimezone(dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def parse_iso_date(raw: str | None) -> dt.date | None:
    if not raw:
        return None
    try:
        return dt.date.fromisoformat(str(raw)[:10])
    except ValueError:
        return None


def http_json(
    url: str,
    *,
    headers: dict[str, str] | None = None,
    data: bytes | None = None,
    timeout: int = HTTP_TIMEOUT_SECS,
) -> tuple[int, Any]:
    req_headers = {"User-Agent": USER_AGENT, "Accept": "application/json"}
    if headers:
        req_headers.update(headers)
    req = urllib.request.Request(url, data=data, headers=req_headers, method="POST" if data is not None else "GET")
    try:
        with urllib.request.urlopen(req, timeout=timeout) as resp:
            raw = resp.read().decode("utf-8", errors="replace")
            return resp.status, json.loads(raw) if raw.strip() else {}
    except urllib.error.HTTPError as err:
        body = err.read().decode("utf-8", errors="replace")[:300]
        return err.code, {"error": f"HTTP {err.code}: {body or err.reason}"}


def github_headers(token: str | None) -> dict[str, str]:
    headers = {
        "Accept": "application/vnd.github+json",
        "X-GitHub-Api-Version": "2022-11-28",
    }
    if token:
        headers["Authorization"] = f"Bearer {token}"
    return headers


def normalize_release_entry(release: dict[str, Any]) -> dict[str, Any]:
    tag = str(release.get("tag_name") or "")
    version = tag.lstrip("v")
    darwin_arm64 = 0
    linux_x86_64 = 0
    linux_arm64 = 0
    other_tarballs = 0
    sha256sums = 0

    for asset in release.get("assets") or []:
        name = str(asset.get("name") or "")
        count = max(0, int(asset.get("download_count") or 0))
        if name == "SHA256SUMS":
            sha256sums += count
        elif name.endswith(".tar.gz"):
            if "aarch64-apple-darwin" in name:
                darwin_arm64 += count
            elif "x86_64-unknown-linux" in name:
                linux_x86_64 += count
            elif "aarch64-unknown-linux" in name:
                linux_arm64 += count
            else:
                other_tarballs += count

    tarballs_total = darwin_arm64 + linux_x86_64 + linux_arm64 + other_tarballs
    # install.sh downloads both SHA256SUMS and one .tar.gz; Homebrew embeds SHA-256 and
    # downloads only the .tar.gz. Clamp so extra SHA256SUMS hits never go negative.
    install_sh_est = min(sha256sums, tarballs_total)
    homebrew_est = max(0, tarballs_total - install_sh_est)

    return {
        "tag": tag,
        "version": version,
        "published_at": str(release.get("published_at") or ""),
        "prerelease": bool(release.get("prerelease", False)),
        "darwin_arm64": darwin_arm64,
        "linux_x86_64": linux_x86_64,
        "linux_arm64": linux_arm64,
        "other_tarballs": other_tarballs,
        "tarballs_total": tarballs_total,
        "sha256sums": sha256sums,
        "install_sh_est": install_sh_est,
        "homebrew_est": homebrew_est,
    }


def collect_github_releases(owner: str, repo: str, token: str | None) -> tuple[dict[str, Any], list[dict[str, Any]]]:
    url = f"https://api.github.com/repos/{owner}/{repo}/releases?per_page=100"
    try:
        status, payload = http_json(url, headers=github_headers(token))
        if status != 200 or not isinstance(payload, list):
            return {"status": "error", "error": str(payload.get("error") if isinstance(payload, dict) else f"HTTP {status}")}, []
        releases = [
            normalize_release_entry(rel)
            for rel in payload
            if not rel.get("draft") and rel.get("tag_name")
        ]
        releases.sort(key=lambda r: (r["published_at"], r["tag"]))
        return {"status": "ok", "error": None}, releases
    except Exception as exc:  # noqa: BLE001
        return {"status": "error", "error": str(exc)}, []


def _parse_traffic_series(entries: list[dict[str, Any]]) -> dict[str, dict[str, int]]:
    out: dict[str, dict[str, int]] = {}
    for row in entries:
        day = str(row.get("timestamp") or "")[:10]
        if len(day) == 10:
            out[day] = {
                "count": max(0, int(row.get("count") or 0)),
                "uniques": max(0, int(row.get("uniques") or 0)),
            }
    return out


def collect_github_repo(owner: str, repo: str, token: str | None) -> tuple[dict[str, Any], dict[str, Any]]:
    data: dict[str, Any] = {
        "stars": 0,
        "forks": 0,
        "watchers": 0,
        "open_issues": 0,
        "clones_daily": {},
        "views_daily": {},
        "referrers": [],
    }
    headers = github_headers(token)
    try:
        status, meta = http_json(f"https://api.github.com/repos/{owner}/{repo}", headers=headers)
        if status != 200 or not isinstance(meta, dict):
            return {
                "status": "error",
                "traffic_status": "skipped",
                "error": str(meta.get("error") if isinstance(meta, dict) else f"HTTP {status}"),
            }, data
        data["stars"] = int(meta.get("stargazers_count") or 0)
        data["forks"] = int(meta.get("forks_count") or 0)
        # GitHub's `subscribers_count` is true watchers (`watchers_count` mirrors stars).
        data["watchers"] = int(meta.get("subscribers_count") or 0)
        data["open_issues"] = int(meta.get("open_issues_count") or 0)
    except Exception as exc:  # noqa: BLE001
        return {"status": "error", "traffic_status": "skipped", "error": str(exc)}, data

    if not token:
        return {"status": "ok", "traffic_status": "skipped_no_token", "error": None}, data

    traffic_errors: list[str] = []
    for key, endpoint, field in (
        ("clones_daily", "traffic/clones", "clones"),
        ("views_daily", "traffic/views", "views"),
    ):
        try:
            st, body = http_json(f"https://api.github.com/repos/{owner}/{repo}/{endpoint}", headers=headers)
            if st == 200 and isinstance(body, dict):
                data[key] = _parse_traffic_series(body.get(field) or [])
            else:
                traffic_errors.append(f"{endpoint}: HTTP {st}")
        except Exception as exc:  # noqa: BLE001
            traffic_errors.append(f"{endpoint}: {exc}")

    try:
        st, refs = http_json(
            f"https://api.github.com/repos/{owner}/{repo}/traffic/popular/referrers",
            headers=headers,
        )
        if st == 200 and isinstance(refs, list):
            data["referrers"] = [
                {
                    "referrer": str(r.get("referrer") or ""),
                    "count": max(0, int(r.get("count") or 0)),
                    "uniques": max(0, int(r.get("uniques") or 0)),
                }
                for r in refs
                if r.get("referrer")
            ]
        else:
            traffic_errors.append(f"referrers: HTTP {st}")
    except Exception as exc:  # noqa: BLE001
        traffic_errors.append(f"referrers: {exc}")

    if traffic_errors:
        return {"status": "ok", "traffic_status": "error", "error": "; ".join(traffic_errors)}, data
    return {"status": "ok", "traffic_status": "ok", "error": None}, data


def collect_homebrew_tap(owner: str, tap_repo: str, token: str | None) -> tuple[dict[str, Any], dict[str, Any]]:
    data: dict[str, Any] = {"repo": f"{owner}/{tap_repo}", "clones_daily": {}}
    if not token:
        return {"status": "skipped_no_token", "error": None}, data
    try:
        st, body = http_json(
            f"https://api.github.com/repos/{owner}/{tap_repo}/traffic/clones",
            headers=github_headers(token),
        )
        if st != 200 or not isinstance(body, dict):
            return {"status": "error", "error": str(body.get("error") if isinstance(body, dict) else f"HTTP {st}")}, data
        data["clones_daily"] = _parse_traffic_series(body.get("clones") or [])
        return {"status": "ok", "error": None}, data
    except Exception as exc:  # noqa: BLE001
        return {"status": "error", "error": str(exc)}, data


def collect_crates_io(crate: str) -> tuple[dict[str, Any], dict[str, Any]]:
    data: dict[str, Any] = {
        "total_downloads": 0,
        "recent_downloads": 0,
        "versions": {},
        "daily_by_version": {},
    }
    try:
        st_meta, meta = http_json(f"https://crates.io/api/v1/crates/{crate}")
        if st_meta != 200 or not isinstance(meta, dict):
            return {"status": "error", "error": str(meta.get("error") if isinstance(meta, dict) else f"HTTP {st_meta}")}, data
        crate_obj = meta.get("crate") or {}
        data["total_downloads"] = max(0, int(crate_obj.get("downloads") or 0))
        data["recent_downloads"] = max(0, int(crate_obj.get("recent_downloads") or 0))

        id_to_num: dict[int, str] = {}
        versions: dict[str, int] = {}
        for ver in meta.get("versions") or []:
            num = str(ver.get("num") or "")
            vid = ver.get("id")
            if num:
                versions[num] = max(0, int(ver.get("downloads") or 0))
                if isinstance(vid, int):
                    id_to_num[vid] = num
        data["versions"] = versions

        st_dl, dl = http_json(f"https://crates.io/api/v1/crates/{crate}/downloads")
        if st_dl == 200 and isinstance(dl, dict):
            daily: dict[str, dict[str, int]] = {}
            for row in dl.get("version_downloads") or []:
                day = str(row.get("date") or "")[:10]
                ver_num = id_to_num.get(row.get("version"), "other")
                cnt = max(0, int(row.get("downloads") or 0))
                if len(day) == 10 and cnt:
                    daily.setdefault(day, {})[ver_num] = daily.get(day, {}).get(ver_num, 0) + cnt
            for row in (dl.get("meta") or {}).get("extra_downloads") or []:
                day = str(row.get("date") or "")[:10]
                cnt = max(0, int(row.get("downloads") or 0))
                if len(day) == 10 and cnt:
                    daily.setdefault(day, {})["other"] = daily.get(day, {}).get("other", 0) + cnt
            data["daily_by_version"] = daily
        return {"status": "ok", "error": None}, data
    except Exception as exc:  # noqa: BLE001
        return {"status": "error", "error": str(exc)}, data


def collect_cloudflare_site(
    account_id: str,
    dataset: str,
    token: str | None,
    lookback_days: int = 30,
) -> tuple[dict[str, Any], dict[str, Any]]:
    data: dict[str, Any] = {"dataset": dataset, "daily_by_route": {}}
    if not token or not account_id:
        return {"status": "skipped_no_token", "error": None}, data

    # Validate dataset identifier defensively before interpolating into SQL.
    if not all(ch.isalnum() or ch == "_" for ch in dataset):
        return {"status": "error", "error": f"Invalid dataset name: {dataset!r}"}, data

    sql = (
        "SELECT "
        "toStartOfInterval(timestamp, INTERVAL '1' DAY) AS day, "
        "blob1 AS route, "
        "SUM(_sample_interval) AS hits "
        f"FROM {dataset} "
        f"WHERE timestamp >= NOW() - INTERVAL '{int(lookback_days)}' DAY "
        "GROUP BY day, route "
        "ORDER BY day ASC, hits DESC "
        "FORMAT JSON"
    )
    url = f"https://api.cloudflare.com/client/v4/accounts/{account_id}/analytics_engine/sql"
    try:
        st, body = http_json(
            url,
            headers={
                "Authorization": f"Bearer {token}",
                "Content-Type": "text/plain; charset=utf-8",
            },
            data=sql.encode("utf-8"),
        )
        if st != 200 or not isinstance(body, dict):
            return {"status": "error", "error": str(body.get("error") if isinstance(body, dict) else f"HTTP {st}")}, data
        daily: dict[str, dict[str, int]] = {}
        for row in body.get("data") or []:
            day = str(row.get("day") or "")[:10]
            route = str(row.get("route") or "")
            hits = max(0, int(round(float(row.get("hits") or 0))))
            if len(day) == 10 and route and hits:
                daily.setdefault(day, {})[route] = hits
        data["daily_by_route"] = daily
        return {"status": "ok", "error": None}, data
    except Exception as exc:  # noqa: BLE001
        return {"status": "error", "error": str(exc)}, data


def collect_homebrew_core(formula: str) -> tuple[dict[str, Any], dict[str, Any]]:
    data: dict[str, Any] = {
        "listed": False,
        "install_on_request_30d": None,
        "install_on_request_90d": None,
        "install_on_request_365d": None,
        "install_30d": None,
    }
    try:
        st, body = http_json(f"https://formulae.brew.sh/api/formula/{formula}.json")
        if st == 404:
            return {"status": "not_listed", "error": None}, data
        if st != 200 or not isinstance(body, dict):
            return {"status": "error", "error": f"HTTP {st}"}, data
        analytics = body.get("analytics") or {}
        ior = analytics.get("install_on_request") or {}
        inst = analytics.get("install") or {}
        data.update({
            "listed": True,
            "install_on_request_30d": _sum_formula_counts(ior.get("30d")),
            "install_on_request_90d": _sum_formula_counts(ior.get("90d")),
            "install_on_request_365d": _sum_formula_counts(ior.get("365d")),
            "install_30d": _sum_formula_counts(inst.get("30d")),
        })
        return {"status": "ok", "error": None}, data
    except Exception as exc:  # noqa: BLE001
        return {"status": "error", "error": str(exc)}, data


def _sum_formula_counts(mapping: Any) -> int | None:
    if not isinstance(mapping, dict):
        return None
    return sum(max(0, int(v or 0)) for v in mapping.values())


def collect_snapshot(
    *,
    owner: str = DEFAULT_OWNER,
    repo: str = DEFAULT_REPO,
    tap_repo: str = DEFAULT_TAP_REPO,
    crate: str = DEFAULT_CRATE,
    cf_account_id: str = DEFAULT_CF_ACCOUNT_ID,
    cf_dataset: str = DEFAULT_CF_DATASET,
    gh_token: str | None = None,
    cf_token: str | None = None,
    now: dt.datetime | None = None,
) -> dict[str, Any]:
    ts = now or utc_now()
    rel_status, releases = collect_github_releases(owner, repo, gh_token)
    repo_status, repo_data = collect_github_repo(owner, repo, gh_token)
    tap_status, tap_data = collect_homebrew_tap(owner, tap_repo, gh_token)
    crates_status, crates_data = collect_crates_io(crate)
    cf_status, cf_data = collect_cloudflare_site(cf_account_id, cf_dataset, cf_token)
    core_status, core_data = collect_homebrew_core(repo)

    return {
        "schema_version": SCHEMA_VERSION,
        "date": ts.strftime("%Y-%m-%d"),
        "collected_at": iso_utc(ts),
        "sources": {
            "github_releases": rel_status,
            "github_repo": repo_status,
            "homebrew_tap": tap_status,
            "crates_io": crates_status,
            "cloudflare_site": cf_status,
            "homebrew_core": core_status,
        },
        "github_repo": repo_data,
        "homebrew_tap": tap_data,
        "github_releases": releases,
        "crates_io": crates_data,
        "cloudflare_site": cf_data,
        "homebrew_core": core_data,
    }


def load_snapshots(path: pathlib.Path) -> list[dict[str, Any]]:
    if not path.exists():
        return []
    by_date: dict[str, dict[str, Any]] = {}
    for line in path.read_text(encoding="utf-8").splitlines():
        line = line.strip()
        if not line:
            continue
        item = json.loads(line)
        day = str(item.get("date") or "")
        if day:
            by_date[day] = item
    return [by_date[d] for d in sorted(by_date)]


def upsert_snapshot(path: pathlib.Path, snapshot: dict[str, Any]) -> list[dict[str, Any]]:
    existing = load_snapshots(path)
    by_date = {str(s["date"]): s for s in existing}
    by_date[str(snapshot["date"])] = snapshot
    ordered = [by_date[d] for d in sorted(by_date)]
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp = path.with_suffix(".jsonl.tmp")
    tmp.write_text(
        "\n".join(json.dumps(item, separators=(",", ":"), sort_keys=True) for item in ordered) + "\n",
        encoding="utf-8",
    )
    tmp.replace(path)
    return ordered


def _merge_traffic(snapshots: list[dict[str, Any]], section: str, field: str) -> dict[str, dict[str, int]]:
    merged: dict[str, dict[str, int]] = {}
    for snap in snapshots:
        series = (snap.get(section) or {}).get(field) or {}
        for day, vals in series.items():
            if len(day) == 10 and isinstance(vals, dict):
                merged[day] = {
                    "count": max(0, int(vals.get("count") or 0)),
                    "uniques": max(0, int(vals.get("uniques") or 0)),
                }
    return dict(sorted(merged.items()))


def _merge_nested_daily(snapshots: list[dict[str, Any]], section: str, field: str) -> dict[str, dict[str, int]]:
    merged: dict[str, dict[str, int]] = {}
    for snap in snapshots:
        series = (snap.get(section) or {}).get(field) or {}
        for day, bucket_map in series.items():
            if len(day) == 10 and isinstance(bucket_map, dict):
                merged[day] = {str(k): max(0, int(v or 0)) for k, v in bucket_map.items()}
    return dict(sorted(merged.items()))


def _release_totals(snap: dict[str, Any]) -> dict[str, int]:
    totals = {
        "install_sh_est": 0,
        "homebrew_est": 0,
        "tarballs_total": 0,
        "darwin_arm64": 0,
        "linux_x86_64": 0,
        "linux_arm64": 0,
        "other_tarballs": 0,
    }
    for rel in snap.get("github_releases") or []:
        for key in totals:
            totals[key] += max(0, int(rel.get(key) or 0))
    return totals


def _crates_cumulative_version(
    crates_daily: dict[str, dict[str, int]],
    version: str,
    through_date: dt.date,
    fallback_total: int,
) -> int:
    total = 0
    matched_any = False
    for day_str, vers in crates_daily.items():
        day = parse_iso_date(day_str)
        if day and day <= through_date and version in vers:
            total += max(0, int(vers[version]))
            matched_any = True
    return total if matched_any else fallback_total


def _compute_release_waves(
    snapshots: list[dict[str, Any]],
    crates_daily: dict[str, dict[str, int]],
) -> list[dict[str, Any]]:
    latest = snapshots[-1]
    latest_date = parse_iso_date(latest["date"]) or dt.date.today()
    crates_versions = (latest.get("crates_io") or {}).get("versions") or {}

    # Index release counters per snapshot date.
    by_tag_history: dict[str, list[tuple[dt.date, dict[str, Any]]]] = {}
    latest_releases: dict[str, dict[str, Any]] = {}
    for snap in snapshots:
        sdate = parse_iso_date(snap["date"])
        if not sdate:
            continue
        for rel in snap.get("github_releases") or []:
            tag = str(rel.get("tag") or "")
            if not tag or rel.get("prerelease"):
                continue
            by_tag_history.setdefault(tag, []).append((sdate, rel))
            if snap is latest:
                latest_releases[tag] = rel

    waves: list[dict[str, Any]] = []
    for tag, rel in sorted(latest_releases.items(), key=lambda kv: (kv[1].get("published_at") or "", kv[0])):
        pub_date = parse_iso_date(rel.get("published_at")) or latest_date
        age_days = max(0, (latest_date - pub_date).days)
        version = str(rel.get("version") or tag.lstrip("v"))
        history = by_tag_history.get(tag, [])

        def value_at_window(window_days: int) -> dict[str, Any]:
            cutoff = pub_date + dt.timedelta(days=window_days)
            in_progress = latest_date < cutoff
            target_snap = None
            for sdate, srel in history:
                if sdate <= cutoff:
                    target_snap = (sdate, srel)
            if target_snap is None and history:
                # Release was already older than cutoff when snapshotting started.
                return {
                    "github": None,
                    "cargo": None,
                    "total": None,
                    "in_progress": False,
                    "note": "predates snapshots",
                }
            sdate, srel = target_snap
            gh_val = int(srel.get("tarballs_total") or 0)
            cargo_val = _crates_cumulative_version(
                crates_daily,
                version,
                cutoff if not in_progress else latest_date,
                int(crates_versions.get(version) or 0) if in_progress else 0,
            )
            return {
                "github": gh_val,
                "cargo": cargo_val,
                "total": gh_val + cargo_val,
                "in_progress": in_progress,
                "as_of": sdate.isoformat(),
            }

        cargo_all = int(crates_versions.get(version) or 0)
        gh_all = int(rel.get("tarballs_total") or 0)
        waves.append({
            "tag": tag,
            "version": version,
            "published_date": pub_date.isoformat(),
            "age_days": age_days,
            "wave_7d": value_at_window(7),
            "wave_30d": value_at_window(30),
            "total": gh_all + cargo_all,
            "channels": {
                "install_sh": int(rel.get("install_sh_est") or 0),
                "homebrew": int(rel.get("homebrew_est") or 0),
                "cargo": cargo_all,
            },
            "platforms": {
                "darwin_arm64": int(rel.get("darwin_arm64") or 0),
                "linux_x86_64": int(rel.get("linux_x86_64") or 0),
                "linux_arm64": int(rel.get("linux_arm64") or 0),
            },
        })

    return waves


def _sum_recent_days(series: dict[str, int], anchor: dt.date, days: int) -> int:
    cutoff = anchor - dt.timedelta(days=days - 1)
    return sum(v for d, v in series.items() if (parsed := parse_iso_date(d)) and cutoff <= parsed <= anchor)


def build_report(snapshots: list[dict[str, Any]]) -> dict[str, Any]:
    if not snapshots:
        raise ValueError("Cannot build report from an empty snapshot list")

    latest = snapshots[-1]
    latest_date = parse_iso_date(latest["date"]) or dt.date.today()

    tap_daily = _merge_traffic(snapshots, "homebrew_tap", "clones_daily")
    repo_clones_daily = _merge_traffic(snapshots, "github_repo", "clones_daily")
    repo_views_daily = _merge_traffic(snapshots, "github_repo", "views_daily")
    crates_daily_by_ver = _merge_nested_daily(snapshots, "crates_io", "daily_by_version")
    cf_daily_by_route = _merge_nested_daily(snapshots, "cloudflare_site", "daily_by_route")

    crates_daily_total = {day: sum(vers.values()) for day, vers in crates_daily_by_ver.items()}

    # Build daily install deltas across snapshots + crates.io daily downloads.
    gh_deltas_by_day: dict[str, dict[str, int]] = {}
    for prev, curr in zip(snapshots, snapshots[1:]):
        prev_t = _release_totals(prev)
        curr_t = _release_totals(curr)
        gh_deltas_by_day[curr["date"]] = {
            "install_sh": max(0, curr_t["install_sh_est"] - prev_t["install_sh_est"]),
            "homebrew": max(0, curr_t["homebrew_est"] - prev_t["homebrew_est"]),
            "tarballs": max(0, curr_t["tarballs_total"] - prev_t["tarballs_total"]),
        }

    all_days = sorted(
        set(tap_daily)
        | set(repo_views_daily)
        | set(repo_clones_daily)
        | set(crates_daily_total)
        | set(cf_daily_by_route)
        | set(gh_deltas_by_day)
        | {latest["date"]}
    )

    daily_series: list[dict[str, Any]] = []
    for day in all_days:
        gh_d = gh_deltas_by_day.get(day, {})
        cf_r = cf_daily_by_route.get(day, {})
        tap_d = tap_daily.get(day, {})
        views_d = repo_views_daily.get(day, {})
        clones_d = repo_clones_daily.get(day, {})
        install_sh = int(gh_d.get("install_sh", 0))
        homebrew = int(gh_d.get("homebrew", 0))
        cargo = int(crates_daily_total.get(day, 0))
        docs_hits = sum(v for k, v in cf_r.items() if k.startswith("docs/"))
        daily_series.append({
            "date": day,
            "install_sh": install_sh,
            "homebrew": homebrew,
            "cargo": cargo,
            "installs_total": install_sh + homebrew + cargo,
            "tap_uniques": int(tap_d.get("uniques", 0)),
            "tap_fetches": int(tap_d.get("count", 0)),
            "repo_views_uniques": int(views_d.get("uniques", 0)),
            "repo_views": int(views_d.get("count", 0)),
            "repo_clones_uniques": int(clones_d.get("uniques", 0)),
            "cf_install_sh": int(cf_r.get("install.sh", 0)),
            "cf_home": int(cf_r.get("home", 0)),
            "cf_docs": docs_hits,
            "cf_privacy": int(cf_r.get("privacy", 0)),
            "cf_total": sum(cf_r.values()),
        })

    # Compute rolling Homebrew tap summary (strictly honest bounds).
    tap_uniques_7d = [
        v["uniques"]
        for d, v in tap_daily.items()
        if (pd := parse_iso_date(d)) and latest_date - dt.timedelta(days=6) <= pd <= latest_date
    ]
    tap_uniques_30d = [
        v["uniques"]
        for d, v in tap_daily.items()
        if (pd := parse_iso_date(d)) and latest_date - dt.timedelta(days=29) <= pd <= latest_date
    ]
    tap_fetches_7d = _sum_recent_days({d: v["count"] for d, v in tap_daily.items()}, latest_date, 7)
    tap_fetches_30d = _sum_recent_days({d: v["count"] for d, v in tap_daily.items()}, latest_date, 30)

    # Aggregate Cloudflare routes for 7d and 30d.
    cf_routes_7d: dict[str, int] = {}
    cf_routes_30d: dict[str, int] = {}
    for day_str, routes in cf_daily_by_route.items():
        pd = parse_iso_date(day_str)
        if not pd:
            continue
        if latest_date - dt.timedelta(days=6) <= pd <= latest_date:
            for route, hits in routes.items():
                cf_routes_7d[route] = cf_routes_7d.get(route, 0) + hits
        if latest_date - dt.timedelta(days=29) <= pd <= latest_date:
            for route, hits in routes.items():
                cf_routes_30d[route] = cf_routes_30d.get(route, 0) + hits

    latest_gh_totals = _release_totals(latest)
    latest_crates = latest.get("crates_io") or {}
    cumulative_channels = {
        "install_sh": latest_gh_totals["install_sh_est"],
        "homebrew": latest_gh_totals["homebrew_est"],
        "cargo": int(latest_crates.get("total_downloads") or 0),
    }
    cumulative_platforms = {
        "darwin_arm64": latest_gh_totals["darwin_arm64"],
        "linux_x86_64": latest_gh_totals["linux_x86_64"],
        "linux_arm64": latest_gh_totals["linux_arm64"],
    }

    installs_7d = {
        "install_sh": _sum_recent_days({d["date"]: d["install_sh"] for d in daily_series}, latest_date, 7),
        "homebrew": _sum_recent_days({d["date"]: d["homebrew"] for d in daily_series}, latest_date, 7),
        "cargo": _sum_recent_days({d["date"]: d["cargo"] for d in daily_series}, latest_date, 7),
    }
    installs_7d["total"] = installs_7d["install_sh"] + installs_7d["homebrew"] + installs_7d["cargo"]
    installs_30d = {
        "install_sh": _sum_recent_days({d["date"]: d["install_sh"] for d in daily_series}, latest_date, 30),
        "homebrew": _sum_recent_days({d["date"]: d["homebrew"] for d in daily_series}, latest_date, 30),
        "cargo": _sum_recent_days({d["date"]: d["cargo"] for d in daily_series}, latest_date, 30),
    }
    installs_30d["total"] = installs_30d["install_sh"] + installs_30d["homebrew"] + installs_30d["cargo"]

    repo = latest.get("github_repo") or {}
    stars = int(repo.get("stars") or 0)
    forks = int(repo.get("forks") or 0)
    watchers = int(repo.get("watchers") or 0)
    hc_comm = HOMEBREW_CORE_THRESHOLDS["community"]
    hc_self = HOMEBREW_CORE_THRESHOLDS["self"]

    waves = _compute_release_waves(snapshots, crates_daily_by_ver)
    latest_wave = waves[-1] if waves else None

    return {
        "generated_at": latest.get("collected_at") or iso_utc(utc_now()),
        "as_of_date": latest["date"],
        "snapshot_count": len(snapshots),
        "history_start": snapshots[0]["date"],
        "sources": latest.get("sources") or {},
        "kpis": {
            "latest_release": latest_wave,
            "installs_7d": installs_7d,
            "installs_30d": installs_30d,
            "cumulative_installs": sum(cumulative_channels.values()),
            "cumulative_channels": cumulative_channels,
            "cumulative_platforms": cumulative_platforms,
            "homebrew_tap": {
                "latest_day_uniques": tap_uniques_7d[-1] if tap_uniques_7d else 0,
                "peak_7d_uniques": max(tap_uniques_7d) if tap_uniques_7d else 0,
                "avg_7d_uniques": round(sum(tap_uniques_7d) / len(tap_uniques_7d), 1) if tap_uniques_7d else 0.0,
                "peak_30d_uniques": max(tap_uniques_30d) if tap_uniques_30d else 0,
                "fetches_7d": tap_fetches_7d,
                "fetches_30d": tap_fetches_30d,
                "days_tracked": len(tap_daily),
            },
            "cloudflare": {
                "install_sh_7d": cf_routes_7d.get("install.sh", 0),
                "install_sh_30d": cf_routes_30d.get("install.sh", 0),
                "total_7d": sum(cf_routes_7d.values()),
                "total_30d": sum(cf_routes_30d.values()),
            },
            "homebrew_core": {
                "listed": bool((latest.get("homebrew_core") or {}).get("listed")),
                "install_on_request_30d": (latest.get("homebrew_core") or {}).get("install_on_request_30d"),
                "install_on_request_90d": (latest.get("homebrew_core") or {}).get("install_on_request_90d"),
                "stars": stars,
                "forks": forks,
                "watchers": watchers,
                "thresholds": HOMEBREW_CORE_THRESHOLDS,
                "community_qualified": (
                    stars >= hc_comm["stars"] or forks >= hc_comm["forks"] or watchers >= hc_comm["watchers"]
                ),
                "self_qualified": (
                    stars >= hc_self["stars"] or forks >= hc_self["forks"] or watchers >= hc_self["watchers"]
                ),
            },
        },
        "release_waves": waves,
        "daily_series": daily_series,
        "cloudflare_routes_7d": dict(sorted(cf_routes_7d.items(), key=lambda kv: (-kv[1], kv[0]))),
        "cloudflare_routes_30d": dict(sorted(cf_routes_30d.items(), key=lambda kv: (-kv[1], kv[0]))),
        "referrers": repo.get("referrers") or [],
        "repo_totals": {
            "stars": stars,
            "forks": forks,
            "watchers": watchers,
            "open_issues": int(repo.get("open_issues") or 0),
            "views_14d_uniques_peak": max(
                (v["uniques"] for d, v in repo_views_daily.items() if (pd := parse_iso_date(d)) and pd >= latest_date - dt.timedelta(days=13)),
                default=0,
            ),
            "views_14d_total": _sum_recent_days({d: v["count"] for d, v in repo_views_daily.items()}, latest_date, 14),
        },
    }


def build_demo_snapshots(end_date: dt.date | None = None, days: int = 35) -> list[dict[str, Any]]:
    """Build deterministic realistic multi-release synthetic snapshots for testing & previews."""
    anchor = end_date or dt.date(2026, 12, 12)
    start = anchor - dt.timedelta(days=days - 1)
    rel_dates = {
        "v0.8.0": start,
        "v0.8.1": start + dt.timedelta(days=14),
        "v0.8.2": start + dt.timedelta(days=28),
    }

    snapshots: list[dict[str, Any]] = []
    rel_cum: dict[str, dict[str, int]] = {
        tag: {"darwin_arm64": 0, "linux_x86_64": 0, "linux_arm64": 0, "sha256sums": 0}
        for tag in rel_dates
    }
    crates_cum = {"0.8.0": 0, "0.8.1": 0, "0.8.2": 0}
    tap_history: dict[str, dict[str, int]] = {}
    views_history: dict[str, dict[str, int]] = {}
    clones_history: dict[str, dict[str, int]] = {}
    crates_daily: dict[str, dict[str, int]] = {}
    cf_daily: dict[str, dict[str, int]] = {}

    stars = 18
    forks = 2
    watchers = 3

    for offset in range(days):
        day = start + dt.timedelta(days=offset)
        day_s = day.isoformat()

        # Deterministic wave growth around release dates.
        active_tag = "v0.8.0"
        for tag, rdate in rel_dates.items():
            if day >= rdate:
                active_tag = tag
        active_ver = active_tag.lstrip("v")
        days_since_rel = (day - rel_dates[active_tag]).days
        wave_boost = max(1, 18 - days_since_rel * 2) if days_since_rel < 8 else 2
        trend = 1 + offset // 12

        mac = wave_boost * 2 + trend * 2 + (offset % 4)
        lx64 = max(1, wave_boost // 2 + trend)
        larm = max(0, (wave_boost // 4) + (offset % 2))
        total_tb = mac + lx64 + larm
        sh_hits = int(total_tb * 0.48)
        cargo_day = max(1, wave_boost // 2 + trend + (offset % 3))

        rel_cum[active_tag]["darwin_arm64"] += mac
        rel_cum[active_tag]["linux_x86_64"] += lx64
        rel_cum[active_tag]["linux_arm64"] += larm
        rel_cum[active_tag]["sha256sums"] += sh_hits
        crates_cum[active_ver] += cargo_day
        crates_daily[day_s] = {active_ver: cargo_day}

        tap_uniques = 14 + offset * 2 + (wave_boost // 2) + ((offset * 3) % 7)
        tap_history[day_s] = {"count": int(tap_uniques * 1.35), "uniques": tap_uniques}
        views_uniques = 60 + wave_boost * 12 + offset * 2
        views_history[day_s] = {"count": int(views_uniques * 2.1), "uniques": views_uniques}
        clones_uniques = 8 + wave_boost + (offset // 5)
        clones_history[day_s] = {"count": int(clones_uniques * 1.5), "uniques": clones_uniques}

        cf_daily[day_s] = {
            "home": 110 + wave_boost * 18 + offset * 3,
            "install.sh": sh_hits + 4 + (offset % 3),
            "docs/index": 35 + wave_boost * 5 + offset,
            "docs/install": 28 + wave_boost * 4 + offset,
            "docs/agents": 22 + wave_boost * 3 + (offset // 2),
            "docs/privacy": 18 + wave_boost * 2 + (offset // 2),
            "privacy": 14 + (wave_boost // 2) + (offset // 3),
            "docs/benchmarks": 12 + wave_boost + (offset // 3),
        }

        stars += 1 + (2 if days_since_rel < 3 else 0) + (1 if offset % 5 == 0 else 0)
        if offset % 4 == 0:
            forks += 1
        if offset % 5 == 0:
            watchers += 1

        # Keep rolling 14-day windows inside each snapshot just like GitHub's real Traffic API.
        cutoff_14 = (day - dt.timedelta(days=13)).isoformat()
        cutoff_30 = (day - dt.timedelta(days=29)).isoformat()

        rel_list = []
        for tag, rdate in rel_dates.items():
            if day < rdate:
                continue
            rc = rel_cum[tag]
            tb_total = rc["darwin_arm64"] + rc["linux_x86_64"] + rc["linux_arm64"]
            sh_est = min(rc["sha256sums"], tb_total)
            rel_list.append({
                "tag": tag,
                "version": tag.lstrip("v"),
                "published_at": f"{rdate.isoformat()}T18:00:00Z",
                "prerelease": False,
                "darwin_arm64": rc["darwin_arm64"],
                "linux_x86_64": rc["linux_x86_64"],
                "linux_arm64": rc["linux_arm64"],
                "other_tarballs": 0,
                "tarballs_total": tb_total,
                "sha256sums": rc["sha256sums"],
                "install_sh_est": sh_est,
                "homebrew_est": max(0, tb_total - sh_est),
            })

        snapshots.append({
            "schema_version": SCHEMA_VERSION,
            "date": day_s,
            "collected_at": f"{day_s}T06:15:00Z",
            "sources": {
                "github_releases": {"status": "ok", "error": None},
                "github_repo": {"status": "ok", "traffic_status": "ok", "error": None},
                "homebrew_tap": {"status": "ok", "error": None},
                "crates_io": {"status": "ok", "error": None},
                "cloudflare_site": {"status": "ok", "error": None},
                "homebrew_core": {"status": "not_listed", "error": None},
            },
            "github_repo": {
                "stars": stars,
                "forks": forks,
                "watchers": watchers,
                "open_issues": 4,
                "clones_daily": {d: v for d, v in clones_history.items() if d >= cutoff_14},
                "views_daily": {d: v for d, v in views_history.items() if d >= cutoff_14},
                "referrers": [
                    {"referrer": "news.ycombinator.com", "count": 482, "uniques": 312},
                    {"referrer": "tell-tail.dev", "count": 295, "uniques": 188},
                    {"referrer": "github.com", "count": 214, "uniques": 141},
                    {"referrer": "reddit.com", "count": 163, "uniques": 112},
                    {"referrer": "t.co", "count": 98, "uniques": 74},
                ],
            },
            "homebrew_tap": {
                "repo": f"{DEFAULT_OWNER}/{DEFAULT_TAP_REPO}",
                "clones_daily": {d: v for d, v in tap_history.items() if d >= cutoff_14},
            },
            "github_releases": rel_list,
            "crates_io": {
                "total_downloads": sum(crates_cum.values()),
                "recent_downloads": sum(crates_cum.values()),
                "versions": {v: c for v, c in crates_cum.items() if c > 0},
                "daily_by_version": dict(crates_daily),
            },
            "cloudflare_site": {
                "dataset": DEFAULT_CF_DATASET,
                "daily_by_route": {d: v for d, v in cf_daily.items() if d >= cutoff_30},
            },
            "homebrew_core": {
                "listed": False,
                "install_on_request_30d": None,
                "install_on_request_90d": None,
                "install_on_request_365d": None,
                "install_30d": None,
            },
        })

    return snapshots


def write_outputs(out_dir: pathlib.Path, snapshots: list[dict[str, Any]], *, demo: bool = False) -> tuple[pathlib.Path, pathlib.Path]:
    report = build_report(snapshots)
    report["demo_mode"] = demo
    dashboard_dir = out_dir / "dashboard"
    dashboard_dir.mkdir(parents=True, exist_ok=True)
    html_path = dashboard_dir / "index.html"
    readme_path = out_dir / "README.md"
    html_path.write_text(render.render_html(report), encoding="utf-8")
    (dashboard_dir / "robots.txt").write_text("User-agent: *\nDisallow: /\n", encoding="utf-8")
    (dashboard_dir / "_headers").write_text(
        "/*\n"
        "  X-Robots-Tag: noindex, nofollow\n"
        "  X-Content-Type-Options: nosniff\n"
        "  X-Frame-Options: DENY\n"
        "  Referrer-Policy: no-referrer\n"
        "  Cache-Control: no-store\n",
        encoding="utf-8",
    )
    readme_path.write_text(render.render_markdown(report), encoding="utf-8")
    return html_path, readme_path


def default_output_dir() -> pathlib.Path:
    env_dir = os.environ.get("TT_METRICS_DIR")
    if env_dir:
        return pathlib.Path(env_dir).expanduser().resolve()
    # When running inside the public tell-tail repo, default to gitignored work/metrics/.
    repo_root = SCRIPT_DIR.parents[1]
    if (repo_root / "Cargo.toml").exists():
        return repo_root / "work" / "metrics"
    # When dropped into a dedicated private metrics repo, write directly into cwd.
    return pathlib.Path.cwd()


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--dir",
        type=pathlib.Path,
        default=default_output_dir(),
        help="Directory holding data/snapshots.jsonl, dashboard/index.html, and README.md",
    )
    parser.add_argument("--owner", default=os.environ.get("TT_GITHUB_OWNER", DEFAULT_OWNER))
    parser.add_argument("--repo", default=os.environ.get("TT_GITHUB_REPO", DEFAULT_REPO))
    parser.add_argument("--tap-repo", default=os.environ.get("TT_HOMEBREW_TAP_REPO", DEFAULT_TAP_REPO))
    parser.add_argument("--crate", default=os.environ.get("TT_CRATE_NAME", DEFAULT_CRATE))
    parser.add_argument(
        "--cf-account-id",
        default=os.environ.get("CLOUDFLARE_ACCOUNT_ID", DEFAULT_CF_ACCOUNT_ID),
    )
    parser.add_argument(
        "--cf-dataset",
        default=os.environ.get("CLOUDFLARE_ANALYTICS_DATASET", DEFAULT_CF_DATASET),
    )
    parser.add_argument("--render-only", action="store_true", help="Re-render dashboard from existing snapshots.jsonl")
    parser.add_argument("--demo", action="store_true", help="Generate synthetic 35-day multi-release demo dashboard")
    parser.add_argument("--open", action="store_true", help="Open dashboard/index.html in the default browser")
    args = parser.parse_args(argv)

    out_dir: pathlib.Path = args.dir.resolve()
    ledger_path = out_dir / "data" / "snapshots.jsonl"

    if args.demo:
        snapshots = build_demo_snapshots()
        ledger_path.parent.mkdir(parents=True, exist_ok=True)
        ledger_path.write_text(
            "\n".join(json.dumps(s, separators=(",", ":"), sort_keys=True) for s in snapshots) + "\n",
            encoding="utf-8",
        )
        html_path, readme_path = write_outputs(out_dir, snapshots, demo=True)
    elif args.render_only:
        snapshots = load_snapshots(ledger_path)
        if not snapshots:
            print(f"No snapshots found at {ledger_path}. Run without --render-only first.", file=sys.stderr)
            return 1
        html_path, readme_path = write_outputs(out_dir, snapshots, demo=False)
    else:
        gh_token = os.environ.get("GH_METRICS_TOKEN") or os.environ.get("GITHUB_TOKEN") or None
        cf_token = os.environ.get("CLOUDFLARE_API_TOKEN") or None
        snapshot = collect_snapshot(
            owner=args.owner,
            repo=args.repo,
            tap_repo=args.tap_repo,
            crate=args.crate,
            cf_account_id=args.cf_account_id,
            cf_dataset=args.cf_dataset,
            gh_token=gh_token,
            cf_token=cf_token,
        )
        snapshots = upsert_snapshot(ledger_path, snapshot)
        html_path, readme_path = write_outputs(out_dir, snapshots, demo=False)

    latest = snapshots[-1]
    statuses = ", ".join(f"{k}={v.get('status')}" for k, v in (latest.get("sources") or {}).items())
    print(f"Snapshot {latest['date']} ({len(snapshots)} days stored): {statuses}")
    print(f"Dashboard: {html_path}")
    print(f"Summary:   {readme_path}")

    if args.open:
        webbrowser.open(html_path.as_uri())
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
