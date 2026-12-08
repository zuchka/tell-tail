import assert from 'node:assert/strict';
import { test } from 'node:test';
import { mkdtemp, writeFile, rm } from 'node:fs/promises';
import { join } from 'node:path';
import { tmpdir } from 'node:os';
import { chromium, monitorDesktop, monitorMcp } from './helpers.mjs';

async function launch(t, run, args) {
  const server = await run(args);
  t.after(() => server.close());
  const browser = await chromium.launch();
  t.after(() => browser.close());
  const page = await browser.newPage({viewport: {width:360,height:800}});
  page.setDefaultTimeout(8000);
  const errors = [];
  page.on('pageerror', error => errors.push(error.message));
  t.after(() => assert.deepEqual(errors, []));
  return { server, page };
}

test('a passive collector exposes counts while waiting for tool activity, without raw log bodies', async t => {
  const dir = await mkdtemp(join(tmpdir(),'tt-passive-'));
  t.after(() => rm(dir, {recursive:true,force:true}));
  await writeFile(join(dir,'desktop.log'),'INFO PRIVATE_BODY\nERROR PRIVATE_ERROR\n');
  const {server,page} = await launch(t,monitorDesktop,['--source','codex-desktop','--log-dir',dir]);
  await page.goto(server.url + 'monitor');
  await page.locator('#name').getByText('Desktop logs').waitFor();
  await page.locator('#coverage').getByText(/Aggregate counts only/).waitFor();
  const snapshot = await fetch(server.url + 'api/monitor/browser', {headers:{'X-Tell-Tail-Monitor':'1'}});
  const data = await snapshot.json();
  assert.deepEqual(data.rows.map(r=>r.key), ['desktop']);
  assert.match(data.rows[0].context.join(' '), /Session · 2 records/);
  assert.doesNotMatch(JSON.stringify(data), /PRIVATE/);
  await page.locator('#diagnostics').click();
  await page.locator('#total-records').getByText('2',{exact:true}).waitFor();
});
