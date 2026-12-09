import assert from "node:assert/strict";

// Exercise the built 0.8.0 guides, including Material's search worker, clipboard, and responsive tables.
export async function checkTellTailGuides(browser, origin) {
  const build = await (await fetch(origin + "/build-info.json")).json();
  const host = build.preview ? build.tellTail.previewWebsiteUrl : build.tellTail.websiteUrl;
  for (const preview of [false, true]) {
    const base = preview ? "/docs/next/" : "/docs/";
    const context = await browser.newContext({
      viewport: { width: 1360, height: 900 },
      reducedMotion: "reduce",
      permissions: ["clipboard-read", "clipboard-write"],
    });
    const page = await context.newPage();
    page.setDefaultTimeout(10000);
    const body = page.locator("article");
    const nav = page.locator(".md-nav--primary");
    const clipboard = async index => {
      await body.locator(".md-clipboard").nth(index).click();
      return (await page.evaluate(() => navigator.clipboard.readText())).trim();
    };
    try {
      await page.goto(origin + base);
      const text = await body.innerText();
      assert.ok(text.includes("You tail your logs. Now tail every agent."));
      assert.equal(text.includes("Unreleased preview"), preview);
      assert.equal(await clipboard(0), "tt");

      // Navigate via sidebar to Supported agents
      await nav.getByRole("link", { name: "Supported agents" }).click();
      assert.equal(new URL(page.url()).pathname, base + "agents/");
      assert.ok((await body.innerText()).includes("Codex"));

      // Material full-text search
      await page.locator(".md-search__input").click();
      await page.keyboard.type("mcp-wrap");
      await page.locator(".md-search-result__link").first().click();
      assert.equal(new URL(page.url()).pathname, base + "mcp/");

      // Responsive table keyboard scrolling on Benchmarks at 360px vs 1440px
      await page.setViewportSize({ width: 360, height: 812 });
      await page.goto(origin + base + "benchmarks/");
      const results = body.locator(".md-typeset__scrollwrap").first();
      await results.locator("table").waitFor();
      await page.waitForFunction(() => document.querySelector("article .md-typeset__scrollwrap")?.tabIndex === 0);
      await results.press("ArrowRight");
      await page.waitForFunction(() => document.querySelector("article .md-typeset__scrollwrap").scrollLeft > 0);
      assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
      await page.setViewportSize({ width: 1440, height: 900 });
      await page.waitForFunction(() => !document.querySelector("article .md-typeset__scrollwrap").hasAttribute("tabindex"));

      // Install page copy button matches active host installer
      await page.setViewportSize({ width: 360, height: 812 });
      await page.goto(origin + base + "install/");
      const copiedInstall = await clipboard(0);
      assert.ok(copiedInstall.includes(host + "/install.sh"), `Expected ${host}/install.sh in ${copiedInstall}`);
      assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
    } finally {
      await context.close();
    }
  }
}
