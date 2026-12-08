import assert from 'node:assert/strict';
import {test} from 'node:test';
import {appendFile, mkdtemp, readFile, rm, writeFile} from 'node:fs/promises';
import {join} from 'node:path';
import {tmpdir} from 'node:os';
import {chromium, monitorDesktop, root} from './helpers.mjs';

const records = await readFile(join(root, 'tests/fixtures/desktop-activity.log'), 'utf8');
async function launch(t, width, demo = false) {
  const dir = await mkdtemp(join(tmpdir(), 'tt-find-'));
  t.after(() => rm(dir, {recursive:true, force:true}));
  const file = join(dir, 'desktop.log');
  await writeFile(file, '');
  const server = await monitorDesktop(demo ? ['--demo'] : ['--source','codex-desktop','--log-dir',dir]);
  t.after(() => server.close());
  const browser = await chromium.launch();
  t.after(() => browser.close());
  const page = await browser.newPage({viewport:{width, height:800}});
  page.setDefaultTimeout(8000);
  const errors = [], requests = [];
  page.on('pageerror', err => errors.push(err.message));
  t.after(() => assert.deepEqual(errors, []));
  page.on('request', req => {
    if (req.url().includes('/api/activity/item')) requests.push(new URL(req.url()));
  });
  await page.goto(server.url);
  await page.locator('#find-open').waitFor();
  assert.equal(requests.length, 0);
  // Wait for the frame that includes the completed second of the last receipt.
  async function append(text, count) {
    await appendFile(file, text);
    const until = Date.now() + 8000;
    while (Date.now() < until) {
      const data = await (await fetch(server.url + 'api/activity/items?diagnostics=true')).json();
      if (data.matched >= count) {
        const last = data.items[0].received_ms;
        const response = await page.waitForResponse(r => r.url().endsWith('/api/monitor/browser'));
        if (Math.floor((await response.json()).at_ms / 1000) * 1000 > last) return;
      } else await new Promise(resolve => setTimeout(resolve, 30));
    }
    assert.fail('Collector did not finish the requested interval');
  }
  return {page, requests, append, server};
}

test('360 px · search a passive collector and return to the frozen minute during intake', async t => {
  const {page, requests, append} = await launch(t, 360);
  await append(records.split('\n').slice(0,3).join('\n') + '\n', 3);
  await page.locator('#find-open').click();
  await page.locator('#find-category').selectOption('connections');
  const closed = page.locator('.find-hit').filter({hasText:'ChatGPT transport closed'});
  await closed.click();
  const detail = page.locator('#find-detail');
  await detail.getByText(/not proof of failure/).waitFor();
  assert.match(await detail.innerText(), /App-wide/);
  assert.match(await detail.innerText(), /2026-11-19 .* UTC/);
  assert.doesNotMatch(await detail.innerText(), /PRIVATE/);
  assert.equal(await page.locator('#find-rail').isVisible(), false);
  const before = await detail.innerText();
  await append(records.split('\n')[0] + '\n', 4);
  assert.equal(await detail.innerText(), before);
  await page.keyboard.press('Escape');
  assert.ok(await closed.evaluate(el => el === document.activeElement));
  assert.equal(await page.locator('.find-hit').count(), 3);
  assert.equal(new Set(requests.map(url => url.searchParams.get('as_of'))).size, 1);
  assert.ok(requests.every(url => url.searchParams.has('epoch') && !url.searchParams.has('input')));
  await page.locator('#find-back').click();
  assert.equal(await page.locator('#state').innerText(), 'Frozen');
  assert.equal(await page.locator('#name').innerText(), 'Desktop logs');
  await page.locator('#freeze').click();
  assert.equal(await page.locator('#state').innerText(), 'Live');
});

test('wide rail previews a result, resizes with the selection and restores Inspect', async t => {
  const {page} = await launch(t, 1024, true);
  await page.locator('#summary').getByText(/4 results/).waitFor();
  await page.locator('#notes button').filter({hasText:'status'}).click();
  const original = await page.locator('#when').innerText();
  await page.keyboard.press('/');
  await page.locator('#find-category').selectOption('tools');
  const deploy = page.locator('.find-hit').filter({hasText:'demo-deploy'});
  await deploy.click();
  await page.locator('#find-detail').getByText('194 ms · source reported').waitFor();
  assert.equal(await page.locator('#find-rail').isVisible(), true);
  await page.setViewportSize({width:320, height:740});
  await page.locator('#find-back').getByText(/Results/).waitFor();
  assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
  await page.locator('#find-back').click();
  assert.ok(await deploy.evaluate(el => el === document.activeElement));
  await page.keyboard.press('Escape');
  assert.equal(await page.locator('#when').innerText(), original);
  assert.equal(await page.locator('#state').innerText(), 'Frozen');
});
