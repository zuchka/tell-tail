import { existsSync, readFileSync } from "node:fs";
import tellTail from "../release.json" with { type: "json" };
const site = new URL("../dist/", import.meta.url);
const build = JSON.parse(readFileSync(new URL("build-info.json", site)));
const installer = (build.preview ? tellTail.previewWebsiteUrl : tellTail.websiteUrl) + "/install.sh";
const tellTailGuides = [
  "install", "watch", "commands", "history", "servers", "reliability", "doctor",
  "incidents", "logs", "metrics", "parsing", "alerts", "privacy", "troubleshooting",
];
// Links in released clients and older instructions may have no inbound links in today's site.
const bookmarks = {
  "": ["install", "explore-ai-activity", "inspect-desktop-mcp-logs", "your-first-log-stream", "go-further"],
  "usage/": ["install-and-try-it", "ai-activity", "mcp-diagnostics", "webhook-alerts", "tool-call-tracing"],
  "desktop-activity/": ["investigate-reliability", "investigate-reliability-unreleased",
    "save-and-reopen-a-frozen-incident", "saved-reliability-history", "workspace-context-and-codex-cli-history",
    "diagnose-collection-with-doctor"],
  "plugin-tracing/": ["persistent-macos-setup", "local-call-inspection"],
  "mcp/": ["supported-sources", "cli-options"],
};
for (const [path, ref] of [["docs/", tellTail.docsRef], ["docs/next/", tellTail.previewRef]]) {
  for (const asset of ["index.html", "mcp/index.html", "reliability.ndjson", "search/search_index.json"]) {
    if (!existsSync(new URL(path + asset, site))) throw new Error("Missing Tell-Tail asset: " + path + asset);
  }
  const channel = new URL(path, site);
  for (const [slug, anchors] of Object.entries(bookmarks)) {
    const html = readFileSync(new URL(slug + "index.html", channel), "utf8");
    for (const anchor of anchors) {
      if (!html.includes(`id="${anchor}"`)) throw new Error(`Missing bookmark: ${path}${slug}#${anchor}`);
    }
  }
  const preview = path === "docs/next/";
  const guides = preview ? [...tellTailGuides, "sources"] : tellTailGuides;
  const install = readFileSync(new URL("install/index.html", channel), "utf8");
  if (!install.includes(installer)) throw new Error("Installation points to the wrong Worker");
  if (preview && !install.includes(ref)) throw new Error("Preview install instructions must use the pinned revision");
  for (const slug of ["", ...guides]) {
    const file = new URL(slug ? slug + "/index.html" : "index.html", channel);
    const html = readFileSync(file, "utf8");
    const shots = [...html.matchAll(/<figure class="shot">.*?<img [^>]*src="([^"]+)"[^>]*>.*?<figcaption>[^<]+<\/figcaption>/g)];
    if (!shots.length) throw new Error(`Missing captioned example on ${path}${slug}`);
    for (const [, src] of shots) {
      if (!existsSync(new URL(src, file))) throw new Error(`Missing product screenshot: ${src}`);
    }
  }
  const info = JSON.parse(readFileSync(new URL(path + "build-info.json", site), "utf8"));
  if (info.source !== ref || info.version !== tellTail.version || info.channel !== (preview ? "preview" : "stable"))
    throw new Error("Tell-Tail documentation source drift; rebuild docs");
}
