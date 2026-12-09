# Publishing tell-tail.dev

The Worker serves the landing page, installer, privacy page, stable guides
and preview guides together. A full clone of this repository supplies both
pinned revisions. Keep `release.json` in sync with the published native
archives. The build only needs Node 24, Python 3.11 and Git history.
The hosted guide pages come from `docs/guides/` at each pin. The `legacy/`
directory supplies snapshots without that bundle.

## Build and test

Run from this directory. Browser checks start a local Worker. Their report
and screenshots go to `work/site/browser/` at the repository root.

```sh
npm ci
python3.11 -m venv .venv
source .venv/bin/activate
python -m pip install -r requirements.txt
npx playwright install chromium
npm run build
npm test
npm run check:browser
npx wrangler deploy --dry-run --env=""
```

For the public, unindexed sandbox use `npm run build:preview` and pass
`--env preview` to Wrangler. It targets `tell-tail-site-preview` without
custom domains. Its copy buttons must fetch the preview installer.
The production Worker `tell-tail-site` serves the apex and redirects www.

## Deploy and verify

Use the **Tell-Tail website** workflow on main. Select preview first.
The checked artifact is the deployment input. Each deployment environment
(`site-preview` and `site-production`) should hold a separate
`CLOUDFLARE_API_TOKEN` scoped to its Worker. Keep both environments
restricted to main. Enable automatic production deployments only after
verification by setting the repository variable `SITE_AUTO_DEPLOY` to
`true`. A push otherwise builds and tests the site without deploying it.

An authenticated maintainer can also publish a tested build from this
directory. Record the last good version with `npx wrangler deployments list`
and keep the matching site artifact. Run `npx wrangler deploy --env preview`
for the sandbox or `npx wrangler deploy --env=""` for production. Allow
the new assets to propagate and run the matching checks below.

```sh
node scripts/check-live.mjs --preview
TELL_TAIL_URL=https://tell-tail-site-preview.zuchka.workers.dev npm run check:browser
```

For production, omit `--preview` and set `TELL_TAIL_URL=https://tell-tail.dev`.
Compare the two guide source SHAs, release tag, installer bytes, cache
headers and www redirect. The live check compares with the local build
or downloaded artifact. Copy the commands at desktop and mobile widths.
In a disposable home with only system directories on PATH, run them in
Mac zsh, Mac Bash and Linux Bash. Select a log and quit. Check the next
launch, changing the selection, and a new Mac login. Never point a
current-shell install command at an older, pipe-only script.

If validation fails, pause automatic publication, restore the last good
version with `npx wrangler rollback VERSION_ID --env=""`, and repeat the
public checks against its saved artifact. Restore matching quickstart
instructions whenever installer compatibility changes. Do not retag or
republish a CLI release to fix a website deployment.
