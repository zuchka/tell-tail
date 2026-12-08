import assert from 'node:assert/strict';
import {appendFile, mkdtemp, rm, writeFile} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {test} from 'node:test';
import {chromium, monitor} from './helpers.mjs';

async function launch(t, start, width) {
  const dir = await mkdtemp(join(tmpdir(), 'tt-readers-'));
  let server, browser;
  t.after(async () => {
    await browser?.close();
    await server?.close();
    await rm(dir, {recursive:true, force:true});
  });
  server = await start(dir);
  browser = await chromium.launch();
  const page = await browser.newPage({viewport:{width, height:780}});
  page.setDefaultTimeout(8000);
  const errors = [];
  page.on('pageerror', error => errors.push(error.message));
  t.after(() => assert.deepEqual(errors, []));
  return {server, page, dir};
}

// Check every tab, including requests that never get a response.
function observe(page, server) {
  const requests = [];
  page.context().on('request', r => {
    const url = new URL(r.url());
    if (url.origin !== new URL(server.url).origin || r.method() !== 'GET') {
      requests.push(r.method() + ' ' + url.href);
    } else if (url.pathname.startsWith('/api/') || r.isNavigationRequest()) {
      requests.push(url.pathname);
    }
  });
  page.on('websocket', ws => requests.push(ws.url()));
  return requests;
}

async function checkGuide(guide) {
  assert.deepEqual(await guide.locator('code').allTextContents(),
    ['tell-tail ai --open', 'tell-tail ai --demo --open']);
  const text = await guide.innerText();
  assert.match(text, /separate local dashboard/i);
  assert.match(text, /desktop logs/i);
  assert.match(text, /tool results require tracing/i);
  assert.match(text, /without reading client logs/i);
  assert.match(text, /existing local collector/i);
  assert.ok(await guide.evaluate(el => el.scrollWidth <= el.clientWidth));
}

for (const [input, width] of [['file',1280], ['stdin',360]]) {
  test(input + ' · agent instructions leave the launch input running', async t => {
    const {page, server, dir} = await launch(t, async dir => {
      if (input === 'stdin') return monitor();
      const path = join(dir,'api.log');
      await writeFile(path, '');
      return monitor([path]);
    }, width);
    const write = line => input === 'stdin' ? server.child.stdin.write(line) : appendFile(join(dir,'api.log'),line);
    const reads = observe(page, server);
    await page.goto(server.url + 'activity');
    await checkGuide(page.locator('main'));
    await write('ERROR first receipt\n');
    assert.deepEqual(reads, ['/activity']);
    await page.locator('.tt-monitor').click();
    await page.locator('#notes button').filter({hasText:'first receipt'}).waitFor();
    assert.equal(page.url(), server.url + 'monitor');
    assert.deepEqual([...new Set(reads)], ['/activity', '/monitor', '/api/monitor/browser']);

    await page.locator('#notes button').filter({hasText:'first receipt'}).click();
    const receipt = await page.locator('#when').innerText();
    reads.length = 0;
    const sources = page.getByRole('button', {name:'Sources', exact:true});
    await sources.click();
    const guide = page.getByRole('dialog').locator('details').filter({hasText:'How to add agent activity'});
    await guide.locator('summary').press('Enter');
    await checkGuide(guide);
    assert.equal(await guide.locator('button, a, form').count(), 0);
    const advanced = page.waitForResponse(async r => r.url() === server.url + 'api/monitor/browser'
      && (await r.json()).rows[0].notes.some(n => n.title.includes('second receipt')));
    await write('ERROR second receipt\n');
    await advanced;
    await page.keyboard.press('Escape');
    assert.ok(await sources.evaluate(el => el === document.activeElement));
    assert.equal(await page.locator('#when').innerText(), receipt);
    assert.equal(await page.locator('#preview').innerText(), 'ERROR first receipt');
    assert.equal(await page.locator('#state').innerText(), 'Frozen');
    await page.locator('#freeze').click();
    await page.locator('#notes').getByText(/second receipt/).waitFor();
    assert.equal(page.url(), server.url + 'monitor');
    assert.deepEqual([...new Set(reads)].sort(), ['/api/log-sources','/api/monitor/browser']);
    assert.equal(page.context().pages().length, 1);
  });
}
