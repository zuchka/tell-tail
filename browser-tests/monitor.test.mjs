import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { mkdtemp, rm, appendFile, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';
import { chromium, monitor } from './helpers.mjs';

const fixture = JSON.parse(readFileSync(new URL('../tests/fixtures/monitor/browser.json', import.meta.url)));
async function setup(t, args = []) {
  const server = await monitor(args);
  t.after(() => server.close());
  const browser = await chromium.launch();
  t.after(() => browser.close());
  const page = await browser.newPage({ timezoneId: 'UTC', reducedMotion: 'reduce' });
  page.setDefaultTimeout(7000);
  const errors = [];
  page.on('pageerror', error => errors.push(error.message));
  page.on('request', r => { if (!r.url().startsWith(server.url)) errors.push(r.url()); });
  t.after(() => assert.deepEqual(errors, []));
  return { page, server, url: server.url + 'monitor' };
}
async function wait(page, selector, value) {
  await page.waitForFunction(([sel, v]) => document.querySelector(sel)?.textContent.includes(v), [selector, value], {timeout: 8000});
}

test('Watch follows one real file through quiet seconds, freeze, and hostile previews', async t => {
  const dir = await mkdtemp(join(tmpdir(), 'tt-web-'));
  t.after(() => rm(dir, { recursive: true, force: true }));
  const file = join(dir, 'api.log');
  await writeFile(file, '');
  const { page, url } = await setup(t, [file]);
  await page.goto(url);
  await wait(page, '#name', 'api.log');
  await wait(page, '#heading', 'No errors');
  await page.locator('#freeze').click();
  await appendFile(file, 'ERROR <img src=x onerror=alert(1)>\n');
  await page.waitForFunction(async () => (await (await fetch('/api/snapshot')).json()).metrics.totals.records === '1');
  assert.equal(await page.locator('#notes').textContent(), '');
  await page.locator('#freeze').click();
  await wait(page, '#notes', '<img src=x');
  assert.equal(await page.locator('#notes img').count(), 0);
  await wait(page, '#finding', '1 error');
  assert.equal(await page.locator('#strip .failure').count(), 1);
  await page.locator('#theme').click();
  assert.equal(await page.locator('html').getAttribute('data-theme'), 'dark');
  await page.locator('#theme').click();
  assert.equal(await page.locator('html').getAttribute('data-theme'), 'light');
});

test('final stdin keeps its last preview and labels incomplete seconds', async t => {
  const { page, server, url } = await setup(t);
  server.child.stdin.end('FATAL exit\n');
  await page.goto(url);
  await wait(page, '#state', 'Complete');
  await wait(page, '#notes', 'FATAL exit');
  assert.match(await page.locator('#coverage').textContent(), /outside the completed intervals/);
});

test('one-file minute matches the terminal readout and three exact request receipts', async t => {
  const { page, url } = await setup(t);
  const one = { ...fixture, rows: fixture.rows.slice(0,1) };
  await page.route('**/api/monitor/browser', r => r.fulfill({ json: one }));
  await page.goto(url);
  await wait(page, '#record-rate', '182');
  assert.equal(await page.locator('#summary').textContent(), '7,240 records in 60s · Avg 120.7/s');
  assert.equal(await page.locator('#strip .mark').count(), 30);
  assert.equal(await page.locator('#heading').textContent(), 'Three upstream timeouts');
  assert.deepEqual(await page.locator('#notes .evidence span:first-child').allTextContents(), ['10:42:42','10:42:40','10:42:38']);
  assert.deepEqual(await page.locator('#notes .evidence span:last-child').allTextContents(), ['req-614','req-608','req-601']);
});

test('keyboard Inspect pins the chosen mark, restores focus and scroll, and never substitutes an adjacent preview', async t => {
  const { page, url } = await setup(t);
  const one = structuredClone({ ...fixture, rows: fixture.rows.slice(0,1) });
  one.rows[0].notes.splice(1, 1);
  await page.route('**/api/monitor/browser', r => r.fulfill({ json: one }));
  await page.setViewportSize({width: 360,height: 410});
  await page.goto(url);
  const newest = page.locator('#strip button').last();
  await newest.focus();
  await page.keyboard.press('ArrowLeft');
  const y = await page.evaluate(() => scrollY);
  await page.keyboard.press('Enter');
  await wait(page, '#preview', 'unavailable for this interval');
  assert.equal(await page.locator('#next').isDisabled(), true);
  await page.keyboard.press('Escape');
  assert.equal(await page.evaluate(() => scrollY), y);
  assert.ok(await page.locator('#strip button').nth(28).evaluate(b => b === document.activeElement));
  await page.keyboard.press('ArrowLeft');
  await page.keyboard.press('Enter');
  await wait(page, '#preview', 'req-601');
  await page.locator('#back').click();
  assert.equal(await page.locator('#state').textContent(), 'Frozen');
  await page.locator('#inspect').click();
  await wait(page, '#preview', 'req-614');
  await page.keyboard.press('ArrowRight');
  await wait(page, '#preview', 'req-601');
  one.sequence = '10';
  one.rows[0].status = 'Complete';
  await wait(page, '#connection', 'Complete');
  await page.keyboard.press('Escape');
  assert.equal(await page.locator('#status').textContent(), 'Following file');
  await page.locator('#freeze').click();
  await wait(page, '#status', 'Complete');
});
