import assert from 'node:assert/strict';
import {appendFile, mkdtemp, readFile, rm, writeFile} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {test} from 'node:test';
import {chromium, monitor, monitorDesktop, monitorMcp, openIncident} from './helpers.mjs';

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
  const context = await browser.newContext({viewport:{width, height:780}});
  context.setDefaultTimeout(8000);
  const page = await context.newPage();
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
    if (url.origin !== new URL(server.url).origin || r.method() !== 'GET' || url.searchParams.has('input')) {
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

test('standalone activity bookmarks survive reload, history and a second tab without reading logs', async t => {
  const {page,server} = await launch(t, () => monitor(), 360);
  const reads = observe(page,server);
  const url = server.url + 'activity?view=tools#setup';
  async function bookmark(tab) {
    assert.equal(tab.url(),url);
    assert.match(await tab.title(),/How to add agent activity/);
    assert.equal(await tab.locator('script[src="/monitor.mjs"]').count(),0);
    await checkGuide(tab.getByRole('main'));
    assert.equal(await tab.getByRole('link',{name:'Log diagnostics'}).getAttribute('href'),'/logs');
    assert.equal(await tab.getByRole('link',{name:/Monitor/}).getAttribute('href'),'/monitor');
  }
  await page.goto(url);
  await bookmark(page);
  await page.reload();
  await bookmark(page);
  const second = await page.context().newPage();
  await second.goto(url);
  await bookmark(second);
  server.child.stdin.write('ERROR only in Watch\n');
  await second.close();
  assert.deepEqual(reads,['/activity','/activity','/activity']);

  await page.getByRole('link',{name:/Monitor/}).click();
  await page.locator('#notes').getByText(/only in Watch/).waitFor();
  await page.goBack();
  await bookmark(page);
  assert.doesNotMatch(await page.locator('body').innerText(),/only in Watch/);
  await page.goForward();
  await page.locator('#notes').getByText(/only in Watch/).waitFor();
  assert.equal(page.url(),server.url+'monitor');
  assert.deepEqual([...new Set(reads)],['/activity','/monitor','/api/monitor/browser']);
});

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
    await checkGuide(page.getByRole('main'));
    await write('ERROR first receipt\n');
    assert.deepEqual(reads, ['/activity']);
    await page.getByRole('link',{name:/Monitor/}).click();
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

test('one execution · the comparison and Inspect export the same pinned records and p95 witness', async t => {
  const {page,server,dir} = await launch(t, () => monitorDesktop(['--demo']), 1280);
  const base = '/api/activity/reliability';
  const reads = observe(page, server);
  async function save(file) {
    await page.getByRole('button',{name:'Preview incident export'}).click();
    await page.getByText(/Omits prompts/).waitFor();
    const download = page.waitForEvent('download');
    await page.getByRole('button',{name:'Save selected incident'}).click();
    await (await download).saveAs(file);
    return readFile(file);
  }
  async function rankedRows(target) {
    await target.getByText(/Nearest rank 3 of 3/).waitFor();
    assert.match(await target.locator('tr[data-witness]').innerText(),/265 ms/);
    return target.locator('tbody tr').allTextContents();
  }

  await page.goto(server.url+'activity/reliability?by=execution&clock=receipt&range=all');
  await page.locator('td > a[data-metric=p95]').click();
  const ranked = await rankedRows(page.locator('#results'));
  const pin = new URL(page.url()).searchParams;
  await page.locator('#summary-link').click();
  await page.getByRole('link',{name:'Investigate', exact:true}).click();
  const original = await save(join(dir,'comparison.json'));
  assert.equal(JSON.parse(original).records.length,4);
  assert.deepEqual([...new Set(reads)].sort(), ['/activity/reliability','/api/activity/events',
    base,base+'/download',base+'/evidence',base+'/preview'].sort());

  await page.setViewportSize({width:360,height:780});
  await page.goto(server.url);
  reads.length = 0;
  const failed = page.locator('#notes button').filter({hasText:'status'});
  await failed.click();
  const receipt = await page.locator('#when').innerText();
  const record = new URL(await page.locator('#record-link').getAttribute('href'),server.url);
  for (const key of ['epoch','as_of']) {
    assert.ok(pin.has(key));
    assert.equal(record.searchParams.get(key),pin.get(key));
  }
  await page.locator('#reliability > summary').click();
  await page.getByLabel('Reliability range').selectOption('all');
  await page.getByLabel('Reliability group').selectOption('execution');
  await page.locator('#review [data-metric=calls]').getByText('4',{exact:true}).waitFor();
  await page.locator('#review [data-metric=p95]').click();
  assert.deepEqual(await rankedRows(page.locator('#members')),ranked);
  const file = join(dir,'inspect.json');
  assert.ok((await save(file)).equals(original),'both paths must download byte-identical incidents');
  assert.equal(page.url(),server.url);
  assert.equal(await page.locator('#when').innerText(),receipt);
  assert.deepEqual([...new Set(reads.filter(p => p !== '/api/monitor/browser'))],
    [base,base+'/evidence',base+'/preview',base+'/download']);
  await page.locator('#back').click();
  assert.ok(await failed.evaluate(el => el === document.activeElement));
  assert.equal(await page.locator('#state').innerText(),'Frozen');

  // Unload the live monitor before auditing offline requests. Its polling
  // continues while frozen, even when the original server has stopped.
  await page.goto('about:blank');
  await server.close();
  const offline = await openIncident(file);
  t.after(() => offline.close());
  const local = observe(page,offline);
  await page.goto(offline.url);
  await page.locator('[data-metric=p95]').click();
  await page.getByText(/Nearest rank 3 of 3/).waitFor();
  await page.getByRole('link',{name:/265 ms · Record/}).click();
  await page.getByRole('heading',{name:/Record .*list/}).waitFor();
  assert.ok(local.every(p => p === '/' || p === base || p === base+'/evidence'
    || /^\/api\/activity\/item\/\d+$/.test(p)),local.join(', '));
});

test('MCP only · both bookmarks and Inspect verify the same run without an Activity store', async t => {
  const {page,server,dir} = await launch(t, async dir => {
    await writeFile(join(dir,'desktop.log'),'');
    return monitorMcp(['--source','codex-desktop','--log-dir',dir]);
  },360);
  const reads = observe(page,server);
  const event = (sec,status,run) => `2026-12-07T10:42:0${sec}Z info [AppServerConnection] mcp_server_startup_status_updated server=docs status=${status} threadId=PRIVATE_${run} hostId=local\n`;
  await page.goto(server.url+'mcp?view=timeline');
  await page.locator('#source-count').getByText('1',{exact:true}).waitFor();
  const file = join(dir,'desktop.log');
  await appendFile(file,event(1,'failed','A') + event(1,'ready','A') + event(2,'ready','B'));
  await page.locator('#event-count').getByText('3',{exact:true}).waitFor();
  await page.locator('#issues-tab').click();
  await page.locator('#issues').getByText('Recovery not observed',{exact:true}).waitFor();
  const failure = await page.locator('#issues button').getAttribute('data-event');
  await page.locator('#issues button').click();
  await page.locator('#detail-fields').getByText(/byte 0/).waitFor();
  await page.keyboard.press('Escape');
  await appendFile(file,event(3,'ready','A'));
  await page.locator('#issues').getByText(/^Recovery observed/).waitFor();
  await page.goto(server.url+'activity');
  await page.locator('#timeline tr').nth(3).waitFor();
  const ready = await page.locator('#timeline button').first().getAttribute('data-event');
  await page.locator('#issues-tab').click();
  await page.locator('#issues').getByText(/^Recovery observed/).waitFor();
  assert.equal(await page.locator('#issues button').getAttribute('data-event'),failure);
  assert.ok(reads.every(path => ['/mcp','/activity','/api/mcp/events','/api/mcp/history','/api/mcp/snapshot',
    '/api/mcp/event/'+failure,'/api/traces/events','/api/traces/calls'].includes(path)),reads.join(', '));

  reads.length = 0;
  await page.locator('.tt-monitor').click();
  // The fourth event has pushed the original failure out of the three previews.
  const selected = page.locator('#notes button').filter({hasText:'Recovered after 2s'});
  await selected.click();
  const facts = await page.locator('#facts').innerText();
  assert.ok(facts.includes('Failure #'+failure+' at') && facts.includes('Ready #'+ready+' at'),facts);
  assert.match(facts,/Recovered after 2s/);
  assert.match(facts,/Excluded from this recovery check/);
  assert.doesNotMatch(facts,/PRIVATE_/);
  assert.equal(await page.locator('#server-search').getAttribute('href'),'/mcp?view=timeline');
  assert.equal(await page.locator('#find-open').isVisible(),false);
  assert.deepEqual([...new Set(reads)],['/monitor','/api/monitor/browser']);
  await page.locator('#back').click();
  assert.ok(await selected.evaluate(el => el === document.activeElement));
  assert.equal(await page.locator('#state').innerText(),'Frozen');
});

for (const replay of [false,true]) {
  test((replay ? 'trace replay' : 'AI collector') + ' · find a failed call from an unselected monitor', async t => {
    const args = replay ? ['--trace-replay','tests/fixtures/tool-trace/lifecycle.ndjson'] : ['--demo'];
    const {page,server} = await launch(t, () => monitorDesktop(args), 360);
    const reads = observe(page,server);
    const failure = replay ? 'tool_error' : 'execution_failed';
    await page.goto(server.url + (replay ? '' : '?view=tools'));
    const row = page.locator(`.event-row[data-outcome="${failure}"]`);
    // Press near the top edge. Revealing Return to live on focus used to
    // move this row below the pointer before the click could complete.
    await row.click({position:{x:24,y:12}});
    const id = await row.getAttribute('data-id');
    const detail = page.locator('#detail-content');
    await detail.getByText('Synthetic replay',{exact:true}).waitFor();
    const title = await page.locator('#detail-title').innerText();
    const time = await detail.locator('dt').getByText('Source time',{exact:true}).locator('+ dd').innerText();
    assert.match(time,/ UTC$/);
    assert.ok(reads.includes('/api/activity/events'));
    assert.ok(reads.every(p => ['/','/api/log-sources','/api/activity/events','/api/activity/snapshot','/api/activity/items',
      '/api/activity/sources','/api/activity/bins','/api/activity/item/'+id].includes(p)),reads.join(', '));

    reads.length = 0;
    const path = replay ? 'monitor' : 'monitor?source=999';
    // Find's minute ends at the last completed second. A startup receipt
    // can still be in progress when the first monitor frame arrives.
    const completed = !replay && page.waitForResponse(async r =>
      r.url() === server.url+'api/monitor/browser' &&
      (await r.json()).rows.some(row => row.notes.some(n => n.id === id && n.mark !== null)));
    await Promise.all([completed, page.goto(server.url + path)]);
    const empty = page.locator(replay ? '#empty' : '#missing');
    await empty.waitFor();
    const find = page.locator('#find-open');
    await find.click();
    await page.locator('#find-category').selectOption('tools');
    // Replay has no live source row. Search collector memory explicitly.
    if (replay) await page.getByLabel('Activity range').selectOption('retained');
    const hit = page.locator(`.find-hit[data-id="${id}"]`);
    const [detailRead] = await Promise.all([
      page.waitForRequest(r => new URL(r.url()).pathname === '/api/activity/item/'+id),
      hit.click(),
    ]);
    const query = new URL(detailRead.url()).searchParams;
    assert.ok(query.has('epoch') && query.has('as_of'));
    assert.equal(query.get('category'),'tools');
    assert.equal(query.has('since'),!replay);
    const result = page.locator('#find-detail');
    await result.getByRole('heading',{name:title,exact:true}).waitFor();
    await result.getByText('Synthetic replay',{exact:true}).waitFor();
    assert.equal(await result.locator('dt').getByText('Source time',{exact:true}).locator('+ dd').innerText(),time);
    assert.doesNotMatch(await result.innerText(),/PRIVATE_/);
    assert.deepEqual([...new Set(reads)], ['/monitor','/api/monitor/browser','/api/activity/items','/api/activity/item/'+id]);
    await page.keyboard.press('Escape');
    assert.ok(await hit.evaluate(el => el === document.activeElement));
    await page.keyboard.press('Escape');
    assert.ok(await find.evaluate(el => el === document.activeElement));
    assert.ok(await empty.isVisible());
    assert.equal(page.url(),server.url + path);
    assert.equal(await page.locator('#state').innerText(),'Frozen');
  });
}
