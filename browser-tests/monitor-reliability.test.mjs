import assert from 'node:assert/strict';
import { test } from 'node:test';
import { appendFile, mkdtemp, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { chromium, monitorDesktop, openIncident } from './helpers.mjs';
import { read } from './reliability-evidence.mjs';

const base = '/api/activity/reliability';

test('a frozen record resolves exactly one qualified group before summary pagination', async t => {
  const dir = await mkdtemp(join(tmpdir(),'tell-tail-anchored-'));
  t.after(() => rm(dir, {recursive:true,force:true}));
  const file = join(dir,'tools.ndjson');
  const calls = Array.from({length:32}, (_,i) => JSON.stringify({
    schema_version:1, source:'synthetic', source_epoch:'one', execution_id:'PRIVATE_SCOPE',
    event_id:'e'+i, call_id:'c'+i, tool:'search', server:'docs', phase:'completed',
    plugin:'provider-'+Math.min(i,30), execution_success:i !== 31, timestamp_ms:i+1,
  }));
  await writeFile(file, calls.join('\n')+'\n');
  const {url, close} = await monitorDesktop(['--trace-replay',file]);
  t.after(close);
  const first = await read(url, base+'?range=all&clock=receipt');
  assert.ok(first.next_href);
  const feed = await read(url, '/api/activity/items?category=tools');
  const anchor = feed.items.find(i => i.plugin === 'provider-30' && i.outcome === 'execution_failed').id;
  const href = first.href+'&anchor='+anchor;
  const selection = await read(url,href);
  assert.equal(selection.href, href);
  assert.equal(selection.total, 1);
  const [row] = selection.rows;
  assert.equal(row.dimensions.provider,'provider-30');
  assert.notEqual(row.group, anchor);
  assert.equal(row.metrics.calls.value,2);
  assert.equal(row.record_count,2);
  const failures = await read(url,row.metrics.reported_failure.href);
  assert.deepEqual(failures.rows.map(i=>i.id),[anchor]);
  assert.equal(failures.as_of,first.as_of);
  assert.equal((await read(url,row.preview_href)).records,2);
  assert.equal((await read(url,href.replace('by=tool','by=mcp'))).total,0);
  assert.equal((await read(url,href.replace('range=all','since=1&until=2'))).total,0);
  for (const path of [base+'?anchor=1&range=all',first.next_href+'&anchor=1',
    row.preview_href+'&anchor=1',row.metrics.calls.href+'&anchor=1',href+'&dataset=saved']) {
    assert.equal((await fetch(new URL(path,url))).status,400,path);
  }
  assert.equal((await fetch(new URL(href.replace(first.epoch,'old'),url))).status,410);
});

async function launch(t, args = ['--demo']) {
  const server = await monitorDesktop(args);
  t.after(() => server.close());
  const browser = await chromium.launch();
  t.after(() => browser.close());
  const page = await browser.newPage({viewport:{width:360,height:780}});
  page.setDefaultTimeout(7000);
  const errors = [];
  page.on('pageerror',e => errors.push(e.message));
  t.after(() => assert.deepEqual(errors,[]));
  await page.goto(server.url);
  return page;
}
async function inspectDemo(t) {
  const page = await launch(t);
  await page.locator('#notes button').filter({hasText:'status'}).click();
  return page;
}

test('Inspect looks up counts only on demand and holds the same pin across grouping and range changes', async t => {
  const page = await inspectDemo(t);
  const requests = [];
  page.on('request',r => { if (r.url().includes(base)) requests.push(new URL(r.url()).searchParams); });
  const pin = new URL(await page.locator('#record-link').getAttribute('href'),page.url()).searchParams;
  const panel = page.locator('#reliability');
  const count = key => panel.locator('[data-metric='+key+']');
  assert.equal(requests.length,0);
  await panel.locator('summary').first().click();
  await count('reported_failure').waitFor();
  assert.equal(await count('reported_failure').innerText(),'1');
  assert.equal(await count('calls').innerText(),'1');
  assert.equal(await page.locator('#nearby').evaluate(d=>d.open),false);
  assert.match(await panel.locator('.counts').first().innerText(),/No tool verdicts/);
  assert.equal(await count('p95').innerText(),'194 ms');
  assert.match(await panel.innerText(),/demo-deploy · status/);
  assert.equal(requests[0].get('anchor'),pin.get('id'));
  assert.equal(Number(requests[0].get('until'))-Number(requests[0].get('since')),60000);
  await page.getByLabel('Reliability group').selectOption('execution');
  await count('calls').getByText('4',{exact:true}).waitFor();
  await page.getByLabel('Reliability range').selectOption('all');
  await count('calls').waitFor();
  assert.ok(requests.at(-1).has('range','all'));
  for (const q of requests) {
    for (const name of ['epoch','as_of']) assert.equal(q.get(name),pin.get(name));
  }
  assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
  await page.locator('#prev').click();
  assert.equal(await panel.evaluate(d=>d.open),false);
  assert.equal(await count('calls').count(),0);
  await page.locator('#back').click();
  assert.equal(await panel.isVisible(),false);
  assert.equal(await page.locator('#state').innerText(),'Frozen');
});

test('compact and full counts keep exact values, units and both sides of each drill', async t => {
  const page = await inspectDemo(t);
  const large = '18446744073709551615';
  let data;
  await page.route('**/api/activity/reliability?*', async route => {
    data = await (await route.fetch()).json();
    const [row] = data.rows;
    row.metrics.calls.value = row.metrics.execution_known.value = large;
    row.metrics.execution_failed.value = '0';
    row.metrics.tool_known.value = '0';
    row.metrics.undated.value = '0';
    row.percentiles.p95.witness = null;
    await route.fulfill({json:data});
  });
  await page.locator('#reliability > summary').click();
  const counts = page.locator('#review .counts').first();
  await counts.waitFor();
  assert.match(await counts.innerText(), /No tool verdicts/);
  assert.equal(await counts.locator('[data-metric=undated]').count(), 0);
  const group = data.rows[0];
  const full = await page.context().browser().newPage();
  await full.route('**/api/activity/reliability?*', r => r.fulfill({json:data}));
  await full.goto(new URL('/activity/reliability',page.url()).href);
  const table = full.locator('#results tbody');
  await table.waitFor({timeout:5000});
  assert.match(await table.innerText(), /No tool verdicts/);
  assert.doesNotMatch(await table.innerText(), /NaN|Infinity/);
  assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
  for (const [key,value] of Object.entries({execution_failed:'0',execution_known:large,p50:'194 ms',p95:'Unavailable'})) {
    const cell = counts.locator(`[data-metric="${key}"]`);
    const link = table.locator(`td > a[data-metric="${key}"]`);
    assert.equal(await cell.textContent(),value);
    assert.equal(await link.textContent(),value);
    assert.equal(await cell.getAttribute('aria-label'),await link.getAttribute('aria-label'));
    const href = (group.metrics[key] ?? group.percentiles[key]).href;
    assert.equal(new URL(await link.getAttribute('href'),page.url()).search,new URL(href,page.url()).search);
    const read = page.waitForRequest(new URL(href,page.url()).href);
    await cell.click();
    await read;
  }
});

test('a hidden tab retries only its unfinished count at the same pin and Back cancels a drill', async t => {
  const page = await inspectDemo(t);
  const reads = [];
  page.on('request', r => {
    if (r.url().includes('/api/activity/')) reads.push(r.url());
  });
  const hide = hidden => page.evaluate(value => {
    if (value) Object.defineProperty(document,'hidden',{configurable:true,value:true});
    else delete document.hidden;
    document.dispatchEvent(new Event('visibilitychange'));
  },hidden);
  const first = Promise.withResolvers(), release = Promise.withResolvers();
  // Keep interception active while the aborted request settles. Removing
  // the last route can race the immediate retry on tab reveal.
  let intercepted = false;
  await page.route('**/api/activity/reliability?*', async route => {
    if (intercepted) return route.continue();
    intercepted = true;
    first.resolve();
    await release.promise;
    await route.fulfill({status:410}).catch(() => {});
  });
  await page.locator('#reliability > summary').click();
  await first.promise;
  await hide(true);
  release.resolve();
  await hide(false);
  const calls = page.locator('#review [data-metric=calls]');
  await calls.waitFor({timeout:3500});
  assert.deepEqual(reads,[reads[0],reads[0]]);
  await hide(true);
  await hide(false);
  // Hold the body after the response headers have arrived. Even a decoder
  // that finishes after Back must not expire or repaint a reopened review.
  await page.evaluate(() => {
    const json = Response.prototype.json;
    Response.prototype.json = async function() {
      const data = await json.call(this);
      if (this.url.includes('reliability/evidence?')) {
        await new Promise(resolve => { window.releaseDrill = resolve; });
      }
      return data;
    };
  });
  await calls.click();
  await page.waitForFunction(() => window.releaseDrill);
  await page.locator('#back').click();
  await page.evaluate(() => window.releaseDrill());
  assert.equal(await page.locator('#review').textContent(),'');
  assert.equal(await page.locator('#state').innerText(),'Frozen');
  assert.equal(reads.length,3);
  assert.ok(reads[2].includes('reliability/evidence?'));
});

test('Inspect follows ranked timings and individual calls without leaving the selected failure', async t => {
  const page = await inspectDemo(t);
  const receipt = await page.locator('#when').innerText();
  await page.locator('#reliability > summary').click();
  await page.getByLabel('Reliability group').selectOption('execution');
  const p95 = page.locator('[data-metric=p95]');
  await p95.press('Space');
  const records = page.locator('#members');
  await records.getByText(/Nearest rank 3 of 3/).waitFor();
  const witness = records.locator('tr[data-witness] button');
  const title = await witness.innerText();
  await witness.click();
  await records.getByRole('heading',{name:title+' · list'}).waitFor();
  await records.getByText('265 ms').waitFor();
  assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
  await records.getByText('Previous evidence').click();
  await records.getByText(/Nearest rank 3 of 3/).waitFor();
  await records.getByText('Return to counts').click();
  assert.ok(await p95.evaluate(b=>b===document.activeElement));
  await page.locator('[data-metric=reported_failure]').click();
  await records.locator('tbody').waitFor();
  assert.equal(await records.locator('tbody tr').count(),1);
  assert.match(await records.innerText(), /status/);
  assert.equal(await page.locator('#when').innerText(), receipt);
  await page.keyboard.press('Escape');
  assert.equal(await page.locator('#state').innerText(),'Frozen');
});

test('an MCP count keeps the matching Ready and failures pinned while intake advances', async t => {
  const dir = await mkdtemp(join(tmpdir(),'tt-mcp-review-'));
  t.after(() => rm(dir,{recursive:true,force:true}));
  const file = join(dir,'desktop.log');
  await writeFile(file,'');
  const page = await launch(t,['--source','codex-desktop','--log-dir',dir]);
  await page.locator('#name').getByText('Desktop logs').waitFor();
  const event = (n,status,run) => '2026-12-07T10:42:0'+n+'Z info [AppServerConnection] mcp_server_startup_status_updated server=docs status='+status+' threadId=PRIVATE_'+run+' hostId=local\n';
  await appendFile(file,event(1,'failed','A')+event(2,'ready','B')+event(3,'ready','A'));
  await page.locator('#notes button').filter({hasText:'Failed'}).first().click();
  await page.locator('#reliability > summary').click();
  await page.locator('[data-metric=recovered]').getByText('1',{exact:true}).click();
  const records = page.locator('#members');
  await appendFile(file,event(4,'failed','A'));
  await records.getByText(/^Ready record/).click();
  await records.getByText('2026-12-07T10:42:03.000Z',{exact:true}).waitFor();
  await records.getByText('Previous evidence').click();
  await records.getByText(/^Group /).click();
  await records.getByText('2026-12-07T10:42:01.000Z',{exact:true}).waitFor();
  assert.equal(await page.locator('[data-metric=failures]').innerText(),'1');
  assert.doesNotMatch(await records.innerText(),/PRIVATE/);
  await page.locator('#freeze').click();
  await page.locator('#finding').getByText('Unresolved').waitFor();
});

test('preview names the full frozen group, then saves the same records for offline review', async t => {
  const page = await inspectDemo(t);
  const receipt = await page.locator('#when').innerText();
  const panel = page.locator('#reliability');
  const preview = panel.getByRole('button',{name:'Preview incident export'});
  const save = panel.getByRole('button',{name:'Save selected incident'});
  const exports = [];
  page.on('request',r => {
    if (/reliability\/(preview|download)/.test(r.url())) exports.push(new URL(r.url()));
  });
  await panel.locator('summary').first().click();
  await page.getByLabel('Reliability group').selectOption('execution');
  await panel.locator('[data-metric=reported_failure]').click();
  await panel.locator('#members tbody').waitFor();
  assert.equal(await panel.locator('#members tr:has(td)').count(),1);
  assert.match(await panel.innerText(),/Export covers all 4 records/);
  assert.equal(await save.count(),0);
  assert.equal(exports.length,0);
  await preview.press('Space');
  await panel.getByText(/Omits prompts/).waitFor();
  assert.equal(exports.length,1);
  await panel.getByRole('button',{name:'4 records',exact:true}).click();
  await panel.locator('#members tr:has(td)').nth(3).waitFor();
  assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
  const event = page.waitForEvent('download');
  await save.press('Space');
  const download = await event;
  assert.equal(download.suggestedFilename(),'tell-tail-incident.json');
  assert.equal(exports.length,2);
  assert.equal(exports[0].search,exports[1].search);
  const chunks = [];
  for await (const chunk of await download.createReadStream()) chunks.push(chunk);
  const bytes = Buffer.concat(chunks);
  assert.ok((await panel.innerText()).includes(bytes.length+' bytes'));
  const bundle = JSON.parse(bytes);
  assert.equal(bundle.records.length,4);
  assert.equal(bundle.selection.by,'execution');
  assert.equal(bundle.relationships.members.reported_failure.length,1);
  assert.doesNotMatch(bytes.toString(),/PRIVATE_|demo-execution/);
  assert.equal(await page.locator('#when').innerText(),receipt);
  await page.getByLabel('Reliability group').selectOption('tool');
  await panel.getByText(/Export covers 1 record/).waitFor();
  assert.equal(await save.count(),0);
  const dir = await mkdtemp(join(tmpdir(),'tt-inspect-offline-'));
  t.after(() => rm(dir,{recursive:true,force:true}));
  const file = join(dir,download.suggestedFilename());
  await download.saveAs(file);
  const offline = await openIncident(file);
  t.after(() => offline.close());
  await page.goto(offline.url);
  await page.locator('.archive-focus [data-metric=reported_failure]').getByText('1',{exact:true}).waitFor();
});

test('an expired download clears the preview and never substitutes the current collector', async t => {
  const page = await inspectDemo(t);
  const receipt = await page.locator('#when').innerText();
  const requests = [];
  await page.route('**/reliability/download?*',r => {
    requests.push(r.request().url());
    return r.fulfill({status:410});
  });
  await page.locator('#reliability > summary').click();
  await page.getByText('Preview incident export').click();
  await page.getByText('Save selected incident').click();
  await page.locator('#review').getByText(/snapshot expired/).waitFor();
  assert.equal(requests.length,1);
  assert.equal(await page.getByText('Save selected incident').count(),0);
  assert.equal(await page.locator('#when').innerText(),receipt);
  assert.equal(await page.locator('#state').innerText(),'Frozen');
});

test('a late result explains the missing call without silently widening the interval', async t => {
  const page = await launch(t);
  const frame = await (await fetch(new URL('/api/monitor/browser',page.url()),
    {headers:{'X-Tell-Tail-Monitor':'1'}})).json();
  const note = frame.rows.find(row => row.measure.Calls).notes.find(n => n.title === 'status');
  note.investigation.first_ms = frame.at_ms - 90000;
  await page.route('**/api/monitor/browser', route => route.fulfill({json:frame}));
  const queries = [];
  await page.route('**/api/activity/reliability?*', async route => {
    const q = new URL(route.request().url()).searchParams;
    queries.push(q);
    const data = await (await route.fetch()).json();
    if (q.has('since')) data.rows = [];
    await route.fulfill({json:data});
  });
  await page.reload();
  await page.locator('#notes button').filter({hasText:'status'}).click();
  await page.locator('#reliability > summary').click();
  await page.locator('#review').getByText(/first receipt was earlier/).waitFor();
  assert.equal(queries.length,1);
  assert.equal(queries[0].get('clock'),'receipt');
  await page.getByLabel('Reliability range').selectOption('all');
  await page.locator('[data-metric=calls]').waitFor();
  assert.doesNotMatch(await page.locator('#review').innerText(),/first receipt was earlier/);
  assert.equal(queries[1].get('range'),'all');
  for (const k of ['epoch','as_of','anchor']) assert.equal(queries[0].get(k),queries[1].get(k));
});

test('a strip investigation uses exact receipt bounds and drops late evidence when the range changes', async t => {
  const page = await launch(t);
  await page.locator('#strip .failure').first().click();
  const pin = new URL(await page.locator('#record-link').getAttribute('href'), page.url()).searchParams;
  const bounds = [];
  await page.route('**/api/activity/reliability?*', async r => {
    const url = new URL(r.request().url());
    bounds.push(url.searchParams);
    await r.continue();
  });
  await page.locator('#reliability > summary').click();
  await page.getByLabel('Reliability range').selectOption('mark');
  const count = page.locator('[data-metric=calls]');
  await count.waitFor();
  const q = bounds.at(-1);
  assert.equal(q.get('as_of'),pin.get('as_of'));
  assert.equal(q.get('anchor'),pin.get('id'));
  assert.equal(Number(q.get('until'))-Number(q.get('since')),2000);
  assert.equal(Number(q.get('until')) % 1000,0);
  const started = page.waitForRequest('**/reliability/evidence?*');
  const {promise:release,resolve:resume} = Promise.withResolvers();
  await page.route('**/reliability/evidence?*', async r => {
    await release;
    await r.fulfill({status:410});
  });
  await count.click();
  await started;
  await page.getByLabel('Reliability range').selectOption('all');
  await count.waitFor();
  resume();
  await page.locator('#review').getByText('Preview incident export').click();
  await page.getByText('Save selected incident').waitFor();
  assert.equal(await page.locator('#members').innerText(),'');
  assert.equal(await page.locator('#state').innerText(),'Frozen');
});

test('a simultaneous Ready stays indeterminate in new incidents and is flagged in older ones', async t => {
  const dir = await mkdtemp(join(tmpdir(),'tt-simultaneous-'));
  t.after(() => rm(dir,{recursive:true,force:true}));
  const file = join(dir,'desktop.log');
  await writeFile(file,'');
  const page = await launch(t,['--source','codex-desktop','--log-dir',dir]);
  await page.locator('#name').getByText('Desktop logs').waitFor();
  await appendFile(file,['failed','ready'].map(status =>
    '2026-12-07T10:42:01Z info [AppServerConnection] mcp_server_startup_status_updated server=docs status='+status+' threadId=same hostId=local\n').join(''));
  await page.locator('#notes button').filter({hasText:'Ready'}).waitFor();
  await page.locator('#notes button').filter({hasText:'Failed'}).click();
  await page.locator('#facts').getByText(/Indeterminate/).waitFor();
  const timeline = await page.context().browser().newPage();
  await timeline.goto(new URL('/activity?view=problems',page.url()).href);
  await timeline.locator('.event-row').first().click();
  await timeline.locator('#detail-content').getByText('No matching recovery observed').waitFor({timeout:5000});
  assert.doesNotMatch(await timeline.locator('#rows').innerText(), /Recovery observed/);
  await timeline.close();
  await page.locator('#reliability > summary').click();
  await page.locator('[data-metric=recovered]').getByText('0',{exact:true}).waitFor();
  await page.getByText('Preview incident export').click();
  const event = page.waitForEvent('download');
  await page.getByText('Save selected incident').click();
  const json = join(dir,'new.json');
  await (await event).saveAs(json);
  for (const [path, count] of [[json,0],['tests/fixtures/mcp/tied-ready-v1.json',1]]) {
    const offline = await openIncident(path);
    t.after(() => offline.close());
    await page.goto(offline.url);
    const recovered = page.locator('[data-metric=recovered]');
    await recovered.waitFor();
    assert.equal(await recovered.innerText(),String(count));
    assert.equal((await page.locator('#coverage').innerText()).includes('Their order is unknown'),!!count);
    await page.locator('[data-metric=groups]').click();
    await page.getByText(count ? 'Ready observed' : 'Recovery indeterminate',{exact:true}).waitFor();
  }
});
