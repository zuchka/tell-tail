# Independent Tell-Tail publishing

December 8, 2026 · [Cutover record](#cutover-record)

Tell-Tail maintainers can change the installer, publish the website and
guides, and ship Homebrew updates without access to Ding. The two
publishers use separate credentials. Public URLs and the published 0.7.0
binaries are unchanged.

## Cutover record

The [initial Tell-Tail deployment](https://github.com/zuchka/tell-tail/commit/b2e4e8bd15a7047251c389a2e506a7f7330b0da5)
kept the 0.7.0 archives and both public hostnames. The stable and preview
guides use [the same tested instructions](https://github.com/zuchka/tell-tail/commit/76381da8337811f51a8851a967480a6f2a7a355a).
Use the [site runbook](../site/README.md) for future changes and rollback.

- [Ding website](https://github.com/ding-labs/ding/actions/runs/48205025515)
  and [docs](https://github.com/ding-labs/ding/actions/runs/48205025438)
  deployed `f0e5afd` with Tell-Tail still at `74658417-db47-4534-b758-4854026816fe`.
  The installer went live first in `5d9fac2f-5bb0-4f48-9a14-12eecb7590e0`.
  That version preserves the old copy block and accepts both invocation styles.
- [Access checks](https://github.com/zuchka/tell-tail/actions/runs/48204468786)
  confirmed each main-only environment could read just its own Worker of
  the two. The Ding publisher retains only its four Workers and its zone.
  The [tap dispatch](https://github.com/zuchka/homebrew-tell-tail/actions/runs/48204659436)
  exercised the replacement release credential without changing the formula.
  Rotate the tap credential before December 6, 2027.
- The [independent tap](https://github.com/zuchka/homebrew-tell-tail/actions/runs/48192643242)
  tested the archives on Apple Silicon and both Linux architectures. An
  isolated Homebrew installation passed a clean install and an upgrade
  from 0.6.0 in the old tap. The old name resolved to the new 0.7.0 keg.
  Keep [the forwarding entry](https://github.com/ding-labs/homebrew-tap/blob/6a5e28c8617a0a7d3f60bb0dc82dce6cc9a83b12/tap_migrations.json)
  for existing users. It was the sole match across all seven Ding default
  branches and the published Pages tree. History and previously uploaded
  build artifacts retain their existing lifecycle.
- The two Ding production artifacts and both refreshed preview artifacts
  contained only Ding site and docs files. Eleven redirect checks covered
  www, old product paths, assets, both guide channels and query strings.
  The Tell-Tail publication left both Ding production versions unchanged.
- All 314 files from the [first production build](https://github.com/zuchka/tell-tail/actions/runs/48205808485)
  matched a clean local build. Its post-deploy check expected HTML for
  the correctly served plain-text robots file. The [corrected check](https://github.com/zuchka/tell-tail/commit/998e9c9b551e1ac179b9167905a90d9164514203) passed
  against the deployed site and runs against both local Worker configurations
  before publication. The public browser suite passed all 48 combinations
  of pages, themes and widths.
- At 360 and 1240 pixels, the copied public block installed 0.7.0 and
  launched `tell-tail .` in empty Apple Silicon zsh and Bash homes and
  unprivileged ARM64 Linux Bash. Discovery, selected log events, ignored
  logs, restart and selection edits passed. Both Mac shells retained PATH
  and the edited choices at the next login. New files stayed unselected.
  Reinstalling left one profile entry. The piped command still worked.
  Automated tests rejected a corrupt archive without replacing the binary.

## How we got here

[Ding PR 87](https://github.com/ding-labs/ding/pull/87) added a product
page and hosted the guides under Ding’s domains. [PR 92](https://github.com/ding-labs/ding/pull/92)
moved them to `tell-tail.dev` and a dedicated Worker. The same Website
workflow then deployed both products. [PR 98](https://github.com/ding-labs/ding/pull/98)
added the installer to that build so the download links and the installer
would use one release version. Even a PATH fix required changes in both repositories.

## Original migration plan

The [Ding snapshot](https://github.com/ding-labs/ding/tree/74d0dc05110d88bbff1a2dd888a998b3e7ff717a)
has 82 tracked paths named for Tell-Tail and 16 other files with direct
references. Shared build inputs also need review. The other dependency
was the [Ding Homebrew tap](https://github.com/ding-labs/homebrew-tap/tree/692bee89c9be20133920407e51010b59896f5981).

| Before migration | Destination and work |
| --- | --- |
| Ding’s `workers/tell-tail/` | Put the installer, Worker entry point, production and preview configuration in `site/` in `zuchka/tell-tail`. |
| `workers/website/site/tell-tail/` and `design/assets/tell-tail/` | Move the homepage, privacy page, scripts, screenshots, frames, logo and social image. Bring over the design tokens each page uses and preserve attribution. |
| `content/tell-tail.json`, `content/tell-tail/` and `scripts/web/` | Move the release manifest, docs builder, hooks, styling, tables and tests. Use Tell-Tail’s existing guides and reference files. Preserve legacy inputs in Tell-Tail for any old revisions that still need them. |
| Shared website build, MkDocs configuration, overrides, CSS and browser checks | Extract only the needed templates, dependencies, headers, metadata, link checks, image checks, accessibility checks and copy tests. Run them from a clean Tell-Tail checkout. |
| `ding-labs/homebrew-tap` | Move `tell-tail.rb` and its import workflow to a dedicated tap, `zuchka/homebrew-tell-tail`. Leave Ding’s formula and bottle workflow in place. |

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
