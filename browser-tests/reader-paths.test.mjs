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

for (const added of [false, true]) {
  test((added ? 'registered file' : 'pipe') + ' · Inspect shares log totals but exact charts still need the log reader', async t => {
    const {page, server, dir} = await launch(t, () => monitor(), added ? 360 : 1280);
    const lines = 'WARN slow\nERROR retry\nFATAL stopped\n';
    let query = '', api = '/api';
    if (added) {
      server.child.stdin.write('ERROR unrelated launch input\n');
      const path = join(dir,'worker.log');
      await writeFile(path,lines);
      const response = await fetch(server.url+'api/log-sources', {
        method:'POST', headers:{Origin:new URL(server.url).origin, 'Content-Type':'application/json',
          'X-Tell-Tail-Action':'manage-sources'}, body:JSON.stringify({name:'worker',path,from:'start'}),
      });
      assert.equal(response.status,201);
      const {id} = await response.json();
      query = '?source=' + id;
      api += '/log-sources/' + id;
    } else server.child.stdin.write(lines);

    const reads = observe(page,server);
    await page.goto(server.url + 'logs' + query);
    await page.locator('#total-records').getByText('3',{exact:true}).waitFor();
    await page.locator('.chart-data summary').click();
    await page.locator('.severity-data summary').click();
    await page.waitForFunction(() => [...document.querySelectorAll('#chart-values td:last-child')]
      .reduce((total,cell) => total + Number(cell.textContent),0) === 3);
    const counts = await page.locator('#severity-values tr').evaluateAll(rows => rows.reduce(
      ([warn,errors],r) => [warn + Number(r.cells[1].textContent),errors + Number(r.cells[2].textContent)], [0,0]));
    assert.deepEqual(counts,[1,2]);
    await page.locator('.diagnostics summary').click();
    assert.equal(await page.locator('#window-records').innerText(),'3');
    const failures = await page.locator('#parse-failures').innerText();
    await page.locator('#fatal-only').click();
    assert.equal(await page.locator('#recent-errors li').count(),1);
    assert.match(await page.locator('#recent-errors').innerText(),/FATAL stopped/);
    // The chart reader can also recover a stalled stream from its own snapshot.
    assert.deepEqual([...new Set(reads.filter(path => path !== api+'/snapshot'))], ['/logs',api+'/events']);

    reads.length = 0;
    await page.locator('.monitor-link').click();
    const fatal = page.locator('#notes button').filter({hasText:'FATAL stopped'});
    await fatal.click();
    assert.equal(page.url(),server.url + 'monitor' + query);
    await page.locator('#context summary').click();
    const measurements = await page.locator('#measurements').innerText();
    assert.match(measurements,/Session · 3 records · 0 unknown/);
    assert.ok(measurements.includes(failures + ' parse failures'));
    assert.equal(await page.locator('#preview').innerText(),'FATAL stopped');
    assert.equal(await page.locator('#charts').getAttribute('href'),'/logs' + query);
    assert.deepEqual([...new Set(reads)], ['/monitor','/api/monitor/browser']);
    await page.locator('#back').click();
    assert.ok(await fatal.evaluate(b => b === document.activeElement));
    assert.equal(await page.locator('#state').innerText(),'Frozen');
  });
}
