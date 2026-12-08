import assert from 'node:assert/strict';
import { test } from 'node:test';
import { mkdtemp, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { chromium, monitorDesktop } from './helpers.mjs';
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

async function inspectDemo(t) {
  const server = await monitorDesktop(['--demo']);
  t.after(() => server.close());
  const browser = await chromium.launch();
  t.after(() => browser.close());
  const page = await browser.newPage({viewport:{width:360,height:780}});
  page.setDefaultTimeout(7000);
  const errors = [];
  page.on('pageerror',e => errors.push(e.message));
  t.after(() => assert.deepEqual(errors,[]));
  await page.goto(server.url);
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
