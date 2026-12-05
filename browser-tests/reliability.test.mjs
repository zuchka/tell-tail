import assert from 'node:assert/strict';
import {test} from 'node:test';
import {mkdtemp, rm, appendFile, writeFile} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {chromium, monitorDesktop} from './helpers.mjs';

async function read(url,href) {
  const r=await fetch(new URL(href,url));
  assert.equal(r.status,200,href);
  return r.json();
}
async function apply(page,by) {
  await page.locator('[name=by]').selectOption(by);
  await page.locator('[name=range]').selectOption('all');
  await page.getByRole('button',{name:'Apply filters'}).click();
  await page.locator('#results table tbody tr').first().waitFor();
}
async function back(page) {await page.goBack();await page.locator('#results h2').waitFor();}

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
  await page.locator('#results summary').click();
  await page.locator('details [data-metric=undated]').click();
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
        assert.equal(full.revision,r.revision);assert.deepEqual(full.facts,r.facts);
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
