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

const METRIC_DOC_GUIDES = new Set([
  "install",
  "agents",
  "mcp",
  "cli",
  "web",
  "privacy",
  "benchmarks",
  "migrating-from-0.7",
]);

export function metricRoute(pathname) {
  if (pathname === "/" || pathname === "/index.html") return "home";
  if (pathname === "/install.sh") return "install.sh";
  if (pathname === "/privacy" || pathname === "/privacy/" || pathname === "/privacy.html") {
    return "privacy";
  }
  if (pathname === "/docs" || pathname === "/docs/" || pathname === "/docs/index.html") {
    return "docs/index";
  }
  const docMatch = pathname.match(/^\/docs\/([a-z0-9.-]+)(?:\/|\/index\.html)?$/);
  if (docMatch && METRIC_DOC_GUIDES.has(docMatch[1])) {
    return `docs/${docMatch[1]}`;
  }
  return null;
}

function recordEdgeMetric(env, request, url, response) {
  if (env?.PREVIEW === "true" || typeof env?.METRICS?.writeDataPoint !== "function") return;
  if (request.method !== "GET" || response.status < 200 || response.status >= 300) return;
  const route = metricRoute(url.pathname);
  if (!route) return;
  try {
    // Strictly aggregate route counter: zero IP, cookies, user-agent, or query strings.
    env.METRICS.writeDataPoint({
      blobs: [route],
      doubles: [1],
      indexes: [route],
    });
  } catch {
    // Edge metrics must never disrupt site or installer delivery.
  }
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
    if (env?.PREVIEW !== "true") {
      const response = await env.ASSETS.fetch(request);
      recordEdgeMetric(env, request, url, response);
      return response;
    }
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
