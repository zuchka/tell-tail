import assert from 'node:assert/strict';
import { test } from 'node:test';
import { mkdtemp, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { chromium, monitor, monitorDesktop, openCharts } from './helpers.mjs';
import { parseMonitor } from '../web/monitor-frame.mjs';

async function session(t) {
  const dir = await mkdtemp(join(tmpdir(), 'tt-session-'));
  t.after(() => rm(dir, { recursive: true, force: true }));
  const primary = join(dir, 'api.log');
  await writeFile(primary, '');
  const server = await monitor([primary]);
  t.after(() => server.close());
  const headers = { Origin: new URL(server.url).origin, 'Content-Type': 'application/json', 'X-Tell-Tail-Action': 'manage-sources' };
  function add(path, overrides = {}, from) {
    return fetch(server.url + 'api/log-sources', {
      method: 'POST', headers: { ...headers, ...overrides },
      body: JSON.stringify({ name: path.split('/').at(-1), path, from }),
    });
  }
  return { server, dir, primary, add };
}

test('standalone session uses the protected file routes and one bounded snapshot for 16 followers', async t => {
  const { server, dir, primary, add } = await session(t);
  const peer = join(dir, 'other.log');
  assert.equal((await add(peer, { Origin: 'https://foreign.test' })).status, 403);
  assert.equal((await add(peer, { 'X-Tell-Tail-Action': '' })).status, 403);
  assert.equal((await add(primary)).status, 400);
  for (let i = 0; i < 16; i++) assert.equal((await add(join(dir, i + '.log'))).status, 201);
  assert.equal((await add(peer)).status, 400);
  const list = await (await fetch(server.url + 'api/log-sources')).json();
  assert.equal(list.persistent, false);
  assert.equal(list.sources.length, 16);
  const snapshot = async () => parseMonitor(await (await fetch(server.url + 'api/monitor/browser',
    { headers: { 'X-Tell-Tail-Monitor': '1' } })).text());
  const browser = await chromium.launch();
  t.after(() => browser.close());
  const page = await browser.newPage();
  const paths = [];
  page.on('request', request => {
    const path = new URL(request.url()).pathname;
    if (path.startsWith('/api/')) paths.push(path);
  });
  await page.goto(server.url + 'monitor');
  await page.locator('.source').nth(16).waitFor({timeout:8000});
  await page.waitForTimeout(900);
  assert.ok(paths.length >= 2 && paths.length <= 5);
  assert.deepEqual([...new Set(paths)], ['/api/monitor/browser']);
  const frame = await snapshot();
  assert.equal(frame.rows.length, 17);
  assert.equal(frame.rows[0].key, 'primary');
  assert.deepEqual(frame.rows.slice(1).map(r => r.revision), list.sources.map(s => s.session_id));
  assert.deepEqual((await snapshot()).rows.map(r => r.revision), frame.rows.map(r => r.revision));
  assert.equal((await fetch(server.url + 'api/snapshot')).headers.get('x-tell-tail-streams-available'), '4');
  await page.getByRole('button',{name:'Sources',exact:true}).click();
  const dialog = page.getByRole('dialog');
  await dialog.getByText(/File limit reached \(16\)/).waitFor();
  assert.equal(await dialog.getByRole('button',{name:'Add log file'}).count(),0);
  await dialog.getByRole('button',{name:'Remove',exact:true}).last().click();
  await dialog.getByRole('button',{name:'Remove source'}).click();
  await dialog.getByRole('button',{name:'Add log file'}).waitFor();
});

test('a failed file registry leaves the launch input visible and hides stale file actions', async t => {
  const {server, dir, add} = await session(t);
  await add(join(dir,'worker.log'));
  const browser = await chromium.launch();
  t.after(() => browser.close());
  const page = await browser.newPage();
  page.setDefaultTimeout(6000);
  await page.goto(server.url);
  const sources = page.getByRole('button',{name:'Sources',exact:true});
  const dialog = page.getByRole('dialog');
  await sources.click();
  await dialog.getByRole('button',{name:'Pause source'}).waitFor();
  await page.keyboard.press('Escape');
  await page.route('**/api/log-sources', r => r.fulfill({status:503}));
  await sources.click();
  await dialog.getByText(/File settings unavailable/).waitFor();
  await dialog.getByText('Launch input').waitFor();
  assert.equal(await dialog.getByRole('button',{name:/Add log file|Pause source|Edit|Remove/}).count(),0);
  await page.keyboard.press('Escape');
  await page.unroute('**/api/log-sources');
  await sources.click();
  await dialog.getByRole('button',{name:'Pause source'}).waitFor();
});

test('Sources follows stdin through EOF while Inspect keeps its frozen position', async t => {
  const server = await monitor();
  t.after(() => server.close());
  const browser = await chromium.launch();
  t.after(() => browser.close());
  const page = await browser.newPage({viewport:{width:360,height:680}});
  page.setDefaultTimeout(6000);
  server.child.stdin.write('ERROR frozen preview\n');
  await page.goto(server.url);
  await page.locator('#notes button').click();
  const sources = page.getByRole('button', {name:'Sources', exact:true});
  await sources.click();
  const dialog = page.getByRole('dialog', {name:'Sources'});
  await dialog.getByText(/needs a separate collector/).waitFor();
  const input = dialog.locator('article');
  await input.getByText('Launch input').waitFor();
  assert.equal(await input.locator('button').count(), 0);
  assert.doesNotMatch(await dialog.innerText(), /frozen preview/);
  server.child.stdin.end();
  await input.getByText('Complete').waitFor();
  await page.keyboard.press('Escape');
  assert.ok(await sources.evaluate(b => b === document.activeElement));
  assert.equal(await page.locator('#state').textContent(), 'Frozen');
  assert.equal(await page.locator('#preview').textContent(), 'ERROR frozen preview');
});

test('a path alone adds a waiting file and an optional name can distinguish it later', async t => {
  const { server, dir } = await session(t);
  const browser = await chromium.launch();
  t.after(() => browser.close());
  const page = await browser.newPage({viewport:{width:360,height:760}});
  page.setDefaultTimeout(6000);
  await page.goto(server.url);
  await page.getByRole('button',{name:'Sources',exact:true}).click();
  const dialog = page.getByRole('dialog');
  await dialog.getByRole('button',{name:'Add log file'}).click();
  const path = dialog.getByLabel('Local file path');
  assert.ok(await path.evaluate(el => el === document.activeElement));
  await path.fill(join(dir,'queue worker.log'));
  await path.press('Enter');
  const file = dialog.locator('.log-source-list article');
  await file.getByText('queue worker.log',{exact:true}).waitFor();
  await file.getByText('Waiting for file').waitFor();
  await file.getByRole('button',{name:'Edit'}).click();
  assert.equal(await dialog.getByLabel('Read from').inputValue(),'end');
  assert.equal(await dialog.getByLabel('Format').inputValue(),'auto');
  await dialog.getByLabel('Name',{exact:true}).fill('Worker');
  await dialog.getByRole('button',{name:'Save source'}).click();
  await file.getByText('Worker',{exact:true}).waitFor();
  await dialog.getByText(/new metrics session has started/).waitFor();
  await page.keyboard.press('Escape');
  await page.locator('#rail').getByText('Worker',{exact:true}).waitFor();
});

test('two real tabs share a session file, while pause, freeze and removal stay independent', async t => {
  const { server, dir } = await session(t);
  const file = join(dir, 'worker.log');
  await writeFile(file, 'ERROR retry failed\n');
  const browser = await chromium.launch();
  t.after(() => browser.close());
  const context = await browser.newContext({viewport:{width:360,height:800}, hasTouch:true});
  const page = await context.newPage();
  const manager = await page.context().newPage();
  page.setDefaultTimeout(8000);
  manager.setDefaultTimeout(8000);
  await Promise.all([page,manager].map(p => p.goto(server.url + 'monitor')));
  await manager.locator('#manage-monitor').tap();
  const dialog = manager.locator('dialog');
  const action = name => dialog.getByRole('button',{ name, exact:true }).tap();
  await dialog.getByText(/last for this session/).waitFor();
  await dialog.locator('article').getByText('api.log', {exact:true}).waitFor();
  assert.equal(await dialog.locator('article button').count(), 0);
  await action('Add log file');
  assert.equal(await dialog.locator('article:visible').count(), 0);
  const label = '<img src=x> ' + 'worker'.repeat(16);
  await dialog.getByLabel('Name', {exact:true}).fill(label);
  await dialog.getByLabel('Local file path').fill(file);
  await dialog.getByLabel('Read from').selectOption('start');
  await action('Save source');
  await page.locator('.source').nth(1).tap();
  await page.locator('#notes').getByText('ERROR retry failed').waitFor();
  assert.equal(await page.locator('#rail img').count(), 0);
  assert.equal(await page.locator('#state').textContent(), 'Live');
  await page.locator('#inspect').tap();
  assert.equal(await page.locator('#name').textContent(), label);
  assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
  assert.equal(await dialog.locator('article').count(), 2);
  assert.ok(await dialog.evaluate(d => d.scrollWidth <= d.clientWidth));
  await action('Pause source');
  await page.locator('#connection').getByText(/Paused/).waitFor();
  assert.match(await page.locator('#preview').textContent(), /retry failed/);
  await page.locator('#back').tap();
  await page.locator('#freeze').tap();
  await page.getByText('Paused', {exact:true}).first().waitFor();
  assert.equal(await page.locator('#notes').textContent(), '');
  await action('Resume source');
  await page.locator('#notes').getByText('ERROR retry failed').waitFor();
  await action('Remove');
  await action('Remove source');
  await page.locator('#rail').waitFor({state:'hidden'});
  assert.equal(await page.locator('#name').textContent(), 'api.log');
  assert.equal(await page.locator('#notes').textContent(), '');
});

test('a real managed collector discloses persistence and projects its own activity', async t => {
  const dir = await mkdtemp(join(tmpdir(), 'tt-managed-'));
  t.after(() => rm(dir, {recursive:true, force:true}));
  const server = await monitorDesktop(['--demo','--sources-file',join(dir,'files.json')]);
  t.after(() => server.close());
  const browser = await chromium.launch();
  t.after(() => browser.close());
  const page = await browser.newPage();
  page.setDefaultTimeout(8000);
  await page.goto(server.url + 'monitor');
  await page.getByText('Demo',{exact:true}).waitFor();
  await page.locator('#focus').waitFor();
  await page.locator('#manage-monitor').click();
  await page.locator('.log-source-persistence').getByText(/restored/).waitFor();
});

test('session log diagnostics and Watch round-trip the selected file, including missing links', async t => {
  const { server, dir, add } = await session(t);
  const peer = join(dir, 'worker.log');
  await writeFile(peer, 'ERROR selected file\n');
  assert.equal((await add(peer, {}, 'start')).status, 201);
  const browser = await chromium.launch();
  t.after(() => browser.close());
  const page = await browser.newPage();
  page.setDefaultTimeout(6000);
  await page.goto(server.url);
  await page.locator('.source').nth(1).click();
  const id = (await page.locator('.source[aria-pressed=true]').getAttribute('data-key')).split(':')[1];
  const charts = await openCharts(page);
  await charts.locator('#recent-errors').getByText(/selected file/).waitFor();
  assert.equal(charts.url(), server.url + 'logs?source=' + id);
  await charts.locator('.monitor-link').click();
  await charts.locator('#name').getByText('worker.log').waitFor();
  await charts.locator('.source').first().click();
  await charts.locator('#inspect').click();
  assert.equal(await charts.locator('#charts').getAttribute('href'), '/logs');
  assert.equal(charts.url(), server.url + 'monitor');
  await charts.close();
  assert.match(await page.locator('#preview').textContent(), /selected file/);
  assert.equal(await page.locator('#state').textContent(), 'Frozen');
  await page.goto(server.url + 'monitor?source=999999');
  await page.locator('#missing').waitFor();
  assert.equal(await page.locator('#focus').isVisible(), false);
  await page.locator('#missing a').click();
  await page.locator('#name').getByText('api.log').waitFor();
});
