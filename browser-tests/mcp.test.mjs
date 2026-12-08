import assert from 'node:assert/strict';
import { mkdtemp, writeFile, appendFile, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';
import { chromium, monitorMcp } from './helpers.mjs';

const record = (server, status, time = new Date().toISOString()) => `${time} info [AppServerConnection] mcp_server_startup_status_updated server=${server} status=${status} threadId=PRIVATE_THREAD hostId=local ${status === 'failed' ? 'failureReason=reauthenticationRequired error="PRIVATE_SECRET"' : ''}\n`;
test('MCP dashboard shows safe evidence, freezes, searches, resumes and fits small screens', async t => {
  const dir = await mkdtemp(join(tmpdir(), 'tell-tail-browser-mcp-'));
  t.after(() => rm(dir, { recursive: true, force: true }));
  const file = join(dir, 'desktop.log');
  await writeFile(file, record('calendar', 'failed'));
  const server = await monitorMcp(['--source', 'codex-desktop', '--log-dir', dir]);
  t.after(() => server.close());
  const browser = await chromium.launch(); t.after(() => browser.close());
  const page = await browser.newPage();
  await page.context().grantPermissions(['clipboard-read', 'clipboard-write'], { origin: server.url });
  const errors = [], external = [];
  page.on('pageerror', e => errors.push(e.message));
  page.on('request', r => { if (!r.url().startsWith(server.url)) external.push(r.url()); });
  await page.goto(server.url+'mcp');
  await page.waitForFunction(() => document.querySelectorAll('#timeline tr').length === 1);
  assert.match(await page.locator('#issues').textContent(), /OAuth reauthentication/);
  assert.match(await page.locator('#timeline').textContent(), /Imported history/);
  assert.doesNotMatch(await page.locator('body').textContent(), /PRIVATE_/);
  await page.waitForFunction(() => /\([2-9]s ago\)/.test(document.querySelector('[data-modified]').textContent));
  await page.locator('#timeline button').first().click();
  await page.waitForFunction(() => document.getElementById('detail-fields').textContent.includes('Source 1'));
  assert.match(await page.locator('#detail').textContent(), /byte 0/);
  await page.locator('#copy').click();
  const copied = await page.evaluate(() => navigator.clipboard.readText());
  assert.match(copied, /Metadata only/); assert.doesNotMatch(copied, /PRIVATE_/);
  await page.keyboard.press('Escape');
  assert.equal(await page.locator('#detail').evaluate(d => d.open), false);
  await page.locator('#pause').click();
  const frozenFreshness = await page.locator('[data-modified]').textContent();
  await appendFile(file, record('calendar', 'ready'));
  await page.waitForFunction(async () => (await (await fetch('/api/mcp/snapshot')).json()).counts.observations === 2);
  assert.equal(await page.locator('#event-count').textContent(), '1');
  assert.equal(await page.locator('[data-modified]').textContent(), frozenFreshness);
  await page.locator('#search').fill('calendar');
  await page.waitForTimeout(350);
  assert.equal(await page.locator('#timeline tr').count(), 1);
  await page.locator('#pause').click();
  await page.waitForFunction(() => document.querySelectorAll('#timeline tr').length === 2);
  assert.match(await page.locator('#issues').textContent(), /Recovery observed/);
  await page.locator('#category').selectOption('failure');
  await page.waitForFunction(() => document.querySelectorAll('#timeline tr').length === 1);
  for (const width of [1440, 390, 320]) {
    await page.setViewportSize({ width, height: 1100 });
    assert.equal(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), true, `overflow at ${width}`);
  }
  await page.setViewportSize({ width: 1440, height: 1100 });
  await page.screenshot({ path: join(tmpdir(), 'tell-tail-mcp-dashboard.png'), fullPage: true });
  await server.close();
  await page.waitForFunction(() => document.getElementById('connection').textContent.includes('Disconnected'));
  assert.deepEqual(errors, []); assert.deepEqual(external, []);
});

