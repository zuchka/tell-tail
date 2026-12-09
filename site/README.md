# Publishing tell-tail.dev

The Cloudflare Worker serves the landing page, `install.sh`, `/privacy`, stable `0.8.0` docs (`/docs/`), preview docs (`/docs/next/`), and 301 redirects for `www.tell-tail.dev` and retired `0.7` `/docs/*` routes.

The hosted documentation builds directly from `docs/guides/` at the pinned revision in `release.json` (or `HEAD` during local development and pull requests).

## Build and test

Run from this directory (`site/`). Browser checks start a local Wrangler Worker and save their report and screenshots to `work/site/browser/` at the repository root.

```sh
npm ci
python3 -m venv .venv
source .venv/bin/activate
python -m pip install -r requirements.txt
npx playwright install chromium
npm run build
npm test
npm run check:browser
npx wrangler deploy --dry-run --env=""
```

For the unindexed preview sandbox, run `npm run build:preview` and pass `--env preview` to Wrangler (`tell-tail-site-preview`). Production (`tell-tail-site`) serves `https://tell-tail.dev` and 301-redirects `www.tell-tail.dev`.

## Deploy and verify

Use the **Tell-Tail website** GitHub Actions workflow on `main`. Deploy to `preview` first, then `production`.

To verify a live deployment against the local build artifact:

```sh
node scripts/check-live.mjs --preview
TELL_TAIL_URL=https://tell-tail-site-preview.zuchka.workers.dev npm run check:browser
```

For production, omit `--preview` and set `TELL_TAIL_URL=https://tell-tail.dev`.

If a deployment check fails, roll back immediately with `npx wrangler rollback VERSION_ID --env=""` without retagging or republishing a CLI release.
