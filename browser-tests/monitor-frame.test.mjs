import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { advances, parseMonitor } from '../web/monitor-frame.mjs';

const json = readFileSync(new URL('../tests/fixtures/monitor/browser.json', import.meta.url), 'utf8');

test('an empty monitor can pin activity without guessing from its publication counter', () => {
  const frame = JSON.parse(json);
  frame.rows = [];
  const parse = as_of => parseMonitor(JSON.stringify({...frame, activity:{as_of, since_ms:1, partial:false, tool_status:'disabled'}}));
  const old = parse('18446744073709551615');
  const next = parse('0');
  next.sequence = '1000';
  assert.equal(advances(old, next), false);
  next.epoch = 'restart';
  assert.equal(advances(old, next), true);
  for (const id of [0, null, '18446744073709551616']) assert.throws(() => parse(id));
});

test('the terminal fixture has the same clock, intervals and evidence in the browser', () => {
  const frame = parseMonitor(json);
  const [api, worker, tools, server] = frame.rows;
  assert.equal(frame.at_ms, 38563000);
  assert.deepEqual(frame.activity, {
    as_of: '12', since_ms: frame.at_ms - 60000, partial: false, tool_status: 'receiving',
  });
  assert.notEqual(frame.activity.as_of, frame.sequence);
  assert.deepEqual(api.notes.map(n => n.mark), [29, 28, 27]);
  assert.equal(api.measure.Log.records, '7240');
  assert.equal(worker.status, 'Quiet');
  assert.equal(tools.measure.Calls.failed, '1');
  assert.equal(tools.notes[0].investigation.host, 'completed');
  assert.equal(tools.notes[0].investigation.verdict.nonzero_exit, 1);
  assert.equal(tools.notes[0].investigation.verdict.tool_error, null);
  assert.equal(server.notes[2].investigation.recovery.ready, server.notes[0].id);
  assert.equal(server.notes[1].investigation.recovery.state, 'other_run');
  assert.deepEqual(server.cues.flatMap((c,i) => c === 'None' ? [] : [[i,c]]), [[21,'OtherRun'],[24,'Recovery']]);
});

test('reject inconsistent, oversized or ambiguous snapshots before painting', () => {
  for (const change of [
    f => f.rows[0].marks.pop(), f => f.rows[0].notes[0].mark = 0,
    f => f.rows[1].measure.Log.errors = '1', f => f.rows[0].generation = 4,
    f => f.rows[2].key = f.rows[0].key, f => f.sequence = '18446744073709551616',
    f => f.rows[0].notes[0].title = '界'.repeat(180000), f => f.rows[2].measure = {},
    f => f.rows[0].notes[0].details = ['ok', 1], f => f.rows[0].cues[0] = 'Success',
    f => f.rows[2].notes[0].investigation.duration_ms = 12,
    f => f.rows[2].notes[0].investigation.plugin = {name:'unverified'},
    f => f.rows[2].notes[0].investigation.verdict.nonzero_exit = null,
    f => f.rows[2].notes[0].investigation.host = 'success',
    f => f.rows[3].notes[2].investigation.recovery.ready = f.rows[3].notes[1].id,
    f => f.rows[3].notes[2].investigation.recovery.ready_ms = f.rows[3].notes[2].investigation.occurred_ms,
  ]) {
    const f = JSON.parse(json);
    change(f);
    assert.throws(() => parseMonitor(JSON.stringify(f)), /invalid metrics frame/);
  }
  assert.throws(() => parseMonitor('{'), /valid JSON/);
});

test('skip duplicates and regressions, accept gaps, restarted readers and new sessions', () => {
  const a = parseMonitor(json);
  const b = parseMonitor(json);
  assert.equal(advances(a, b), false);
  b.sequence = '6';
  assert.equal(advances(a, b), false);
  b.sequence = '18446744073709551615';
  assert.equal(advances(a, b), true);
  b.rows[0].generation = '0';
  assert.equal(advances(a, b), false);
  b.rows[0].revision = 'restarted';
  assert.equal(advances(a, b), true);
  b.sequence = '0';
  b.epoch = 'new';
  assert.equal(advances(a, b), true);
});
