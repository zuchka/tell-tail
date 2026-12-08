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
  const { page, server } = await setup(t, [file]);
  await page.goto(server.url);
  assert.equal(page.url(), server.url);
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

test('parsing stays with the selected file error while live charts advance in another tab', async t => {
  const dir = await mkdtemp(join(tmpdir(), 'tt-inspect-'));
  t.after(() => rm(dir, { recursive:true, force:true }));
  const file = join(dir, 'api.log');
  await writeFile(file, '');
  const { page, url } = await setup(t, [file, '--format', 'json']);
  await page.setViewportSize({width:360,height:720});
  await page.goto(url);
  await wait(page, '#status', 'Following');
  await appendFile(file, '{"level":"error","msg":"first"}\nbroken\nbad json\n{"level":"error","msg":"second"}\n');
  await wait(page, '#finding', '2 errors');
  const first = page.locator('#notes button').nth(1);
  await first.click();
  const receipt = await page.locator('#when').innerText();
  assert.match(receipt, /#1$/);
  const toggle = page.getByText('Measurements and parsing', {exact:true});
  await toggle.click();
  const snapshot = await page.locator('#measurements').innerText();
  assert.match(snapshot, /50\.00% recognized/);
  assert.match(snapshot, /Session · 4 records · 2 unknown/);
  assert.match(snapshot, /2 parse failures/);
  assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
  const popup = page.waitForEvent('popup');
  await page.locator('#charts').click();
  const charts = await popup;
  assert.equal(await charts.evaluate(() => window.opener), null);
  await appendFile(file, '{"level":"error","msg":"later"}\n');
  await wait(charts, '#total-records', '5');
  await charts.close();
  await page.bringToFront();
  assert.equal(await page.locator('#measurements').innerText(), snapshot);
  await toggle.click();
  assert.equal(await page.locator('#when').innerText(), receipt);
  assert.match(await page.locator('#preview').innerText(), /first/);
  await page.locator('#back').click();
  assert.ok(await first.evaluate(el => el === document.activeElement));
  assert.equal(await page.locator('#state').textContent(), 'Frozen');
  assert.doesNotMatch(await page.locator('#notes').innerText(), /later/);
  await page.locator('#freeze').click();
  await wait(page, '#notes', 'later');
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
  for (const width of [1280, 768, 761, 760, 759, 360]) {
    await page.setViewportSize({width, height:800});
    assert.equal((await page.locator('#focus').boundingBox()).width, width);
    assert.equal(await page.locator('#rail').isVisible(), false);
    assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
  }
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

test('split focus keeps the selected identity and honest outcomes at both sides of the breakpoint', async t => {
  const { page, url } = await setup(t);
  const frame = structuredClone(fixture);
  let seq = 0;
  await page.route('**/api/monitor/browser', r => r.fulfill({ json: { ...frame, sequence: String(++seq) } }));
  await page.goto(url);
  await wait(page, '#name', 'api.log');
  const rows = page.locator('#rail .source');
  assert.deepEqual(await rows.locator('strong').allTextContents(), ['api.log', 'worker.log', 'Codex', 'docs MCP']);
  assert.deepEqual(await rows.locator('.rate').allTextContents(), ['182/s', '0/s', '8 calls', 'Ready']);
  assert.deepEqual(await rows.locator('.outcome').allTextContents(), ['3 errors', 'Quiet', '1 failed', 'Recovered']);
  await rows.first().focus();
  await page.keyboard.press('ArrowDown');
  await page.keyboard.press('ArrowDown');
  await wait(page, '#name', 'Codex');
  await wait(page, '#notes', 'Process exit 1');
  await page.keyboard.press('Tab');
  await page.keyboard.press('Enter');
  assert.deepEqual(await page.locator('#facts dd').allTextContents(), [
    'Completed', 'Reported success', 'Unknown', 'Exit 1', 'Unknown',
    '10:42:40.900 UTC · start unseen', '10:42:40.900 UTC',
  ]);
  await page.locator('#next').click();
  assert.doesNotMatch(await page.locator('#facts').innerText(), /Exit 1/);
  await page.keyboard.press('Escape');
  await page.locator('#freeze').click();
  await rows.last().click();
  await wait(page, '#name', 'docs MCP');
  assert.equal(await page.locator('#state').textContent(), 'Live');
  assert.equal(await page.locator('#strip .mark').nth(21).textContent(), 'o');
  assert.equal(await page.locator('#strip .mark').nth(24).textContent(), '+');
  for (const width of [1280, 768, 761, 760, 759, 360]) {
    await page.setViewportSize({width, height: 800});
    const rail = await page.locator('#rail').boundingBox();
    const focus = await page.locator('#focus').boundingBox();
    assert.equal(width > 760 ? Math.abs(rail.width / width - .38) < .005 : focus.y >= rail.y + rail.height, true);
    assert.equal(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), true);
    assert.equal(await page.locator('#name').textContent(), 'docs MCP');
  }
  await page.locator('#inspect').click();
  assert.equal(await page.locator('#rail').isVisible(), false);
  await wait(page, '#facts', 'Recovered after 18s');
  await wait(page, '#facts', 'Failure #9 at 10:42:13.000 UTC');
  await wait(page, '#facts', 'Ready #11 at 10:42:31.000 UTC');
  await wait(page, '#facts', '#10 · Server reported ready · run B');
  await page.locator('#next').click();
  await wait(page, '#facts', 'Other run · no recovery evidence');
  assert.equal(await page.locator('#facts .good').count(), 0);
  await page.locator('#strip .failure').click();
  await wait(page, '#when', '#9');
  await wait(page, '#facts', 'Ready #11');
  assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
  await page.locator('#back').click();
  assert.equal(await page.locator('#rail').isVisible(), true);
  frame.rows = [frame.rows[0]];
  await wait(page, '#connection', 'removed');
  assert.equal(await page.locator('#name').textContent(), 'docs MCP');
  await page.locator('#freeze').click();
  await wait(page, '#name', 'api.log');
  assert.equal(await page.locator('#rail').isVisible(), false);
});

test('Inspect filters a frozen interval across sources without changing the selected result', async t => {
  const {page,url} = await setup(t);
  const frame = structuredClone(fixture);
  let seq = 0;
  await page.route('**/api/monitor/browser', r => r.fulfill({json:{...frame, sequence:String(++seq)}}));
  await page.setViewportSize({width:360, height:760});
  await page.goto(url);
  const tools = page.locator('#rail .source').nth(2);
  await tools.click();
  const mark = page.locator('#strip .mark').nth(28);
  await mark.click();
  const receipt = await page.locator('#when').innerText();
  const events = page.locator('#nearby-events');
  const source = page.getByLabel('Event sources');
  await wait(page, '#nearby-count', 'No other');
  assert.equal(await source.inputValue(), 'current');
  assert.equal(await events.getByText(/req-608/).count(), 0);
  await source.selectOption('all');
  await wait(page, '#nearby-events', 'req-608');
  assert.equal(await events.locator('details').count(), 1);
  assert.equal(await events.locator('.nearby-title').innerText(), 'GET /checkout · HTTP 504 · 3.02s · req-608');
  await events.locator('summary').click();
  assert.equal(await events.locator('pre').innerText(), frame.rows[0].notes[1].title);
  assert.match(await page.locator('#nearby-count').innerText(), /Timing alone/);
  await page.getByLabel('Time range').selectOption('retained');
  await page.getByLabel('Failures only').check();
  assert.equal(await events.locator('details').count(), 4);
  const failed = events.locator('details').filter({hasText:'docs MCP'});
  await failed.locator('summary').click();
  await failed.getByText('Recovered after 18s').waitFor();
  assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
  frame.rows[0].notes[1].title = 'NEW RECORD';
  frame.rows[2].status = 'Stopped';
  await wait(page, '#connection', 'Stopped');
  await page.getByLabel('Time range').selectOption('near');
  await wait(page, '#nearby-events', 'req-608');
  assert.equal(await page.locator('#when').innerText(), receipt);
  await page.getByLabel('Failures only').focus();
  await page.keyboard.press('Space');
  assert.equal(await page.getByLabel('Failures only').isChecked(), false);
  await page.keyboard.press('Escape');
  assert.ok(await mark.evaluate(el => el === document.activeElement));
  assert.equal(await page.locator('#state').textContent(), 'Frozen');
  await page.locator('#rail .source').last().click();
  await page.locator('#inspect').click();
  assert.equal(await page.getByLabel('Failures only').isChecked(), false);
  await source.selectOption('linked');
  await page.getByLabel('Time range').selectOption('retained');
  assert.equal(await events.locator('summary').count(), 1);
  assert.match(await events.innerText(), /docs MCP #9/);
  await page.locator('#freeze').click();
  await page.locator('#rail .source').first().click();
  await wait(page, '#notes', 'NEW RECORD');
});

test('reconnect rejects invalid data and hidden tabs resume without losing pinned evidence', async t => {
  const { page, url } = await setup(t);
  const frame = structuredClone({ ...fixture, rows: fixture.rows.slice(0,1) });
  let mode = 'valid', requests = 0;
  await page.route('**/api/monitor/browser', route => {
    requests++;
    if (mode === 'broken') return route.fulfill({ status: 503 });
    if (mode === 'invalid') return route.fulfill({ json: { ...frame, rows: [{}] } });
    return route.fulfill({ json: frame });
  });
  await page.goto(url);
  await wait(page, '#state', 'Live');
  await page.locator('#notes button').first().click();
  await wait(page, '#connection', 'Stale');
  mode = 'broken';
  await page.locator('#retry').click();
  await wait(page, '#connection', 'Reconnecting');
  mode = 'invalid';
  await page.locator('#retry').click();
  await wait(page, '#connection', 'Invalid frame');
  assert.match(await page.locator('#preview').textContent(), /req-614/);
  await page.evaluate(() => {
    Object.defineProperty(document, 'hidden', { configurable: true, value: true });
    document.dispatchEvent(new Event('visibilitychange'));
    window.dispatchEvent(new PageTransitionEvent('pagehide', {persisted:true}));
  });
  const before = requests;
  await page.waitForTimeout(950);
  assert.equal(requests, before);
  mode = 'valid';
  frame.sequence = '0';
  frame.epoch = 'next';
  frame.rows[0].revision = 'next';
  frame.rows[0].label = 'next.log';
  await page.evaluate(() => {
    delete document.hidden;
    document.dispatchEvent(new Event('visibilitychange'));
    window.dispatchEvent(new PageTransitionEvent('pageshow', {persisted:true}));
  });
  await wait(page, '#connection', 'Go live');
  assert.equal(requests, before + 1);
  assert.equal(await page.locator('#name').textContent(), 'api.log');
  await page.locator('#freeze').click();
  await wait(page, '#name', 'next.log');
});

test('a short clean pipe reports the session count without waiting forever for a first second', async t => {
  const { page, server, url } = await setup(t);
  server.child.stdin.end('INFO one\nINFO two\n');
  await page.goto(url);
  await wait(page, '#state', 'Complete');
  await wait(page, '#coverage', 'Session · 2 records');
  assert.doesNotMatch(await page.locator('#heading').textContent(), /Waiting/);
  assert.equal(await page.locator('#edge').textContent(), 'End');
});

test('a keyboard-selected receipt survives Back and Space resumes from Inspect', async t => {
  const { page, url } = await setup(t);
  const one = { ...fixture, rows: fixture.rows.slice(0,1) };
  await page.route('**/api/monitor/browser', r => r.fulfill({json:one}));
  await page.goto(url);
  await wait(page, '#name', 'api.log');
  await page.keyboard.press('ArrowDown');
  await page.keyboard.press('Enter');
  await wait(page, '#preview', 'req-608');
  await page.keyboard.press('Escape');
  await wait(page, '#notes .selected', 'req-608');
  await page.keyboard.press('Enter');
  await page.keyboard.press('Space');
  assert.equal(await page.locator('#state').textContent(), 'Live');
  assert.equal(await page.locator('#detail').isVisible(), false);
});

test('a success in the same interval never stands in for a missing failure', async t => {
  const { page, url } = await setup(t);
  const tools = structuredClone(fixture.rows[2]);
  const failure = tools.notes.shift();
  const success = tools.notes[0];
  tools.marks[success.mark].records = '0';
  tools.marks[failure.mark].records = '2';
  success.mark = failure.mark;
  success.title = 'later success';
  await page.route('**/api/monitor/browser', r => r.fulfill({json:{ ...fixture, rows:[tools] }}));
  await page.goto(url);
  await page.locator('#strip .failure').click();
  await wait(page, '#preview', 'unavailable');
  assert.doesNotMatch(await page.locator('#preview').textContent(), /later success/);
});
