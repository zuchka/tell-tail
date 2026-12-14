import {
  readFileSync,
  writeFileSync,
  rmSync,
  cpSync,
} from "node:fs";
import { execFileSync } from "node:child_process";
import { gzipSync } from "node:zlib";
import { createHash } from "node:crypto";
import "./install.mjs";
import tellTail from "../release.json" with { type: "json" };
import { escapeHtml as e } from "./html.mjs";

const base = new URL("../", import.meta.url);
const out = new URL("dist/", base);
const preview = process.argv.includes("--preview");
const tellTailHome = (preview ? tellTail.previewWebsiteUrl : tellTail.websiteUrl) + "/";
const source = execFileSync("git", ["rev-parse", "HEAD"], { cwd: base, encoding: "utf8" }).trim();
const assetVersion = path => createHash("sha256").update(readFileSync(path)).digest("hex").slice(0, 12);
const tellTailSocialUrl = "/assets/tell-tail/monitor-social.png?v=" + assetVersion(new URL("assets/tell-tail/monitor-social.png", base));
const tellTailFilmUrl = "/assets/tell-tail/launch-film.mp4?v=" + assetVersion(new URL("assets/tell-tail/launch-film.mp4", base));
const tellTailPosterUrl = "/assets/tell-tail/launch-poster.jpg?v=" + assetVersion(new URL("assets/tell-tail/launch-poster.jpg", base));
const tellTailCaptionsUrl = "/assets/tell-tail/launch-film.vtt?v=" + assetVersion(new URL("assets/tell-tail/launch-film.vtt", base));

const assets = new URL("assets/", out);
rmSync(assets, { recursive: true, force: true });
cpSync(new URL("assets/", base), assets, { recursive: true });
function tellTailAsset(name, sources) {
  const dest = new URL("tell-tail/" + name, assets);
  const content = sources.map(file => readFileSync(new URL("home/" + file, base), "utf8")).join("\n");
  if (name.endsWith(".js") && gzipSync(content).length > 50 * 1024)
    throw new Error("Tell-Tail JavaScript exceeds the 50 KiB gzip budget");
  writeFileSync(dest, content);
  return "/assets/tell-tail/" + name + "?v=" + assetVersion(dest);
}
const tellTailStyleUrl = tellTailAsset("home.css", ["style.css"]);
const tellTailScriptUrl = tellTailAsset("home.js", ["home.js"]);
cpSync(new URL("home/privacy.html", base), new URL("privacy.html", out));

const values = {
  tellTailInstaller: tellTailHome + "install.sh",
  tellTailDocsUrl: preview ? "/docs/next/" : "/docs/",
  tellTailVersion: e(tellTail.version),
  tellTailRelease: e(tellTail.releaseRef),
  tellTailRepositoryUrl: tellTail.repositoryUrl,
  tellTailFilmUrl,
  tellTailPosterUrl,
  tellTailCaptionsUrl,
};
const body = readFileSync(new URL("home/index.html", base), "utf8").replace(
  /\{\{(\w+)\}\}/g, (_, key) => {
    if (!Object.hasOwn(values, key)) throw new Error(`Unknown template value ${key}`);
    return values[key];
  },
);
const title = "Tell-Tail — tail -f for agents";
const description = "You tail your logs. Now tail every agent. Watch Codex, Claude Code, Antigravity, Cursor, OpenCode, Hermes, Pi, MCP servers, and local app logs in one searchable SQLite flight recorder.";
const ogAlt = `You tail your logs. Now tail every agent. Tell-Tail v${tellTail.version} — single Rust binary with live Watch TUI, Web UI, 6-pass secret scrubbing, and SQLite FTS5.`;
const canonical = tellTail.websiteUrl + "/";
const html = `<!doctype html><html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><meta name="color-scheme" content="light dark"><title>${title}</title><meta name="description" content="${e(description)}"><link rel="canonical" href="${canonical}"><meta property="og:title" content="${title}"><meta property="og:description" content="${e(description)}"><meta property="og:type" content="website"><meta property="og:url" content="${canonical}"><meta property="og:image" content="${tellTail.websiteUrl + tellTailSocialUrl}"><meta property="og:image:alt" content="${e(ogAlt)}"><meta name="twitter:card" content="summary_large_image">${preview ? '<meta name="robots" content="noindex,follow">' : ""}<link rel="icon" href="/assets/tell-tail/logo.svg" type="image/svg+xml"><link rel="stylesheet" href="/assets/tokens.css"><link rel="stylesheet" href="${tellTailStyleUrl}"><script src="${tellTailScriptUrl}" defer></script></head><body>${body}</body></html>`;
writeFileSync(new URL("index.html", out), html);
writeFileSync(new URL("build-info.json", out), JSON.stringify({ source, tellTail, preview }, null, 2) + "\n");
cpSync(new URL("LICENSE", base), new URL("LICENSE.txt", out));
cpSync(new URL("NOTICE", base), new URL("NOTICE.txt", out));
const landingCsp = "default-src 'self'; img-src 'self' data:; style-src 'self'; script-src 'self' https://static.cloudflareinsights.com; object-src 'none'; frame-ancestors 'none'; base-uri 'none'";
writeFileSync(new URL("sitemap.xml", out),
  `<?xml version="1.0" encoding="UTF-8"?><urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9"><url><loc>${tellTailHome}</loc></url><url><loc>${tellTailHome}privacy</loc></url></urlset>\n`);
writeFileSync(new URL("robots.txt", out),
  `User-agent: *\nAllow: /\nDisallow: /docs/next/\nSitemap: ${tellTailHome}sitemap.xml\nSitemap: ${tellTailHome}docs/sitemap.xml\n`);
writeFileSync(new URL("_headers", out),
  `/*\n  X-Content-Type-Options: nosniff\n  Referrer-Policy: strict-origin-when-cross-origin\n  X-Frame-Options: DENY\n/\n  Content-Security-Policy: ${landingCsp}\n/assets/*\n  Cache-Control: public, max-age=3600\n/install.sh\n  Content-Type: text/plain; charset=utf-8\n/docs/next/*\n  X-Robots-Tag: noindex, follow\n`);
writeFileSync(new URL("404.html", out),
  '<!doctype html><html lang="en"><meta charset="utf-8"><title>Page not found · Tell-Tail</title><h1>Page not found</h1><p><a href="/">Tell-Tail home</a> · <a href="/docs/">Documentation</a></p></html>');