test('many failure groups keep the timeline visible and support keyboard inspection', async t => {
  const dir = await mkdtemp(join(tmpdir(), 'tell-tail-browser-mcp-density-'));
  t.after(() => rm(dir, { recursive: true, force: true }));
  const file = join(dir, 'desktop.log');
  await writeFile(file, Array.from({ length: 80 }, (_, i) => record(`server-${i}`, 'failed')).join(''));
  const server = await monitorMcp(['--source', 'codex-desktop', '--log-dir', dir]);
  t.after(() => server.close());
  const browser = await chromium.launch(); t.after(() => browser.close());
  const page = await browser.newPage({ viewport: { width: 1280, height: 800 } });
  await page.goto(server.url+'mcp');
  await page.waitForFunction(() => document.querySelectorAll('#timeline tr').length === 80);
  assert.equal(await page.locator('#issues-view').isVisible(), false);
  const before = await page.locator('#timeline tr').first().boundingBox();
  assert.ok(before.y + before.height < 800, 'timeline evidence is visible without scrolling past failures');
  await appendFile(file, record('new-failure', 'failed'));
  await page.waitForFunction(() => document.getElementById('event-count').textContent === '81' && document.querySelectorAll('#timeline tr').length === 81);
  assert.equal((await page.locator('#timeline tr').first().boundingBox()).y, before.y, 'new groups cannot push the timeline down');

  await page.locator('#timeline-tab').focus();
  await page.keyboard.press('ArrowRight');
  assert.equal(await page.locator('#issues-tab').getAttribute('aria-selected'), 'true');
  assert.equal(await page.locator('#timeline-view').isVisible(), false);
  assert.match(await page.locator('#issues-note').textContent(), /available in overview · 81 retained groups/);
  const scroll = page.locator('#issues-view .evidence-scroll');
  assert.ok(await scroll.evaluate(el => el.scrollHeight > el.clientHeight), 'failure groups scroll within their own bounded region');
  await page.locator('#issues button').first().click();
  await page.waitForFunction(() => document.getElementById('copy').disabled === false);
  assert.equal(await page.locator('#detail-title').textContent(), 'Failure group evidence');
  assert.match(await page.locator('#detail-advice').textContent(), /Sign in/);
  assert.match(await page.locator('#detail-group-fields').textContent(), /First reported.*Last reported.*Observations.*Recovery/s);
  await page.keyboard.press('Escape');
  assert.equal(await page.locator('#issues button').first().evaluate(el => el === document.activeElement), true);

  await page.locator('#search').fill('new-failure');
  await page.waitForFunction(() => document.querySelectorAll('#issues tr').length === 1);
  await page.locator('#category').selectOption('timeout');
  await page.waitForFunction(() => !document.getElementById('issues-empty').hidden);
  assert.match(await page.locator('#issues-empty').textContent(), /match these filters/);
  await page.locator('#category').selectOption('failure');
  await page.waitForFunction(() => document.querySelectorAll('#issues tr').length === 1);
  await page.locator('#host').selectOption('claude-desktop');
  await page.waitForFunction(() => document.querySelectorAll('#issues tr').length === 0);
  await page.locator('#host').selectOption('codex-desktop');
  await page.waitForFunction(() => document.querySelectorAll('#issues tr').length === 1);
  await page.locator('#issues-tab').focus();
  await page.keyboard.press('Home');
  assert.equal(await page.locator('#timeline-tab').getAttribute('aria-selected'), 'true');
  await page.waitForFunction(() => document.querySelectorAll('#timeline tr').length === 1);
  await page.locator('#timeline button').first().click();
  await page.waitForFunction(() => document.getElementById('copy').disabled === false);
  assert.equal(await page.locator('#detail-group').isVisible(), false, 'group guidance does not leak into event inspection');
  await page.keyboard.press('Escape');

  await page.locator('#pause').click();
  await page.locator('#clear-filters').click();
  await page.waitForFunction(() => document.querySelectorAll('#timeline tr').length === 81);
  for (const id of ['search', 'host', 'server', 'category', 'since']) assert.equal(await page.locator(`#${id}`).inputValue(), '');
  assert.equal(await page.locator('#pause').getAttribute('aria-pressed'), 'true', 'clearing filters preserves paused evidence');

  for (const width of [1440, 768, 390, 320]) {
    await page.setViewportSize({ width, height: 900 });
    for (const view of ['timeline', 'issues']) {
      await page.locator(`#${view}-tab`).click();
      assert.equal(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), true, `${view} overflow at ${width}`);
    }
  }
});
