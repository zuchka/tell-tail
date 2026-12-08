import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { parseMonitor } from '../web/monitor-frame.mjs';
import { nearbyEvents } from '../web/monitor-inspect.mjs';

const frame = parseMonitor(readFileSync(new URL('../tests/fixtures/monitor/browser.json', import.meta.url), 'utf8'));
const [api, , tools, server] = frame.rows;

test('an exact mark differs from the five seconds around a receipt', () => {
  const call = tools.notes[0];
  const options = {range:'near', source:'all', failures:true};
  const find = mark => nearbyEvents(frame, tools, call, mark, options).events.map(({item}) => item);
  assert.deepEqual(find(call.mark), [api.notes[1]]);
  assert.deepEqual(find(null), api.notes);
  assert.equal(nearbyEvents(frame, tools, call, null, {...options, source:'current'}).total, 0);
  assert.equal(nearbyEvents(frame, tools, undefined, null, options).total, 0);
});

test('linked events require the same reader and known run, even across gaps in the strip', () => {
  const options = {range:'retained', source:'linked'};
  const failure = server.notes[2];
  const match = nearbyEvents(frame, server, failure, null, options);
  assert.deepEqual(match.events, [{reader:server, item:server.notes[0]}]);
  assert.equal(nearbyEvents(frame, tools, tools.notes[0], null, options).total, 0);
  assert.equal(nearbyEvents(frame, server, failure, null, {...options, failures:true}).total, 0);
});

test('nearby results disclose incomplete evidence and bound a wide selection after filtering', () => {
  const many = {rows:Array.from({length:10}, () => structuredClone(api)), omitted:1};
  const result = nearbyEvents(many, many.rows[0], many.rows[0].notes[0], null, {source:'all'});
  assert.equal(result.total, 29);
  assert.equal(result.events.length, 20);
  assert.equal(result.partial, true);
  const evicted = {...server, notes:[]};
  assert.equal(nearbyEvents(frame, evicted, undefined, 15, {source:'current'}).partial,true);
});
