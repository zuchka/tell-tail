# Tell-Tail Zero-Telemetry Metrics Dashboard — Setup Guide

One canonical ledger (`data/snapshots.jsonl`) → **one unified dashboard** (`dashboard/index.html` + `README.md`) combining:

1. **GitHub Releases** (`zuchka/tell-tail`) — 7d/30d **Release Upgrade Waves** (primary MAU lower bound), platform split, and automatic `install.sh` (`SHA256SUMS`) vs. Homebrew (`.tar.gz − SHA256SUMS`) channel split.
2. **Homebrew Tap Traffic** (`zuchka/homebrew-tell-tail`) — daily unique `brew update`/`brew upgrade` fetchers, merged across snapshots so history is preserved forever past GitHub's 14-day rollover.
3. **GitHub Repo Traffic & Qualification** (`zuchka/tell-tail`) — views, clones, top referrers, and live `homebrew-core` progress (`75★/30f/30w` community PR · `225★/90f/90w` self-PR).
4. **crates.io** (`tell-tail`) — daily and per-version Cargo downloads.
5. **Cloudflare Edge Route Counters** (`tell-tail.dev`) — cookieless, IP-free aggregate route hits (`/install.sh`, `/`, `/docs/*`, `/privacy`) from `site/worker.mjs`.
6. **Homebrew Core Analytics** — auto-activates the day `tell-tail` lands in `homebrew-core`.

The `tt` binary itself makes **zero outbound network calls** and links **zero TLS crates** (enforced in CI by `scripts/check_no_phone_home.py`).

---

## Option A — Run Locally Right Now (30 seconds)

Preview the full dashboard with synthetic 35-day multi-release data:

```sh
python3 scripts/metrics/collect.py --demo --open
```

Collect real live data immediately (works even with zero tokens for public GitHub Releases + stars + crates.io; export tokens to include private traffic + Cloudflare edge counts):

```sh
export GH_METRICS_TOKEN="github_pat_..."        # fine-grained PAT: Administration (Read) on tell-tail + homebrew-tell-tail
export CLOUDFLARE_API_TOKEN="..."               # Cloudflare token: Account Analytics (Read)
python3 scripts/metrics/collect.py --open
```

By default inside `zuchka/tell-tail`, snapshots and `dashboard/index.html` are written to gitignored `work/metrics/` so private traffic data is never committed to the public repo.

---

## Option B — One Private Always-Up-to-Date Dashboard URL ($0/month)

Hosted on Cloudflare Workers Static Assets (`https://tell-tail-metrics.zuchka.workers.dev`, or a custom domain like `metrics.tell-tail.dev`) and refreshed automatically every morning at `06:15 UTC` by the private `zuchka/tell-tail-metrics` repo:

### 1. Files in `zuchka/tell-tail-metrics` (private repo)
- `scripts/metrics/collect.py` → `collect.py`
- `scripts/metrics/render.py` → `render.py`
- `scripts/metrics/wrangler.jsonc` → `wrangler.jsonc`
- `scripts/metrics/workflow-metrics.yml` → `.github/workflows/metrics.yml`

### 2. Two narrow read/deploy secrets in `zuchka/tell-tail-metrics`
- **`GH_METRICS_TOKEN`**: GitHub Fine-Grained PAT scoped *only* to `zuchka/tell-tail` and `zuchka/homebrew-tell-tail` with permission **Repository → Administration: Read** (required by GitHub's `/traffic/*` API).
- **`CLOUDFLARE_API_TOKEN`**: Cloudflare API token with **Account → Account Analytics: Read** and **Account → Workers Scripts: Edit** (or split deploy into `CLOUDFLARE_DEPLOY_TOKEN`).

### 3. Lock the dashboard URL behind Cloudflare Zero Trust Access (1 minute, free)
`dashboard/_headers` already sends `X-Robots-Tag: noindex, nofollow`, `X-Frame-Options: DENY`, and `Cache-Control: no-store`. To require login before viewing:
1. In Cloudflare Dashboard → **Zero Trust → Access → Applications** → Add a **Self-hosted** application for `tell-tail-metrics.zuchka.workers.dev` (or `metrics.tell-tail.dev`).
2. Add one **Allow** policy for your email address (One-Time PIN — free up to 50 users).
