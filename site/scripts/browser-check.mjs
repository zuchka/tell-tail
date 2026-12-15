import { chromium } from "playwright";
import AxeBuilder from "@axe-core/playwright";
import { execFileSync, spawn } from "node:child_process";
import { mkdir, readFile, writeFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";
import { createServer } from "node:net";
import assert from "node:assert/strict";
import { checkTellTailGuides } from "./tell-tail-guides.mjs";
import { assertSharedDesign } from "./design.mjs";

const root = new URL("../", import.meta.url);
const artifacts = new URL("../work/site/browser/", root);
await mkdir(artifacts, { recursive: true });
const children = [];

async function freePort() {
  const s = createServer();
  await new Promise((r) => s.listen(0, "127.0.0.1", r));
  const p = s.address().port;
  await new Promise((r) => s.close(r));
  return p;
}

async function serve(surface, existing) {
  if (existing) return existing;
  const { preview } = JSON.parse(await readFile(new URL("dist/build-info.json", root), "utf8"));
  const port = await freePort();
  const child = spawn(
    process.execPath,
    [
      fileURLToPath(new URL("node_modules/wrangler/bin/wrangler.js", root)),
      "dev",
      "--local",
      "--env", preview ? "preview" : "",
      "--ip", "127.0.0.1",
      "--port", String(port),
      "--inspector-port", "0",
    ],
    {
      cwd: root,
      detached: process.platform !== "win32",
      env: { ...process.env, WRANGLER_SEND_METRICS: "false" },
      stdio: ["ignore", "pipe", "pipe"],
    },
  );
  children.push(child);
  let logs = "";
  child.stdout.on("data", (d) => (logs += d));
  child.stderr.on("data", (d) => (logs += d));
  const url = `http://127.0.0.1:${port}`;
  for (let i = 0; i < 120; i++) {
    if (child.exitCode !== null) throw new Error(`${surface} preview exited: ${logs}`);
    try {
      if ((await fetch(url)).ok) break;
    } catch {}
    if (i === 119) throw new Error(`${surface} preview did not start: ${logs}`);
    await new Promise((r) => setTimeout(r, 500));
  }
  execFileSync(process.execPath, [
    fileURLToPath(new URL("scripts/check-live.mjs", root)),
    "--local", url, ...(preview ? ["--preview"] : []),
  ], { stdio: "inherit" });
  return url;
}

let browser;
const report = { pages: [], errors: [], checks: [], performance: [] };
try {
  const tellTail = await serve("tell-tail", process.env.TELL_TAIL_URL);
  browser = await chromium.launch({
    headless: true,
    ...(process.env.PLAYWRIGHT_CHROMIUM_EXECUTABLE
      ? { executablePath: process.env.PLAYWRIGHT_CHROMIUM_EXECUTABLE }
      : {}),
  });
  const routes = [
    ["tell-tail", tellTail + "/"],
    ["tell-tail-docs", tellTail + "/docs/"],
    ["tell-tail-agents-docs", tellTail + "/docs/agents/"],
    ["tell-tail-mcp-docs", tellTail + "/docs/mcp/"],
    ["tell-tail-benchmarks-docs", tellTail + "/docs/benchmarks/"],
    ["tell-tail-preview-docs", tellTail + "/docs/next/"],
  ];
  for (const theme of ["light", "dark"]) {
    for (const width of [360, 768, 1024, 1440]) {
      const context = await browser.newContext({
        viewport: { width, height: 1000 },
        colorScheme: theme,
        reducedMotion: "reduce",
      });
      for (const [name, url] of routes) {
        const page = await context.newPage();
        page.on("pageerror", (error) => report.errors.push(`${name}: ${error.message}`));
        page.on("console", (msg) => {
          if (msg.type() === "error") report.errors.push(`${name}/${theme}/${width} console.error: ${msg.text()}`);
        });
        const response = await page.goto(url, { waitUntil: "networkidle" });
        assert.equal(response.status(), 200);
        if (name === "tell-tail") {
          assert.equal(await page.locator("h1").textContent(), "You tail your logs. Now tail every agent.");
          assert.equal(await page.locator(".tagline").textContent(), "tail -f for agents.");
          assert.equal(await page.evaluate(() => getComputedStyle(document.documentElement).colorScheme), "light dark");
        }
        await assertSharedDesign(page, name === "tell-tail" ? "tell-tail" : "tell-tail-docs");
        const overflow = await page.evaluate(() => document.documentElement.scrollWidth > innerWidth + 1);
        if (overflow) report.errors.push(`${name}/${theme}/${width}: horizontal page overflow`);
        if (width === 360 || width === 1440) {
          const accessibility = await new AxeBuilder({ page }).analyze();
          for (const violation of accessibility.violations.filter((v) => ["serious", "critical"].includes(v.impact))) {
            report.errors.push(`${name}/${theme}/${width}: ${violation.id} ${violation.nodes.map((n) => n.target.join(" ")).join(", ")}`);
          }
          await page.screenshot({
            path: fileURLToPath(new URL(`${name}-${theme}-${width}.png`, artifacts)),
            fullPage: true,
          });
        }
        report.pages.push({ name, theme, width, status: response.status() });
        await page.close();
      }
      await context.close();
    }
  }
  await checkTellTail(browser, tellTail);
  await checkTellTailGuides(browser, tellTail);
  assert.deepEqual(report.errors, []);
  console.log(
    `Passed ${report.pages.length} page/theme/viewport checks; accessibility, search, routing, and interactions. Screenshots: ${fileURLToPath(artifacts)}`,
  );
} finally {
  await writeFile(new URL("report.json", artifacts), JSON.stringify(report, null, 2));
  await browser?.close();
  for (const child of children) {
    try {
      process.platform === "win32" ? child.kill() : process.kill(-child.pid, "SIGTERM");
    } catch {}
  }
}

async function checkTellTail(browser, origin) {
  const page = await browser.newPage({ viewport: { width: 1280, height: 900 }, colorScheme: "light", reducedMotion: "reduce" });
  await page.goto(origin + "/");
  await page.evaluate(() => {
    Object.defineProperty(navigator, "clipboard", {
      configurable: true,
      value: { writeText: async text => { window.copied = text; } },
    });
  });

  // 1. Theme toggle persists across reload
  await page.locator("#theme-toggle").click();
  assert.equal(await page.evaluate(() => document.documentElement.dataset.theme), "dark");
  await page.reload();
  assert.equal(await page.evaluate(() => document.documentElement.dataset.theme), "dark");
  await page.locator("#theme-toggle").click();
  assert.equal(await page.evaluate(() => document.documentElement.dataset.theme), "light");

  // Re-mock clipboard after reload
  await page.evaluate(() => {
    Object.defineProperty(navigator, "clipboard", {
      configurable: true,
      value: { writeText: async text => { window.copied = text; } },
    });
  });

  // 2. Multi-method install tabs + keyboard nav + copy fallback
  await page.locator("#tab-curl").focus();
  await page.locator("#tab-curl").press("ArrowRight");
  assert.ok((await page.locator("#install-code").textContent()).includes("brew install zuchka/tell-tail/tell-tail"));
  await page.locator("#tab-cargo").click();
  assert.ok((await page.locator("#install-code").textContent()).includes("cargo install tell-tail --locked"));
  await page.locator("#hero-copy-btn").click();
  assert.equal(await page.evaluate(() => window.copied), await page.locator("#install-code").textContent());
  await page.evaluate(() => Object.defineProperty(navigator, "clipboard", { configurable: true, value: undefined }));
  await page.locator("#hero-copy-btn").click();
  assert.equal(await page.evaluate(() => getSelection().toString()), await page.locator("#install-code").textContent());

  // Re-mock clipboard for workbench Markdown copy
  await page.evaluate(() => {
    Object.defineProperty(navigator, "clipboard", {
      configurable: true,
      value: { writeText: async text => { window.copied = text; } },
    });
  });

  // 3. Interactive Flight Recorder Workbench
  assert.equal(await page.locator("#wb-stream-count").textContent(), "9 events");
  assert.ok((await page.locator("#wb-inspect-body").innerText()).includes("[REDACTED:openai_key]"));
  await page.locator("#wb-failed-btn").click();
  assert.equal(await page.locator("#wb-stream-count").textContent(), "4 events");
  await page.locator("#wb-failed-btn").click();
  assert.equal(await page.locator("#wb-stream-count").textContent(), "9 events");

  await page.locator("#wb-search").fill("504");
  assert.equal(await page.locator("#wb-stream-count").textContent(), "2 events");
  await page.locator("#wb-search").fill("");
  assert.equal(await page.locator("#wb-stream-count").textContent(), "9 events");

  // Freeze + Simulate queues without mutating stream until Go live
  await page.locator("#wb-freeze-btn").click();
  await page.locator("#sim-event-btn").click();
  assert.equal(await page.locator("#wb-queued-badge").isVisible(), true);
  assert.equal(await page.locator("#wb-stream-count").textContent(), "9 events");
  await page.locator("#wb-freeze-btn").click();
  assert.equal(await page.locator("#wb-queued-badge").isVisible(), false);
  assert.equal(await page.locator("#wb-stream-count").textContent(), "10 events");

  // Switch Web UI <-> Terminal TUI
  await page.locator('[data-surface="tui"]').click();
  assert.ok(await page.locator("#wb-grid").evaluate(el => el.classList.contains("tui-mode")));
  assert.equal(await page.locator("#wb-tui-footer").isVisible(), true);
  await page.locator('[data-surface="tui"]').press("ArrowLeft");
  assert.ok(await page.locator("#wb-grid").evaluate(el => !el.classList.contains("tui-mode")));

  // Copy scrubbed Markdown
  await page.locator("#wb-copy-md").click();
  assert.match(await page.evaluate(() => window.copied), /^### \[/);

  // 4. Interactive 6-Stage Scrubber Proof Lab
  await page.locator('[data-preset="postgres"]').click();
  const pgOut = await page.locator("#scrub-output").innerText();
  assert.ok(pgOut.includes("[REDACTED:url_password]@db.internal:5432/prod"), pgOut);

  await page.locator('[data-preset="github"]').click();
  const ghOut = await page.locator("#scrub-output").innerText();
  assert.ok(ghOut.includes("[REDACTED:github_token]"), ghOut);
  assert.ok(ghOut.includes("Bearer [REDACTED:auth_header]"), ghOut);
  assert.ok(!ghOut.includes("[REDACTED:secret] [REDACTED:auth_header]"), ghOut);

  await page.locator('[data-preset="entropy"]').click();
  const entOut = await page.locator("#scrub-output").innerText();
  assert.ok(entOut.includes("[REDACTED:high_entropy]"), entOut);
  assert.ok(entOut.includes("deadbeef1234567890abcdef1234567890abcdef"), entOut);

  // 5. Composable CLI Playbook
  await page.locator("#cli-tab-query").click();
  assert.ok((await page.locator("#cli-cmd-title").textContent()).includes("tt query"));
  await page.locator("#cli-tab-doctor").click();
  assert.ok((await page.locator("#cli-stage-body").textContent()).includes("Tell-Tail v0.10.0"));

  // Mobile check
  await page.setViewportSize({ width: 360, height: 812 });
  assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
  await page.close();

  // 6. JS-disabled progressive enhancement check
  const noJsCtx = await browser.newContext({
    viewport: { width: 360, height: 812 },
    javaScriptEnabled: false,
  });
  const noJsPage = await noJsCtx.newPage();
  await noJsPage.goto(origin + "/");
  assert.ok((await noJsPage.locator("#install").innerText()).includes("brew install zuchka/tell-tail/tell-tail"));
  assert.ok((await noJsPage.locator("#wb-inspect-body").innerText()).includes("[REDACTED:openai_key]"));
  assert.ok(await noJsPage.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
  await noJsCtx.close();
}
