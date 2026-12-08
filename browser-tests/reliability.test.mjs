import assert from 'node:assert/strict';
import {test} from 'node:test';
import {mkdtemp, rm, appendFile, writeFile} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {setTimeout as delay} from 'node:timers/promises';
import {chromium, monitorDesktop} from './helpers.mjs';

async function read(url,href) {
  const r=await fetch(new URL(href,url));
  assert.equal(r.status,200,href);
  return r.json();
}
async function untilObserved(check) {
  const deadline=Date.now()+10_000;
  while (!await check()) {
    assert.ok(Date.now()<deadline,'Timed out waiting for the collector revision');
    await delay(25);
  }
}
async function apply(page,by) {
  await page.locator('[name=by]').selectOption(by);
  await page.locator('[name=range]').selectOption('all');
  await page.getByRole('button',{name:'Apply filters'}).click();
  await page.locator('#results table tbody tr').first().waitFor();
}
async function back(page) {await page.goBack();await page.locator('#results h2').waitFor();}

test('restoring a comparison page discards an older decoded response and opens one stream', async t=>{
  const server=await monitorDesktop(['--demo']);
  t.after(()=>server.close());
  const browser=await chromium.launch();
  t.after(()=>browser.close());
  const page=await browser.newPage();
  page.setDefaultTimeout(6000);
  await page.addInitScript(()=>{
    const json=Response.prototype.json;
    Response.prototype.json=async function(){
      const data=await json.call(this);
      if(!window.release && this.url.includes('/api/activity/reliability?')){
        await new Promise(resolve=>{window.release=resolve;});
        data.total=99999;
      }
      return data;
    };
    window.streams=0;
    window.EventSource=class extends EventSource {
      constructor(...args){super(...args);window.streams++;}
    };
  });
  await page.goto(server.url+'activity/reliability?range=all');
  await page.waitForFunction(()=>window.release);
  await page.evaluate(()=>{
    window.dispatchEvent(new PageTransitionEvent('pagehide',{persisted:true}));
    window.dispatchEvent(new PageTransitionEvent('pageshow',{persisted:true}));
  });
  await page.locator('#results h2').waitFor();
  await page.evaluate(()=>window.release());
  assert.equal(await page.locator('#results h2').count(),1);
  assert.doesNotMatch(await page.locator('#results').textContent(),/99999/);
  assert.equal(await page.evaluate(()=>window.streams),1);
});

