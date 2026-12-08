import assert from 'node:assert/strict';
import { mkdir, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';
import { chromium, monitorDesktop } from './helpers.mjs';
import { batch, record } from './otlp-fixture.mjs';

test('two real files and two authenticated agents stay separate at wide and narrow widths', async t => {
  const dir = await mkdtemp(join(tmpdir(), 'tt-agents-'));
  t.after(() => rm(dir, {recursive:true, force:true}));
  const key = join(dir,'key'), config = join(dir,'otel.toml'), log = join(dir,'desktop');
  await mkdir(log);
  const server = await monitorDesktop(['--source','codex-desktop','--log-dir',log,'--trace-port','0',
    '--trace-token-file',key,'--trace-config-out',config,'--sources-file',join(dir,'registry.json')],
    {...process.env,HOME:dir,TELL_TAIL_HISTORY_DIR:join(dir,'history')});
  t.after(() => server.close());
  const endpoint = (await readFile(config,'utf8')).match(/endpoint = "([^"]+)"/)[1];
  const headers = {'Content-Type':'application/json','X-Tell-Tail-Action':'manage-sources',Origin:new URL(server.url).origin};
  for (const name of ['api.log','worker.log']) {
    const path = join(dir,name);
    await writeFile(path,'');
    assert.ok((await fetch(server.url+'api/log-sources',{method:'POST',headers,body:JSON.stringify({name,path})})).ok);
  }
  const token = 'c'.repeat(64);
  await mkdir(key+'.agents',{mode:0o700});
  await writeFile(key+'.agents/pi.grant',JSON.stringify({agent:'pi',port:Number(new URL(endpoint).port),token,inspect:true}),{mode:0o600});
  const send = async id => {
    const response = await fetch(new URL('/v1/agents/pi',endpoint), {method:'POST',
      headers:{'content-type':'application/json','x-tell-tail-probe-key':token},
      body: JSON.stringify({version:1, session:'PRIVATE_CHAT',call:id,parent:id==='PRIVATE_2'?'PRIVATE_1':undefined,tool:'read',phase:'failed',duration_ms:17,command:'PRIVATE_COMMAND',cwd:dir})});
    assert.equal(response.status,200);
  };
  assert.equal((await fetch(endpoint,{method:'POST',headers:{'content-type':'application/x-protobuf',
    'x-tell-tail-probe-key':(await readFile(key,'utf8')).trim()},body:batch([record('PRIVATE_1')])})).status,200);
  await send('PRIVATE_1');
  const browser = await chromium.launch();
  t.after(() => browser.close());
  const page = await browser.newPage({viewport:{width:1280,height:800}});
  page.setDefaultTimeout(7000);
  await page.goto(server.url+'monitor');
  const rows = page.locator('#rail .source');
  await rows.nth(3).waitFor();
  assert.deepEqual(await rows.locator('strong').allTextContents(),['api.log','worker.log','Codex','Pi']);
  await rows.nth(2).focus();
  await page.keyboard.press('ArrowDown');
  await page.waitForFunction(() => document.querySelector('#name').textContent==='Pi');
  await page.setViewportSize({width:360,height:760});
  await Promise.all([send('PRIVATE_2'), rows.last().click()]);
  await page.waitForFunction(() => document.querySelector('#rail').textContent.includes('2 failed'));
  const pageData = await (await fetch(server.url+'api/traces/calls')).json();
  const pi = pageData.calls.filter(c=>c.origin.agent==='pi');
  assert.equal(pi.length,2);
  const child = await (await fetch(server.url+'api/traces/call/'+pi[0].id+'?as_of='+pageData.as_of)).json();
  assert.equal(child.parent_id,pi[1].id);
  assert.doesNotMatch(JSON.stringify(child),/PRIVATE/);
  await page.locator('#notes button').first().click();
  const receipt = await page.locator('#when').innerText();
  await send('PRIVATE_3');
  await page.keyboard.press('Escape');
  assert.equal(await page.locator('#state').innerText(),'Frozen');
  assert.equal(await page.locator('#when').innerText(),receipt);
  await page.locator('#freeze').click();
  await page.waitForFunction(() => document.querySelector('#rail').textContent.includes('3 failed'));
  assert.ok(await page.evaluate(() => document.documentElement.scrollWidth<=innerWidth));
  assert.doesNotMatch(await page.locator('body').innerText(),/PRIVATE/);
  assert.doesNotMatch(await (await fetch(server.url+'api/monitor/browser')).text(),/PRIVATE/);
});
