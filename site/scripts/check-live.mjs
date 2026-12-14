import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import release from "../release.json" with { type: "json" };
import worker from "../worker.mjs";

const preview = process.argv.includes("--preview");
const host = preview ? release.previewWebsiteUrl : release.websiteUrl;
const local = process.argv.indexOf("--local");
const origin = local === -1 ? host : process.argv[local + 1];
const base = new URL("../dist/", import.meta.url);
const digest = data => createHash("sha256").update(data).digest("hex");
const expected = JSON.parse(readFileSync(new URL("build-info.json", base)));
assert.equal(expected.preview, preview);

// Verify www -> apex 301
const redirect = "https://www.tell-tail.dev/docs/install/?from=www";
const moved = preview || local !== -1
  ? await worker.fetch(new Request(redirect), {})
  : await fetch(redirect, { redirect: "manual" });
assert.equal(moved.status, 301);
assert.equal(moved.headers.get("location"), release.websiteUrl + "/docs/install/?from=www");

// Verify legacy 0.7 docs 301 redirect via live/local Worker
for (const [legacyFrom, legacyTo] of [
  ["/docs/sources/", "/docs/agents/"],
  ["/docs/servers/", "/docs/mcp/"],
  ["/docs/dashboard/", "/docs/web/"],
]) {
  const res = await fetch(origin + legacyFrom, { redirect: "manual", signal: AbortSignal.timeout(20000) });
  assert.equal(res.status, 301, legacyFrom);
  assert.equal(new URL(res.headers.get("location"), origin).pathname, legacyTo, legacyFrom);
}

for (const path of [
  "/",
  "/privacy",
  "/install.sh",
  "/build-info.json",
  "/sitemap.xml",
  "/robots.txt",
  "/assets/tell-tail/monitor-social.png",
  "/assets/tell-tail/launch-poster.jpg",
  "/assets/tell-tail/launch-film.vtt",
  "/docs/",
  "/docs/next/",
  "/docs/install/",
  "/docs/next/install/",
  "/docs/agents/",
  "/docs/benchmarks/",
  "/docs/build-info.json",
  "/docs/next/build-info.json",
]) {
  const response = await fetch(origin + path, { signal: AbortSignal.timeout(20000) });
  assert.equal(response.status, 200, path);
  const headers = response.headers;
  if ((preview && path !== "/robots.txt") || path.startsWith("/docs/next/")) {
    assert.match(headers.get("x-robots-tag") || "", /noindex/, path);
  }
  if (path === "/") {
    assert.equal(headers.get("x-content-type-options"), "nosniff");
    assert.match(headers.get("content-security-policy") || "", /frame-ancestors 'none'/);
    const html = await response.text();
    assert.ok(html.includes(`rel="canonical" href="${release.websiteUrl}/"`));
    assert.ok(html.includes(host + "/install.sh") && html.includes("tt .</code>"));
  } else if (path.endsWith("build-info.json")) {
    assert.deepEqual(await response.json(), JSON.parse(readFileSync(new URL(path.slice(1), base))), path);
  } else if (path === "/install.sh" || path.endsWith(".png") || path.endsWith(".jpg") || path.endsWith(".vtt")) {
    assert.equal(digest(Buffer.from(await response.arrayBuffer())), digest(readFileSync(new URL(path.slice(1), base))), path);
  } else if (path === "/sitemap.xml") {
    assert.ok((await response.text()).includes(`<loc>${host}/</loc>`));
  } else if (path === "/robots.txt") {
    assert.match(headers.get("content-type") || "", /^text\/plain(?:;|$)/i, path);
    const rules = preview ? "User-agent: *\nDisallow: /\n" : readFileSync(new URL("robots.txt", base), "utf8");
    assert.equal(await response.text(), rules, path);
  } else if (path.endsWith("install/")) {
    assert.ok((await response.text()).includes(host + "/install.sh"), path);
  } else {
    assert.match(headers.get("content-type") || "", /text\/html/, path);
  }
}
console.log("Verified", origin, expected.source, release.version);
