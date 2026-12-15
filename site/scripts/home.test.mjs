import test from "node:test";
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { gzipSync } from "node:zlib";
import worker from "../worker.mjs";

const tellTailDist = new URL("../dist/", import.meta.url);
const html = readFileSync(new URL("index.html", tellTailDist), "utf8");
const build = JSON.parse(readFileSync(new URL("build-info.json", tellTailDist)));
const homeUrl = (build.preview ? build.tellTail.previewWebsiteUrl : build.tellTail.websiteUrl) + "/";
const guideRoot = build.preview ? "/docs/next/" : "/docs/";
const installer = homeUrl + "install.sh";

test("Tell-Tail 0.8.0 has tt install flow, repository, MIT license, and zero Ding/0.7 leftovers", () => {
  assert.match(html, /href="#install" aria-label="Install Tell-Tail"/);
  assert.doesNotMatch(html, /Create account|>Apache-2\.0<|Ding Labs|href="https:\/\/ding\.ing|21 million|9\.6 MB|tell-tail \./);
  assert.ok(html.includes(`href="${guideRoot}"`));
  assert.ok(html.includes('Created and maintained by <a class="link-accent" href="https://github.com/zuchka">Matt Abrams</a>'));
  assert.ok(html.includes(`href="${build.tellTail.repositoryUrl}/blob/${build.tellTail.releaseRef}/LICENSE"`));
  assert.ok(html.includes(`curl -fsSL ${installer} | bash\n~/.local/bin/tt .`));
  assert.ok(html.includes(`href="${installer}"`));
  assert.ok(html.includes("brew install zuchka/tell-tail/tell-tail"));
  assert.ok(html.includes("cargo install tell-tail --locked"));
  assert.ok(html.includes("tt demo --web --open"));
  assert.ok(html.includes("Open source"));
  assert.ok(html.includes("Runs locally"));
  assert.ok(html.includes("No account"));
  assert.doesNotMatch(html, /\{\{\w+\}\}/);
  assert.doesNotMatch(html, /style="/, "Strict CSP forbids inline style attributes");
});

test("legacy anchors (#install, #use-in-codex) and interactive sections + launch film exist", () => {
  for (const id of ["install", "film", "workbench", "agents", "use-in-codex", "security", "cli", "architecture"]) {
    assert.ok(html.includes(`id="${id}"`), `Missing #${id}`);
  }
  for (const asset of ["launch-film.mp4", "launch-poster.jpg", "launch-film.vtt"]) {
    const raw = readFileSync(new URL("assets/tell-tail/" + asset, tellTailDist));
    const version = createHash("sha256").update(raw).digest("hex").slice(0, 12);
    assert.ok(html.includes(`/assets/tell-tail/${asset}?v=${version}`), `Missing fingerprinted ${asset}`);
  }
  assert.ok(html.includes("You tail your logs. <em>Now tail every agent.</em>"));
  assert.ok(html.includes('<p class="tagline"><code>tail -f</code> for agents.</p>'));
  for (const metric of ["6.62 MiB", "6.41 MiB RSS", "5.42 ms", "24.6k rec/s"]) {
    assert.ok(html.includes(metric), `Missing verified 0.10.0 metric ${metric}`);
  }
  for (const page of ["install/", "agents/", "privacy/", "cli/", "benchmarks/", "web/", "migrating-from-0.7/"]) {
    assert.ok(html.includes(`href="${guideRoot}${page}"`), `Missing link to ${guideRoot}${page}`);
  }
});

test("privacy page documents 0.8.0 6-stage scrubbing, loopback web auth, and purge", () => {
  const policy = readFileSync(new URL("privacy.html", tellTailDist), "utf8");
  assert.match(policy, /6-stage secret/i);
  assert.ok(policy.includes('href="/docs/privacy/"'));
  assert.ok(policy.includes("<code>tt setup claude</code>"));
  assert.ok(policy.includes("<code>tt uninstall --purge</code>"));
  assert.ok(policy.includes("127.0.0.1:0"));
  assert.match(policy, /zero TLS or outbound HTTP client crates/i);
  assert.match(policy, /zero IP addresses/i);
});

test("Tell-Tail is discoverable and has 1200x630 share metadata", () => {
  const sitemap = readFileSync(new URL("sitemap.xml", tellTailDist), "utf8");
  assert.ok(sitemap.includes(`<loc>${homeUrl}</loc>`));
  assert.ok(sitemap.includes(`<loc>${homeUrl}privacy</loc>`));
  assert.match(html, /rel="canonical" href="https:\/\/tell-tail\.dev\/"/);
  assert.ok(html.includes("<title>Tell-Tail — tail -f for agents</title>"));
  assert.ok(html.includes('property="og:description" content="You tail your logs. Now tail every agent.'));
  const image = readFileSync(new URL("assets/tell-tail/monitor-social.png", tellTailDist));
  assert.deepEqual([image.readUInt32BE(16), image.readUInt32BE(20)], [1200, 630]);
  const version = createHash("sha256").update(image).digest("hex").slice(0, 12);
  assert.ok(html.includes(`property="og:image" content="https://tell-tail.dev/assets/tell-tail/monitor-social.png?v=${version}"`));
});

test("homepage supports light/dark themes, fingerprinted assets, and stays well under JS budget", () => {
  assert.ok(html.includes('<meta name="color-scheme" content="light dark">'));
  for (const file of ["home.css", "home.js"]) {
    const path = "assets/tell-tail/" + file;
    const raw = readFileSync(new URL(path, tellTailDist));
    const version = createHash("sha256").update(raw).digest("hex").slice(0, 12);
    assert.ok(html.includes(`"/${path}?v=${version}"`));
    if (file === "home.js") {
      const gz = gzipSync(raw).length;
      assert.ok(gz < 20 * 1024, `home.js gzip size ${gz} bytes should stay under 20 KiB`);
    }
  }
});

test("Worker enforces 301 www apex redirect and 0.7 legacy docs redirects", async () => {
  const www = await worker.fetch(new Request("https://www.tell-tail.dev/docs/install/?from=www"), {});
  assert.equal(www.status, 301);
  assert.equal(www.headers.get("location"), "https://tell-tail.dev/docs/install/?from=www");

  for (const [from, to] of [
    ["/docs/sources/", "/docs/agents/"],
    ["/docs/watch/", "/docs/"],
    ["/docs/servers/", "/docs/mcp/"],
    ["/docs/commands/", "/docs/cli/"],
    ["/docs/dashboard/", "/docs/web/"],
    ["/docs/next/usage/", "/docs/next/cli/"],
    ["/docs/desktop-activity/", "/docs/agents/"],
  ]) {
    const res = await worker.fetch(new Request("https://tell-tail.dev" + from), {});
    assert.equal(res.status, 301, from);
    assert.equal(res.headers.get("location"), "https://tell-tail.dev" + to, from);
  }
});

test("Worker writes strictly aggregate PII-free edge metrics for allowlisted production routes only", async () => {
  const points = [];
  const env = {
    ASSETS: {
      fetch: async req => {
        const path = new URL(req.url).pathname;
        return new Response("ok", { status: path === "/missing" ? 404 : 200 });
      },
    },
    METRICS: {
      writeDataPoint: point => points.push(point),
    },
  };

  // Allowlisted production GET routes record only the normalized route bucket + 1.
  for (const [path, expected] of [
    ["/?utm_source=hn&ref=secret", "home"],
    ["/install.sh", "install.sh"],
    ["/privacy", "privacy"],
    ["/docs/", "docs/index"],
    ["/docs/install/", "docs/install"],
    ["/docs/migrating-from-0.7/", "docs/migrating-from-0.7"],
  ]) {
    points.length = 0;
    const res = await worker.fetch(
      new Request("https://tell-tail.dev" + path, {
        headers: { "User-Agent": "SensitiveAgent/1.0", Cookie: "sid=secret", "CF-Connecting-IP": "1.2.3.4" },
      }),
      env,
    );
    assert.equal(res.status, 200, path);
    assert.deepEqual(points, [{ blobs: [expected], doubles: [1], indexes: [expected] }], path);
  }

  // Non-allowlisted paths, assets, preview docs, HEAD, and 404s emit zero data points.
  points.length = 0;
  for (const req of [
    new Request("https://tell-tail.dev/assets/tell-tail/home.js"),
    new Request("https://tell-tail.dev/docs/next/install/"),
    new Request("https://tell-tail.dev/robots.txt"),
    new Request("https://tell-tail.dev/wp-login.php"),
    new Request("https://tell-tail.dev/missing"),
    new Request("https://tell-tail.dev/install.sh", { method: "HEAD" }),
  ]) {
    await worker.fetch(req, env);
  }
  await worker.fetch(new Request("https://tell-tail.dev/install.sh"), { ...env, PREVIEW: "true" });
  assert.equal(points.length, 0);

  // Metric sink failure must never break delivery.
  const failingEnv = {
    ASSETS: env.ASSETS,
    METRICS: {
      writeDataPoint: () => {
        throw new Error("boom");
      },
    },
  };
  const res = await worker.fetch(new Request("https://tell-tail.dev/install.sh"), failingEnv);
  assert.equal(res.status, 200);
});
