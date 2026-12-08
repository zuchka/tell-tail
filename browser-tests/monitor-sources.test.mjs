import assert from 'node:assert/strict';
import { test } from 'node:test';
import { mkdtemp, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { chromium, monitor, monitorDesktop } from './helpers.mjs';
import { parseMonitor } from '../web/monitor-frame.mjs';

async function session(t) {
  const dir = await mkdtemp(join(tmpdir(), 'tt-session-'));
  t.after(() => rm(dir, { recursive: true, force: true }));
  const primary = join(dir, 'api.log');
  await writeFile(primary, '');
  const server = await monitor([primary]);
  t.after(() => server.close());
  const headers = { Origin: new URL(server.url).origin, 'Content-Type': 'application/json', 'X-Tell-Tail-Action': 'manage-sources' };
  function add(path, overrides = {}) {
    return fetch(server.url + 'api/log-sources', {
      method: 'POST', headers: { ...headers, ...overrides },
      body: JSON.stringify({ name: path.split('/').at(-1), path }),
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
  await action('Add log file');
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
  await action('Pause');
  await page.locator('#connection').getByText(/Paused/).waitFor();
  assert.match(await page.locator('#preview').textContent(), /retry failed/);
  await page.locator('#back').tap();
  await page.locator('#freeze').tap();
  await page.getByText('Paused', {exact:true}).first().waitFor();
  assert.equal(await page.locator('#notes').textContent(), '');
  await action('Resume');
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