test('tools and transport totals drill to the worked calls, missing verdicts and ranked witnesses',async t=>{
  const server=await monitorDesktop(['--trace-replay','tests/fixtures/tool-trace/reliability.ndjson']);
  t.after(()=>server.close());
  const browser=await chromium.launch();t.after(()=>browser.close());
  const page=await browser.newPage();
  const errors=[];page.on('pageerror',e=>errors.push(e.message));
  await page.goto(server.url);
  await page.getByRole('button',{name:'Tools & MCP'}).click();
  await page.getByRole('link',{name:'Reliability',exact:true}).click();
  await page.locator('#results h2').waitFor();
  // One undated result is visible even when all dated calls lie outside the last hour.
  await page.locator('p [data-metric=undated]').click();
  await page.getByText('No members at this snapshot.').waitFor({state:'hidden'});
  await page.getByRole('link',{name:/^Record /}).first().waitFor();
  assert.equal(await page.locator('tbody tr').count(),1);
  await back(page);
  for (const by of ['tool','transport']) {
    await apply(page,by);
    const summary=await read(server.url,'/api/activity/reliability'+new URL(page.url()).search);
    const row=summary.rows[0], rendered=await page.locator('#results').textContent();
    assert.match(rendered,/docs-transport/);
    if(by==='tool') assert.match(rendered,/docs-provider/);
    // Map fixture aliases through domain-local calls in the ordinary Activity store.
    const pin='epoch='+summary.epoch+'&as_of='+summary.as_of;
    const feed=await read(server.url,'/api/activity/items?category=tools&'+pin);
    const aliases=new Map();
    for (const item of feed.items) {
      const full=await read(server.url,'/api/activity/item/'+item.id+'?'+pin);
      const alias=full.facts.correlated ? 'C'+full.facts.call_id : 'U1';
      aliases.set(alias,item.id);
    }
    assert.deepEqual([...aliases.keys()].sort(),['C1','C2','C3','C4','U1']);
    const expected={
      calls:['C1','C2','C3','C4'],uncorrelated:['U1'],undated:['U1'],reported_failure:['C2','C3'],
      execution_failed:['C3'],execution_known:['C1','C2','C3'],execution_unknown:['C4'],
      tool_error:['C2'],tool_known:['C1','C2'],tool_unknown:['C3','C4'],timing_eligible:['C1','C2','C3','C4'],
      timed:['C1','C3','C2'],exit_failed:[],running:[],denied:[],cancelled:[],incomplete:[],conflict:[]
    };
    assert.deepEqual(Object.keys(row.metrics).sort(),Object.keys(expected).sort());
    for (const [metric,names] of Object.entries(expected)) {
      const link=page.locator('details [data-metric="'+metric+'"]');
      const cell=row.metrics[metric];
      assert.equal(await link.textContent(),String(names.length));
      const ui=new URL(await link.getAttribute('href'),server.url);
      const drill=await read(server.url,'/api/activity/reliability/evidence'+ui.search);
      assert.equal(drill.href,cell.href);
      assert.equal(drill.total,names.length);
      assert.deepEqual(drill.rows.map(r=>r.id).sort(),names.map(n=>aliases.get(n)).sort(),metric);
      for(const r of drill.rows){
        const full=await read(server.url,r.href);
        assert.equal(full.revision,r.revision);assert.deepEqual(full.facts,r.facts);assert.deepEqual(full.reliability_verdict,r.reliability_verdict);
        if(metric==='execution_failed') assert.equal(full.reliability_verdict.execution_basis,'host_verdict');
      }
    }
    for (const [metric,who,ms,rank] of [['p50','C3',90,2],['p95','C2',240,3]]) {
      await page.locator('[data-metric='+metric+']').click();
      await page.getByText('Nearest rank '+rank+' of 3 timed calls',{exact:false}).waitFor();
      assert.equal(await page.locator('tbody tr[data-witness] a').textContent(),'Record '+aliases.get(who));
      assert.deepEqual(await page.locator('tbody tr td:first-child a').allTextContents(),
        ['C1','C3','C2'].map(n=>'Record '+aliases.get(n)));
      await page.getByRole('link',{name:ms+' ms · Record '+aliases.get(who)}).click();
      await page.getByRole('heading',{name:'Record '+aliases.get(who)+' · docs.search'}).waitFor();
      assert.equal(await page.locator('dt').filter({hasText:/^Duration$/}).locator('+ dd').textContent(),ms+' ms');
      assert.equal(new URL(page.url()).searchParams.get('as_of'),summary.as_of);
      await back(page);await back(page);
      assert.equal(await page.evaluate(()=>document.activeElement.dataset.metric),metric);
    }
    for(const width of [1280,390,320]) {
      await page.setViewportSize({width,height:800});
      assert.equal(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth),true);
    }
  }
  assert.deepEqual(errors,[]);
});

test('passive MCP drill preserves the failure, matching ready and frozen counts during intake',async t=>{
  const dir=await mkdtemp(join(tmpdir(),'tell-tail-reliability-'));t.after(()=>rm(dir,{recursive:true,force:true}));
  const file=join(dir,'desktop.log');
  const line=(second,status,scope)=>'2026-11-19T12:00:0'+second+'Z info [AppServerConnection] mcp_server_startup_status_updated server=docs status='+status+' threadId=PRIVATE_'+scope+' hostId=local\n';
  await writeFile(file,line(1,'failed','A')+line(2,'ready','B')+line(3,'ready','A')+
    '2026-11-19T12:00:04Z warning [electron-message-handler] Failed to discover app tools error="MCP startup failed: timed out" server=docs\n');
  const server=await monitorDesktop(['--source','codex-desktop','--log-dir',dir]);t.after(()=>server.close());
  const browser=await chromium.launch();t.after(()=>browser.close());const page=await browser.newPage();
  await page.goto(server.url+'activity/reliability?by=mcp&range=all');
  const open=async metric=>{await page.locator('td > a[data-metric='+metric+']').click();await page.locator('#results tbody').waitFor();};
  await open('recovered');
  const list=page.url();
  await page.getByRole('link',{name:/^Ready record/}).click();
  await page.getByText('2026-11-19T12:00:03.000Z',{exact:true}).waitFor();
  await back(page);
  await page.getByRole('link',{name:/^Group /}).click();
  await page.getByRole('link',{name:/^Record /}).click();
  await page.getByRole('heading',{name:'Source references'}).waitFor();
  assert.equal(await page.locator('dt').filter({hasText:/^Phase$/}).locator('+ dd').textContent(),'startup');
  assert.equal(await page.locator('tbody tr').count(),1);
  await appendFile(file,line(5,'failed','A'));
  await untilObserved(async()=>{
    const s=await read(server.url,'/api/activity/reliability?range=all&by=mcp');
    return s.rows[0].metrics.failures.value===3;
  });
  await page.getByText(/New evidence available/).waitFor();
  await back(page);await back(page);assert.equal(page.url(),list);
  await back(page);
  assert.equal(await page.locator('td > a[data-metric=failures]').textContent(),'2');
  assert.equal(await page.locator('td > a[data-metric=recovered]').textContent(),'1');
  await page.getByRole('link',{name:'Refresh to current evidence'}).click();
  await page.locator('td > a[data-metric=failures]').waitFor();
  assert.equal(await page.locator('td > a[data-metric=failures]').textContent(),'3');
  assert.equal(await page.locator('td > a[data-metric=recovered]').textContent(),'0');
  assert.doesNotMatch(await page.locator('body').textContent(),/PRIVATE_/);
});

