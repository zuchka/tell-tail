// Legacy 0.7 documentation slugs mapped cleanly to 0.8 guides.
const LEGACY_DOCS = {
  sources: "agents/",
  watch: "",
  workspaces: "agents/",
  "desktop-activity": "agents/",
  "plugin-tracing": "agents/",
  servers: "mcp/",
  logs: "cli/",
  commands: "cli/",
  usage: "cli/",
  metrics: "cli/",
  parsing: "cli/",
  alerts: "cli/",
  demo: "cli/",
  "log-formats": "cli/",
  monitoring: "cli/",
  "apple-unified": "cli/",
  output: "cli/",
  snapshots: "cli/",
  "log-sources": "cli/",
  dashboard: "web/",
  "web-server": "web/",
  "web-frames": "web/",
  history: "",
  reliability: "",
  incidents: "",
  doctor: "cli/",
  operations: "",
  troubleshooting: "",
};

function legacyDocsRedirect(url) {
  const m = url.pathname.match(/^\/docs\/(next\/)?([a-z0-9-]+)(?:\/|\/index\.html)?$/);
  if (!m) return null;
  const [, channel = "", slug] = m;
  if (!Object.hasOwn(LEGACY_DOCS, slug)) return null;
  const target = new URL(url.href);
  target.pathname = `/docs/${channel}${LEGACY_DOCS[slug]}`;
  return target;
}

export default {
  async fetch(request, env) {
    const url = new URL(request.url);
    if (url.hostname === "www.tell-tail.dev") {
      url.host = "tell-tail.dev";
      url.protocol = "https:";
      return Response.redirect(url, 301);
    }
    const moved = legacyDocsRedirect(url);
    if (moved) {
      return Response.redirect(moved, 301);
    }
    if (env.PREVIEW !== "true") return env.ASSETS.fetch(request);
    if (url.pathname === "/robots.txt") {
      return new Response("User-agent: *\nDisallow: /\n", {
        headers: { "Content-Type": "text/plain" },
      });
    }
    const asset = await env.ASSETS.fetch(request);
    const response = new Response(asset.body, asset);
    response.headers.set("X-Robots-Tag", "noindex, follow");
    return response;
  },
};
