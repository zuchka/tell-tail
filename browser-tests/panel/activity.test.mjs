// Run with a desktop-panel build on macOS. The collector and plugin host here are isolated fixtures.
import test from 'node:test';
import assert from 'node:assert/strict';
import {spawn} from 'node:child_process';
import {createServer} from 'node:http';
import {createInterface} from 'node:readline';
import {mkdtemp, mkdir, writeFile, rm} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {chromium, root} from '../helpers.mjs';

test('panel isolates each chat, switches to desktop and rejects stale scope results',
  {timeout:60000}, async t => {
    const home = await mkdtemp(join(tmpdir(), 'tell-tail-panel-'));
    t.after(() => rm(home, {recursive:true, force:true}));
    const chatA = '01234567-89ab-7000-8000-000000000001';
    const chatB = '01234567-89ab-7000-8000-000000000002';
    let calls = [];
    let state = 'receiving';
    let legacy = false;
    const collector = createServer((req, res) => {
      const id = req.headers['x-tell-tail-thread'];
      const filtered = calls.filter(c => c.chat === id).map(c => c.row);
      const all = calls.map(c => c.row);
      const data = {
        '/api/traces/snapshot': {adapter:'codex-otlp-tool-result-v1',enabled:true,status:state,
          panel_scopes:legacy ? undefined : ['chat','desktop']},
        '/api/traces/panel/chat': {schema_version:1,scope:'chat',calls:filtered},
        '/api/traces/panel/desktop': {schema_version:1,scope:'desktop',calls:all},
        '/api/traces/calls': {schema_version:1,calls:all},
      }[req.url];
      assert.ok(data);
      res.writeHead(200, {'Content-Type':'application/json'}).end(JSON.stringify(data));
    });
    await new Promise(resolve => collector.listen(0, '127.0.0.1', resolve));
    t.after(() => collector.close());
    const dir = join(home, 'Library/Application Support/Tell-Tail');
    await mkdir(dir, {recursive:true});
    await writeFile(join(dir,'install.json'), JSON.stringify({
      config:join(home,'config.toml'), web_port:collector.address().port, trace_port:63701,
    }));
    const child = spawn(resolve(root, process.env.TELL_TAIL_PANEL_BIN || 'target/debug/tell-tail'),
      ['tracing','panel'], {env:{...process.env,HOME:home},stdio:['pipe','pipe','inherit']});
    t.after(() => child.kill());
    const pending = new Map();
    let id = 0;
    createInterface({input:child.stdout}).on('line', line => {
      const answer = JSON.parse(line);
      pending.get(answer.id)?.(answer);
      pending.delete(answer.id);
    });
    function send(msg) { child.stdin.write(JSON.stringify({jsonrpc:'2.0', ...msg})+'\n'); }
    async function request(method, params) {
      const key = ++id;
      const response = new Promise(resolve => pending.set(key, resolve));
      send({method,params,id:key});
      const msg = await response;
      assert.ok(!msg.error, JSON.stringify(msg.error));
      return msg.result;
    }
    await request('initialize', {protocolVersion:'2025-11-25',capabilities:{},clientInfo:{name:'test',version:'1'}});
    send({method:'notifications/initialized'});
    const {tools} = await request('tools/list', {});
    const open = tools.find(tool => tool._meta?.['openai/ui']?.entrypoints?.some(e => e.type === 'thread'));
    assert.equal(open.title,'Tell-Tail');
    assert.deepEqual(tools.find(tool => tool.name === 'tell_tail_recent_calls')._meta.ui.visibility, ['app']);
    const uri = open._meta.ui.resourceUri;
    const resources = await request('resources/list', {});
    assert.ok(resources.resources.some(resource => resource.uri === uri));
    const {contents} = await request('resources/read', {uri});
    assert.equal(contents[0].mimeType,'text/html;profile=mcp-app');
    const opened = await request('tools/call', {name:open.name,arguments:{}});
    assert.equal(opened.isError,false);

    const browser = await chromium.launch();
    t.after(() => browser.close());
    const feed = (args, meta) => request('tools/call', {name:'tell_tail_recent_calls',arguments:args,_meta:meta});
    const row = tool => ({tool,status:'completed',received_ms:Date.now()-2500,completed_ms:null,
      duration_ms:47,execution_success:tool==='alpha'?false:null,historical:false,inspection:{chat:'PRIVATE'}});
    for (const [index,useResource] of [true,false].entries()) {
      calls = [];
      const current = index === 0 ? chatA : chatB;
      const ownTool = index === 0 ? 'alpha' : 'beta';
      const otherTool = index === 0 ? 'beta' : 'alpha';
      const page = await browser.newPage({viewport:{width:380,height:560}});
      let holdDesktop;
      let desktopStarted;
      await page.exposeFunction('hostRequest', async (method, params) => {
        if (method === 'tools/call') params._meta = {threadId:current};
        const result = await request(method, params);
        if (holdDesktop && (method === 'resources/read' || params.arguments?.scope === 'desktop')) {
          desktopStarted();
          await holdDesktop;
        }
        return result;
      });
      await page.setContent('<iframe width="360" height="540" title="Tell-Tail" sandbox="allow-scripts"></iframe>');
      await page.evaluate(({html,useResource}) => {
        const frame = document.querySelector('iframe');
        window.addEventListener('message', async event => {
          const msg = event.data;
          if (event.source !== frame.contentWindow || msg.id == null) return;
          const result = msg.method === 'ui/initialize'
            ? {hostCapabilities:useResource ? {serverResources:{}} : {serverTools:{}}, hostContext:{theme:'light'}}
            : await window.hostRequest(msg.method, msg.params);
          frame.contentWindow.postMessage({jsonrpc:'2.0',id:msg.id,result}, '*');
        });
        frame.srcdoc = html;
      }, {html:contents[0].text,useResource});
      const frame = page.frameLocator('iframe');
      const toggle = frame.getByRole('switch', {name:'All desktop activity'});
      await frame.getByText('No tool results retained for this chat yet.').waitFor();
      assert.equal(await toggle.isChecked(), false);
      calls = [{chat:chatA, row:row('alpha')}, {chat:chatB, row:row('beta')}];
      await frame.getByRole('row').filter({hasText:ownTool}).waitFor();
      assert.equal(await frame.getByRole('row').filter({hasText:otherTool}).count(), 0);
      assert.equal(await frame.locator('#strip .mark').count(), 30);
      assert.equal(await frame.locator('#record-rate').innerText(), '1');
      assert.equal(await frame.locator('#strip .failure').count(), index === 0 ? 1 : 0);
      assert.equal(await frame.locator('tbody td:nth-child(2)').innerText(), index === 0 ? 'Execution failed' : 'Host completed');
      assert.equal(await frame.locator('body').evaluate(() => document.documentElement.scrollWidth <= innerWidth), true);
      await frame.getByRole('button', {name:ownTool}).click();
      await frame.locator('#facts').getByText(index === 0 ? /Host completed · Execution failed/ : /Execution verdict unavailable/).waitFor();
      assert.equal(await frame.locator('#preview').innerText(), ownTool);
      assert.equal(await frame.locator('#freeze').innerText(), 'Go live');
      const initial = calls;
      calls = [{chat:current, row:row('new-call')}, ...calls];
      state = 'quiet';
      await frame.locator('#status').getByText('Quiet').waitFor();
      assert.equal(await frame.locator('#preview').innerText(), ownTool);
      assert.equal(await frame.locator('#record-rate').innerText(), '1');
      await page.keyboard.press('Escape');
      assert.equal(await frame.locator('tbody tr').count(), 1);
      assert.equal(await frame.locator('#freeze').innerText(), 'Go live');
      await page.keyboard.press('Space');
      assert.equal(await frame.locator('#freeze').innerText(), 'Freeze');
      await frame.getByRole('button', {name:'new-call'}).waitFor();
      assert.equal(await frame.locator('#record-rate').innerText(), '2');
      calls = initial;
      state = 'receiving';
      await frame.locator('#strip .mark').first().click();
      await frame.getByText('No retained call in this interval.').waitFor();
      await toggle.check();
      assert.equal(await frame.locator('#preview').textContent(), '');
      await frame.getByRole('row').filter({hasText:otherTool}).waitFor();
      assert.equal(await frame.locator('tbody tr').count(), 2);
      assert.ok(!(await frame.locator('body').innerText()).includes('PRIVATE'));

      await frame.getByRole('button',{name:otherTool}).click();
      assert.equal(await frame.locator('#preview').innerText(), otherTool);
      await frame.locator(index === 0 ? '#prev' : '#next').click();
      assert.equal(await frame.locator('#preview').innerText(), ownTool);
      await frame.locator(index === 0 ? '#next' : '#prev').click();

      // Switch back with a desktop refresh in flight. Count any transient leak after the switch.
      let release;
      holdDesktop = new Promise(resolve => { release = resolve; });
      await new Promise(resolve => { desktopStarted = resolve; });
      assert.equal(await frame.locator('#preview').innerText(), otherTool);
      await toggle.uncheck();
      assert.equal(await frame.locator('#preview').textContent(), '');
      assert.equal(await frame.locator('#detail').isVisible(), false);
      assert.equal(await frame.locator('#freeze').textContent(), 'Freeze');
      assert.equal(await frame.getByRole('row').filter({hasText:otherTool}).count(), 0);
      await frame.locator('tbody').evaluate((body, other) => {
        window.leaked = false;
        new MutationObserver(records => {
          if (records.some(r => [...r.addedNodes].some(n => n.textContent.includes(other)))) window.leaked = true;
        }).observe(body, {childList:true});
      }, otherTool);
      release();
      await frame.getByRole('row').filter({hasText:ownTool}).waitFor();
      assert.equal(await frame.locator('body').evaluate(() => window.leaked), false);
      await page.close();
    }
    for (const meta of [{},{threadId:'unscoped'},{sessionId:chatA}]) {
      const result = await feed({}, meta);
      assert.deepEqual(result.structuredContent,{scope:'chat',status:'chat_unavailable',calls:[]});
    }
    legacy = true;
    assert.equal((await feed({}, {threadId:chatA})).structuredContent.status, 'upgrade_required');
    assert.equal((await feed({scope:'desktop'}, {})).structuredContent.calls.length,2);
  });