test('mirrored Claude failures count once, retain both provenance references, and expire explicitly', async t=>{
  const dir=await mkdtemp(join(tmpdir(),'tell-tail-reliability-mirror-'));t.after(()=>rm(dir,{recursive:true,force:true}));
  const serverLog=join(dir,'mcp-server-docs.log'), aggregate=join(dir,'mcp.log');
  const prefix='2026-11-19T12:00:';
  const ready=prefix+'03.000Z [docs] [info] Server started and connected successfully\n';
  await writeFile(serverLog,prefix+'00.000Z [docs] [info] Initializing server...\n'+
    prefix+'01.000Z [docs] [error] Server transport closed unexpectedly\n'+ready);
  await writeFile(aggregate,'');
  const server=await monitorDesktop(['--source','claude-desktop','--log-dir',dir]);t.after(()=>server.close());
  const browser=await chromium.launch();t.after(()=>browser.close());const page=await browser.newPage();
  await page.goto(server.url+'activity/reliability?range=all&by=mcp');
  await page.locator('td > a[data-metric=failures]').click();
  await page.getByRole('link',{name:/^Record /}).click();
  await page.getByRole('heading',{name:'Source references'}).waitFor();
  const frozen=page.url();
  assert.equal(await page.locator('tbody tr').count(),1);
  await appendFile(aggregate,prefix+'01.031Z [error] [docs] Server transport closed unexpectedly\n');
  await untilObserved(async()=>{
    const current=await read(server.url,'/api/activity/reliability?by=mcp&range=all');
    const members=await read(server.url,current.rows[0].metrics.failures.href);
    const detail=await read(server.url,members.rows[0].href);
    return detail.evidence.length===2;
  });
  await page.reload();await page.getByRole('heading',{name:'Source references'}).waitFor();
  assert.equal(await page.locator('tbody tr').count(),1);
  await page.getByRole('link',{name:'Refresh to current evidence'}).click();
  const failures=page.locator('td > a[data-metric=failures]');
  await failures.waitFor();assert.equal(await failures.textContent(),'1');
  await failures.click();await page.getByRole('link',{name:/^Record /}).click();
  await page.getByRole('heading',{name:'Source references'}).waitFor();
  const sources=await page.locator('tbody tr td:first-child').allTextContents();
  assert.equal(new Set(sources).size,2);
  assert.equal(new URL(frozen).searchParams.get('id'),new URL(page.url()).searchParams.get('id'));
  await appendFile(serverLog,ready.repeat(1010));
  await page.getByText(/This snapshot expired/).waitFor();
  assert.equal(await page.locator('#results a, #results tbody tr').count(),0);
  await page.goto(frozen);
  await page.getByText(/This snapshot expired/).waitFor();
  await page.getByRole('link',{name:'Refresh to current evidence'}).click();
  await page.locator('td > a[data-metric=failures]').waitFor();
  assert.equal(await page.locator('td > a[data-metric=failures]').textContent(),'0');
});

test('execution highlights resolve the failure-bearing revision and slowest eligible call',async t=>{
  const server=await monitorDesktop(['--trace-replay','tests/fixtures/tool-trace/reliability.ndjson']);t.after(()=>server.close());
  const data=await read(server.url,'/api/activity/reliability?by=execution&range=all');
  const group=data.rows.find(r=>r.metrics.calls.value===4);
  assert.ok(group.dimensions.scope);const detail=await read(server.url,group.investigation_href);
  const h=detail.selection.highlights;
  const failure=await read(server.url,h.first_failure.href),slow=await read(server.url,h.slowest.href);
  assert.equal(failure.occurred_ms,20);assert.equal(failure.tool_error,true);
  assert.equal(slow.duration_ms,240);assert.equal(failure.revision,slow.revision);
  assert.equal(h.recovery,null);assert.equal(h.first_gap,null);
});
