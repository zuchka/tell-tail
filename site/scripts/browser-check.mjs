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
  const cwd = root;
  const child = spawn(
    process.execPath,
    [
      fileURLToPath(new URL("node_modules/wrangler/bin/wrangler.js", root)),
      "dev",
      "--local",
      "--env", preview ? "preview" : "",
      "--ip",
      "127.0.0.1",
      "--port",
      String(port),
      "--inspector-port",
      "0",
    ],
    {
      cwd,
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
    if (child.exitCode !== null)
      throw new Error(`${surface} preview exited: ${logs}`);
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
    ["tell-tail-dashboard-docs", tellTail + "/docs/dashboard/"],
    ["tell-tail-preview-docs", tellTail + "/docs/next/"],
    ["tell-tail-mcp-docs", tellTail + "/docs/mcp/"],
    ["tell-tail-preview-mcp-docs", tellTail + "/docs/next/mcp/"],
  ];
  for (const theme of ["light", "dark"])
    for (const width of [360, 768, 1024, 1440]) {
      const context = await browser.newContext({
        viewport: { width, height: 1000 },
        colorScheme: theme,
        reducedMotion: "reduce",
      });
      for (const [name, url] of routes) {
        const page = await context.newPage();
        page.on("pageerror", (error) =>
          report.errors.push(`${name}: ${error.message}`),
        );
        const response = await page.goto(url, { waitUntil: "networkidle" });
        assert.equal(response.status(), 200);
        if (name === "tell-tail") {
          const heading = page.locator("h1");
          assert.equal(await heading.textContent(), "You tail your logs. Now tail your agents.");
          assert.equal(await page.locator(".headline .tagline").textContent(), "tail -f for agents.");
          const firstFrame = page.locator(".frame img");
          assert.equal(await firstFrame.evaluate(img => img.naturalWidth), 906);
          assert.equal(await page.evaluate(() => getComputedStyle(document.documentElement).colorScheme), "light");
        }
        await assertSharedDesign(page, name === "tell-tail" ? "tell-tail" : "tell-tail-docs");
        const overflow = await page.evaluate(
          () => document.documentElement.scrollWidth > innerWidth + 1,
        );
        if (overflow)
          report.errors.push(
            `${name}/${theme}/${width}: horizontal page overflow`,
          );
        if (width === 360 || width === 1440) {
          const accessibility = await new AxeBuilder({ page }).analyze();
          for (const violation of accessibility.violations.filter((v) =>
            ["serious", "critical"].includes(v.impact),
          ))
            report.errors.push(
              `${name}/${theme}/${width}: ${violation.id} ${violation.nodes.map((n) => n.target.join(" ")).join(", ")}`,
            );
        }
        if (width === 360 || width === 1440)
          await page.screenshot({
            path: fileURLToPath(
              new URL(`${name}-${theme}-${width}.png`, artifacts),
            ),
            fullPage: true,
          });
        report.pages.push({ name, theme, width, status: response.status() });
        await page.close();
      }
      await context.close();
    }
  await checkTellTail(browser, tellTail);
  await checkTellTailGuides(browser, tellTail);
  assert.deepEqual(report.errors, []);
  console.log(
    `Passed ${report.pages.length} page/theme/viewport checks; accessibility, search, routing, and interactions. Screenshots: ${fileURLToPath(artifacts)}`,
  );
} finally {
  await writeFile(
    new URL("report.json", artifacts),
    JSON.stringify(report, null, 2),
  );
  await browser?.close();
  for (const child of children) {
    try {
      process.platform === "win32"
        ? child.kill()
        : process.kill(-child.pid, "SIGTERM");
    } catch {}
  }
}

async function checkTellTail(browser, origin) {
  const page = await browser.newPage({ reducedMotion: "reduce" });
  await page.goto(origin + "/#use-in-codex");
  await page.evaluate(() => {
    Object.defineProperty(navigator, "clipboard", {
      configurable: true,
      value: { writeText: async text => { window.copied = text; } },
    });
  });
  await page.locator("#copy-catalog").click();
  assert.equal(await page.evaluate(() => window.copied), "zuchka/tell-tail-plugins");
  await page.locator(".actions a[href='#install']").click();
  await page.locator(".copy").click();
  assert.equal(await page.evaluate(() => window.copied), await page.locator("#install code").textContent());
  await page.evaluate(() => Object.defineProperty(navigator, "clipboard", { value: undefined }));
  await page.locator(".copy").click();
  assert.equal(await page.evaluate(() => getSelection().toString()), await page.locator("#install code").textContent());
  const selectedView = page.locator('.views [aria-pressed="true"]');
  const selectedMode = page.locator('.moments [aria-pressed="true"]');
  const checkFrame = async (view, mode) => {
    assert.equal(await selectedView.getAttribute("data-view"), view);
    assert.equal(await selectedMode.getAttribute("data-mode"), mode);
    const caption = page.locator('.captions [aria-hidden="false"]');
    assert.match(await caption.innerText(), mode === "watch" ? /Eight calls/ : /exited with code 1/);
    const img = page.locator(".frame img");
    await img.evaluate(el => el.decode());
    const source = `/assets/tell-tail/frames/${view}-${mode}.png`;
    assert.equal(await img.getAttribute("src"), source);
    assert.equal(await page.locator(".frame").getAttribute("href"), source);
  };
  await checkFrame("terminal", "watch");
  await selectedMode.press("ArrowRight");
  await checkFrame("terminal", "inspect");
  await selectedView.press("End");
  await checkFrame("browser", "inspect");
  await selectedMode.press("Home");
  await checkFrame("browser", "watch");
  await page.reload();
  await checkFrame("browser", "watch");
  await page.setViewportSize({ width: 360, height: 812 });
  await page.locator(".moments").getByRole("button", { name: "Inspect" }).click();
  await checkFrame("browser", "inspect");
  await selectedView.press("ArrowLeft");
  await checkFrame("terminal", "inspect");
  assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
  await page.close();
}
