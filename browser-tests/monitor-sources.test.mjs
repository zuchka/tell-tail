import assert from 'node:assert/strict';
import { test } from 'node:test';
import { mkdtemp, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { monitor } from './helpers.mjs';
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
  const frame = await snapshot();
  assert.equal(frame.rows.length, 17);
  assert.equal(frame.rows[0].key, 'primary');
  assert.deepEqual(frame.rows.slice(1).map(r => r.revision), list.sources.map(s => s.session_id));
  assert.deepEqual((await snapshot()).rows.map(r => r.revision), frame.rows.map(r => r.revision));
  assert.equal((await fetch(server.url + 'api/snapshot')).headers.get('x-tell-tail-streams-available'), '4');
});
