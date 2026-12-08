import assert from 'node:assert/strict';
import { test } from 'node:test';
import { mkdtemp, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { monitorDesktop } from './helpers.mjs';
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
