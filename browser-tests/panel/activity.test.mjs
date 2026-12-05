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

test('thread panel discovers a live call through its MCP resource and app-tool fallback',
  {timeout:30000}, async t => {
    const home = await mkdtemp(join(tmpdir(), 'tell-tail-panel-'));
    t.after(() => rm(home, {recursive:true, force:true}));
    let calls = [];
    const collector = createServer((req, res) => {
      const data = {
        '/api/traces/snapshot': {adapter:'codex-otlp-tool-result-v1',enabled:true,status:'receiving'},
        '/api/traces/calls': {schema_version:1,calls},
      }[req.url];
      assert.ok(data, 'panel reads only snapshot and call list');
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
    for (const useResource of [true,false]) {
      calls = [];
      const page = await browser.newPage({viewport:{width:380,height:560}});
      await page.exposeFunction('hostRequest', request);
      await page.setContent('<iframe title="Tell-Tail" sandbox="allow-scripts"></iframe>');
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
      await frame.getByText('No tool results retained yet.', {exact:false}).waitFor();
      calls = [{
        tool:'mcp__example__lookup',status:'failed',received_ms:1700000000000,completed_ms:null,
        duration_ms:47,execution_success:false,historical:false,inspection:{chat:'PRIVATE'},
      }];
      await frame.getByRole('row').filter({hasText:'mcp__example__lookup'}).getByText('47 ms').waitFor({timeout:8000});
      assert.equal(await frame.getByText('Failed',{exact:true}).count(),1);
      assert.ok(!(await frame.locator('body').innerText()).includes('PRIVATE'));
      await page.close();
    }
  });
