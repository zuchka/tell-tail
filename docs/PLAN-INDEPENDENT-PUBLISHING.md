# Independent Tell-Tail publishing

December 8, 2026 · Proposed migration

A Tell-Tail maintainer should be able to change the installer, publish
the website and guides, and ship Homebrew updates without access to
Ding. A Ding deployment should have no way to overwrite Tell-Tail.
Keep the existing public URLs and the published 0.7.0 binaries.

## How we got here

[Ding PR 87](https://github.com/ding-labs/ding/pull/87) added a product
page and hosted the guides under Ding’s domains. [PR 92](https://github.com/ding-labs/ding/pull/92)
moved them to `tell-tail.dev` and a dedicated Worker. The same Website
workflow still deploys both products. [PR 98](https://github.com/ding-labs/ding/pull/98)
added the installer to that build so the download links and the installer
would use one release version. Today even a PATH fix crosses repositories.

## What moves

The [Ding snapshot](https://github.com/ding-labs/ding/tree/74d0dc05110d88bbff1a2dd888a998b3e7ff717a)
has 82 tracked paths named for Tell-Tail and 16 other files with direct
references. Shared build inputs also need review. The other active dependency
is the [Ding Homebrew tap](https://github.com/ding-labs/homebrew-tap/tree/692bee89c9be20133920407e51010b59896f5981).

| Today | Destination and work |
| --- | --- |
| Ding’s `workers/tell-tail/` | Put the installer, Worker entry point, production and preview configuration in `site/` in `zuchka/tell-tail`. |
| `workers/website/site/tell-tail/` and `design/assets/tell-tail/` | Move the homepage, privacy page, scripts, screenshots, frames, logo and social image. Bring over the design tokens each page uses and preserve attribution. |
| `content/tell-tail.json`, `content/tell-tail/` and `scripts/web/` | Move the release manifest, docs builder, hooks, styling, tables and tests. Use Tell-Tail’s existing guides and reference files. Preserve legacy inputs in Tell-Tail for any old revisions that still need them. |
| Shared website build, MkDocs configuration, overrides, CSS and browser checks | Extract only the needed templates, dependencies, headers, metadata, link checks, image checks, accessibility checks and copy tests. Run them from a clean Tell-Tail checkout. |
| `ding-labs/homebrew-tap` | Move `tell-tail.rb` and its import workflow to a dedicated tap, proposed as `zuchka/homebrew-tell-tail`. Leave Ding’s formula and bottle workflow in place. |

The CLI, GitHub releases, crate, formula template and guide sources already
live with Tell-Tail. The [plugin catalog](https://github.com/zuchka/tell-tail-plugins)
has its own version. Keep the existing artifact hashes and release evidence.

## Sequence and acceptance checks

1. **Build in Tell-Tail.** Port the locally tested PATH fix with the site.
   Keep the installer and links tied to the same published tag. Build stable
   and preview guides from explicit revisions and verify both `build-info.json`
   files. Build everything with no Ding checkout or credentials. Compare
   the output with production, allowing the reviewed install changes.
2. **Test an isolated preview.** Give the new workflow its own deployment
   credentials and target a separate preview Worker. Check the apex, www
   redirect, `/privacy`, `/install.sh`, `/docs/`, `/docs/next/`, screenshots,
   canonical links, sitemap, security headers and preview indexing controls.
   At desktop and mobile widths copy the actual install block. Exercise that
   preview’s installer in empty Mac zsh and Bash homes and unprivileged
   Linux. Verify checksums, immediate `tell-tail .`, remembered selections,
   a new Mac login, repeat installation and a corrupt download. Keep the
   old piped installer usable. Confirm the new installer is served before
   pointing public instructions at it.
3. **Hand off deployment.** Record the last good Worker version and artifact.
   Check the Cloudflare account, zone, worker routes, token scope and queued
   jobs. Disable Ding’s Tell-Tail deployment and remove its live Tell-Tail
   publication checks before enabling the new production writer. Restrict
   Ding credentials so they cannot update Tell-Tail. If both projects must
   share an account-wide permission, isolate the account or deployment
   access before claiming that separation. Reuse `tell-tail-site` and its
   existing domains when possible. Repeat the preview checks on public HTTPS.
   If they fail, restore the previous artifact and its matching instructions
   from the single active publisher.
4. **Move Homebrew.** Test the existing formula in the new tap against the
   published archives. Update the [release workflow](../.github/workflows/release.yml),
   [dispatch helper](../scripts/release_publish.py), release environment
   token, [runbook](RELEASING.md) and install examples together. Test a
   clean install and an upgrade from the old tap. Coordinate the formula
   removal with [Homebrew’s migration mapping](https://docs.brew.sh/Migrating-A-Formula-To-A-Tap).
   Retire the old importer and revoke its access after verification.
5. **Remove the remaining Ding copies.** Delete the dedicated files and
   remove the shared build steps, artifact uploads, docs navigation, product
   promotion, tests and cross-site checks. Move old Ding page, asset and
   docs redirects to edge rules, preserving paths and queries. Test the old
   links before deleting the Worker redirects. Remove obsolete preview
   assets and review retained build artifacts. Preserve Git history.

## Definition of done

- Both projects build, test and deploy independently. A Ding-only deployment
  leaves the Tell-Tail Worker version unchanged. A Tell-Tail-only deployment
  leaves Ding unchanged.
- Check tracked filenames and search both Ding repositories for
  `tell-tail`, `tell_tail` and `telltail`, ignoring case. Check generated
  artifacts and workflow permissions separately. No active Tell-Tail
  source, assets, release pins, publishing jobs or secrets remain in Ding.
- Keep only the old tap’s migration entry while users still need it. Literal
  zero references requires retiring that entry and accepting the effect on
  old installs. Record that decision separately. Historical commits and
  previously published releases remain intact.
