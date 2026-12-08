import {evidenceGraph,pages} from './reliability-evidence.mjs';
import {test} from 'node:test';
import {DatabaseSync} from 'node:sqlite';
import {attr,batch,record} from './otlp-fixture.mjs';
import assert from 'node:assert/strict';
import {mkdtemp,mkdir,writeFile,rm,readFile,readdir,utimes} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join,resolve} from 'node:path';
import {execFileSync} from 'node:child_process';
import {chromium,monitorDesktop,openIncident,root} from './helpers.mjs';

async function fixture(t) {
  const tmp=await mkdtemp(join(tmpdir(),'tell-tail-history-'));
  t.after(()=>rm(tmp,{recursive:true,force:true}));
  const dir=join(tmp,'db'), logs=join(tmp,'logs');await mkdir(logs);
  const env={...process.env,TELL_TAIL_HISTORY_DIR:dir};
  const cli=(...args)=>execFileSync(resolve(root,process.env.TELL_TAIL_BIN || 'target/debug/tell-tail'),args,{env,cwd:root,encoding:'utf8'});
  const start=async(...args)=>{const s=await monitorDesktop(['--source','codex-desktop','--log-dir',logs,...args],env);t.after(()=>s.close());return s;};
  return {tmp,dir,logs,cli,start};
}
async function json(server,href) {
  const r=await fetch(new URL(href,server.url));if(!r.ok)assert.fail(href+' returned '+r.status+' '+await r.text());
  const v=await r.json();assert.doesNotMatch(JSON.stringify(v),/PRIVATE_/);return v;
}
async function monitorPage(t,server,path='') {
  const browser=await chromium.launch();t.after(()=>browser.close());
  const page=await browser.newPage({viewport:{width:360,height:780}});
  page.setDefaultTimeout(6000);
  const errors=[],historyRequests=[];
  page.on('pageerror',e=>errors.push(e.message));
  t.after(()=>assert.deepEqual(errors,[]));
  page.on('request',r=>{
    if(/\/api\/activity\/(history|reliability)/.test(r.url())) historyRequests.push(new URL(r.url()));
  });
  await page.goto(server.url+path);
  const time=page.getByLabel('Time window',{exact:true});
  const panel=page.locator('#history-panel');
  return {browser,page,time,panel,historyRequests};
}

test('the time selector isolates saved and unmatched records and restores a frozen investigation',async t=>{
  const {tmp,cli,start}=await fixture(t);
  cli('history','enable','--days','3','--mib','12');
  cli('history','import','--file','tests/fixtures/tool-trace/reliability.ndjson','--apply');
  cli('history','disable');
  const server=await start();
  const {browser,page,time,panel,historyRequests}=await monitorPage(t,server);
  await page.locator('#inspect').click();
  const receipt=await page.locator('#clock').innerText();
  assert.deepEqual(historyRequests,[]);
  for(const [lane,n] of [['saved',4],['unmatched',1]]){
    const startIndex=historyRequests.length;
    const comparison=await browser.newPage();
    comparison.setDefaultTimeout(6000);
    await comparison.goto(server.url+'activity/reliability?dataset='+lane+'&range=all&by=tool&clock=source');
    await comparison.getByRole('link',{name:'Inspect',exact:true}).click();
    await comparison.getByText('Preview incident export').click();
    const url=comparison.waitForRequest('**/api/activity/reliability/download?*');
    const original=comparison.waitForEvent('download');
    await comparison.getByText('Save selected incident').click();
    const pin=new URL((await url).url());
    assert.equal(pin.searchParams.get('dataset'),lane);
    for(const key of ['epoch','as_of','floor']) assert.ok(pin.searchParams.has(key));
    const file=await original;
    const expected=await readFile(await file.path(),'utf8');
    await comparison.close();

    await time.selectOption(lane);
    await panel.getByText(/Capture disabled · 3 days · 12 MiB/).waitFor();
    assert.equal(await page.locator('#layout').isVisible(),false);
    assert.equal(await page.locator('#manage-monitor').isVisible(),false);
    assert.equal(await panel.getByRole('button',{name:'Save selected incident'}).count(),0);
    if(lane==='unmatched'){
      const one=panel.getByRole('button',{name:'Uncorrelated observations, 1'});
      assert.ok(await one.isVisible());
      assert.ok(await panel.getByRole('button',{name:'Missing source time, 1'}).isVisible());
      await one.click();
      await panel.locator('.members tbody').waitFor();
      await panel.getByText('Return to counts').click();
      await panel.getByLabel('Saved interval').selectOption('hour');
      await panel.getByText(/including records with no source time/).waitFor();
      assert.ok(await panel.getByRole('button',{name:'Missing source time, 1'}).isVisible());
      await panel.getByLabel('Saved interval').selectOption('all');
    }
    await panel.getByText('Preview incident export').click();
    await panel.getByText('Save selected incident').waitFor();
    await panel.getByRole('button',{name:n===1?'1 record':n+' records',exact:true}).click();
    await panel.locator('.members tbody').waitFor();
    assert.equal(await panel.locator('.members tbody tr').count(),n);
    await panel.getByRole('button',{name:/^Record /}).first().click();
    await panel.getByText('Imported history',{exact:true}).waitFor();
    assert.equal(new URL(await panel.locator('a').first().getAttribute('href'),server.url).searchParams.get('dataset'),lane);
    assert.doesNotMatch(await panel.innerText(),/PRIVATE/);
    assert.ok(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth));
    const downloaded=page.waitForEvent('download');
    await panel.getByText('Save selected incident').click();
    const path=join(tmp,lane+'.json');
    await (await downloaded).saveAs(path);
    const content=await readFile(path,'utf8');
    assert.doesNotMatch(content,/PRIVATE/);
    const downloads=historyRequests.slice(startIndex).filter(u=>u.pathname.endsWith('/download'));
    assert.deepEqual(downloads.map(u=>u.href),[pin.href]);
    assert.ok(content===expected,lane+' must export the same bytes as the frozen comparison');
    const bundle=JSON.parse(content);
    assert.equal(bundle.selection.dataset,lane);
    assert.equal(bundle.records.length,n);
    const offline=await openIncident(path);
    try {
      const {rows}=await json(offline,'/api/activity/reliability');
      const metric=lane==='saved'?'calls':'undated';
      assert.equal(rows[0].metrics[metric].value,n);
    } finally {await offline.close();}
  }
  await page.keyboard.press('Escape');
  assert.equal(await time.inputValue(),'minute');
  assert.ok(await page.locator('#detail').isVisible());
  assert.equal(await page.locator('#clock').innerText(),receipt);
  assert.equal(await page.locator('#state').innerText(),'Frozen');
  await time.selectOption('saved');
  await panel.getByText('Preview incident export').waitFor();
  await page.getByRole('button',{name:'Go live'}).click();
  await page.locator('#state').getByText('Live',{exact:true}).waitFor();
  assert.equal(await page.locator('#detail').isVisible(),false);
  assert.equal(await panel.locator('.members').count(),0);
});

test('saved group pages and time filters hold the same commit until Refresh',async t=>{
  const {tmp,cli,start}=await fixture(t);
  cli('history','enable');
  const file=join(tmp,'groups.ndjson');
  async function add(first,n) {
    await writeFile(file,Array.from({length:n},(_,i)=>JSON.stringify({
      schema_version:1,source:'fixture',source_epoch:'one',execution_id:'PRIVATE_ID',
      call_id:'c'+(first+i),tool:'tool'+(first+i),phase:'completed',duration_ms:31,
      timestamp_ms:first+i,execution_success:true,
    })).join('\n'));
    cli('history','import','--file',file,'--apply');
  }
  await add(1,28);
  const server=await start();
  const {time,panel,page}=await monitorPage(t,server,'monitor?source=999');
  await page.locator('#missing').waitFor();
  await time.selectOption('saved');
  const scope=panel.getByRole('link',{name:/Source and workspace/});
  const query=async()=>new URL(await scope.getAttribute('href'),server.url).searchParams;
  const first=await query();
  const group=panel.getByLabel('Group saved evidence by');
  const title=panel.locator('.archive-title');
  const initial=await title.innerText();
  await panel.locator('.archive-rail button').first().press('ArrowDown');
  assert.notEqual(await title.innerText(),initial);
  await add(29,1);
  await panel.getByText(/New committed evidence/).waitFor();
  await panel.getByText('Next groups').click();
  assert.ok((await query()).has('cursor'));
  await panel.getByText('Previous groups').click();
  assert.equal(await title.innerText(),initial);
  await group.selectOption('execution');
  const count=panel.locator('[data-metric=calls]');
  await count.getByText('28',{exact:true}).waitFor();
  assert.equal(await panel.locator('.archive-rail').count(),0);
  await panel.getByText('Preview incident export').click();
  await panel.getByText('Save selected incident').waitFor();
  await panel.getByLabel('Saved interval').selectOption('hour');
  await panel.getByText(/No retained observations/).waitFor();
  assert.equal(await panel.getByText('Save selected incident').count(),0);
  const hour=await query();
  assert.equal(hour.get('until')-hour.get('since'),3600000);
  await panel.getByLabel('Saved time basis').selectOption('receipt');
  const receipt=await query();
  for (const key of ['epoch','as_of','floor']) assert.equal(receipt.get(key),first.get(key));
  assert.equal(receipt.get('until'),hour.get('until'));
  assert.equal(receipt.get('clock'),'receipt');
  await panel.getByLabel('Saved interval').selectOption('all');
  await count.getByText('28',{exact:true}).waitFor();
  await panel.getByRole('button',{name:'Refresh'}).click();
  await count.getByText('29',{exact:true}).waitFor();
  assert.notEqual((await query()).get('as_of'),first.get('as_of'));
  await panel.getByRole('button',{name:/Back/}).click();
  await page.locator('#missing').waitFor();
});

test('a missing source can read history without enabling it, retry storage and expire on purge',async t=>{
  const {cli,start,dir}=await fixture(t);
  const {page,time,panel}=await monitorPage(t,await start(),'monitor?source=999');
  await page.locator('#missing').waitFor();
  await time.selectOption('unmatched');
  await panel.getByText(/history preview/).waitFor();
  await assert.rejects(readdir(dir),{code:'ENOENT'});
  cli('history','enable');
  await panel.getByRole('button',{name:'Refresh'}).click();
  await panel.getByText(/No retained observations/).waitFor();
  await panel.getByText(/Capture enabled/).waitFor();
  await page.route('**/api/activity/reliability?*',r=>r.fulfill({status:503}),{times:1});
  await time.selectOption('saved');
  await panel.getByText(/History unavailable/).waitFor();
  assert.equal(await panel.locator('a').count(),0);
  cli('history','import','--file','tests/fixtures/tool-trace/reliability.ndjson','--apply');
  await panel.getByRole('button',{name:'Refresh'}).click();
  await panel.getByText('Preview incident export').click();
  await panel.getByText('Save selected incident').waitFor();
  cli('history','purge');
  await panel.getByText(/snapshot expired/).waitFor();
  assert.equal(await panel.locator('a,.save-incident,.archive').count(),0);
  await time.selectOption('minute');
  await page.locator('#missing').waitFor();
  assert.equal(await time.evaluate(el=>el===document.activeElement),true);
});

test('restoring saved history checks retention without reloading the selected group',async t=>{
  const {cli,start}=await fixture(t);
  cli('history','enable');
  cli('history','import','--file','tests/fixtures/tool-trace/reliability.ndjson','--apply');
  const {page,time,panel,historyRequests}=await monitorPage(t,await start());
  await time.selectOption('saved');
  await panel.getByText(/Showing committed evidence/).waitFor();
  await panel.locator('[data-metric=calls]').click();
  await panel.locator('.members tbody').waitFor();
  const before=await panel.locator('.members').innerText();
  const reads=()=>historyRequests.filter(u=>u.pathname.includes('reliability')).map(u=>u.href);
  const initial=reads();
  await page.evaluate(()=>{
    Object.defineProperty(document,'hidden',{configurable:true,value:true});
    document.dispatchEvent(new Event('visibilitychange'));
  });
  const refreshed=page.waitForResponse('**/api/activity/history');
  await page.evaluate(()=>{
    delete document.hidden;
    document.dispatchEvent(new Event('visibilitychange'));
  });
  await refreshed;
  assert.equal(await panel.locator('.members').innerText(),before);
  assert.deepEqual(reads(),initial);
});

test('switching time scopes discards late history responses and preserves the live receipt',async t=>{
  const {dir,cli}=await fixture(t);
  cli('history','enable');
  cli('history','import','--file','tests/fixtures/tool-trace/reliability.ndjson','--apply');
  const server=await monitorDesktop(['--demo'],{...process.env,TELL_TAIL_HISTORY_DIR:dir});
  t.after(()=>server.close());
  const {page,time,panel}=await monitorPage(t,server);
  await page.locator('#notes button').filter({hasText:'status'}).click();
  const receipt=await page.locator('#when').innerText();
  await page.locator('#reliability > summary').click();
  await page.locator('#review [data-metric=calls]').click();
  await page.locator('#members tbody').waitFor();
  const records=await page.locator('#members').innerText();
  const held=Promise.withResolvers(),release=Promise.withResolvers();
  await page.route('**/api/activity/reliability?*',async route=>{
    const response=await route.fetch();
    held.resolve();
    await release.promise;
    await route.fulfill({response});
  },{times:1});
  await time.selectOption('saved');
  await held.promise;
  await time.selectOption('unmatched');
  await panel.getByRole('button',{name:'Uncorrelated observations, 1'}).waitFor();
  release.resolve();
  await panel.getByText('Preview incident export').click();
  await panel.getByText('Save selected incident').waitFor();
  assert.match(await panel.innerText(),/Export covers 1 record /);
  assert.equal(await panel.locator('[data-metric=calls]:visible').count(),0);
  await panel.getByRole('button',{name:/Back/}).press('Space');
  assert.equal(await page.locator('#when').innerText(),receipt);
  assert.equal(await page.locator('#members').innerText(),records);
  assert.equal(await page.locator('#state').innerText(),'Frozen');
});

test('a delayed live download cannot save under the selected archive',async t=>{
  const {dir}=await fixture(t);
  const server=await monitorDesktop(['--demo'],{...process.env,TELL_TAIL_HISTORY_DIR:dir});
  t.after(()=>server.close());
  const {page,time,panel}=await monitorPage(t,server);
  await page.locator('#notes button').filter({hasText:'status'}).click();
  await page.locator('#reliability > summary').click();
  await page.getByText('Preview incident export').click();
  const release=Promise.withResolvers();
  const downloads=[];
  page.on('download',d=>downloads.push(d.suggestedFilename()));
  await page.route('**/reliability/download?*',async route=>{
    const response=await route.fetch();
    await release.promise;
    await route.fulfill({response});
  });
  const requested=page.waitForRequest('**/reliability/download?*');
  const save=page.locator('#review .save-incident section > div > button');
  await save.click();
  await requested;
  await time.selectOption('unmatched');
  await panel.getByText(/history preview/).waitFor();
  release.resolve();
  await page.waitForFunction(()=>!document.querySelector('#review .save-incident section > div > button').disabled);
  await time.selectOption('minute');
  assert.ok(await save.isVisible());
  assert.deepEqual(downloads,[]);
});

test('saved and unmatched groups preview exactly their own retained incident',async t=>{
  const {cli,start}=await fixture(t);
  cli('history','enable');
  cli('history','import','--file','tests/fixtures/tool-trace/reliability.ndjson','--apply');
  const server=await start();
  for (const [dataset,size] of [['saved',4],['unmatched',1]]) {
    const page=await json(server,'/api/activity/reliability?dataset='+dataset+'&range=all');
    const [row]=page.rows;
    assert.equal(row.record_count,size);
    const investigation=await json(server,row.investigation_href);
    assert.equal(row.preview_href,investigation.selection.preview_href);
    const preview=await json(server,row.preview_href);
    assert.equal(preview.selection.dataset,dataset);
    assert.equal(preview.records,size);
    if(dataset==='saved') cli('history','disable');
    assert.deepEqual(await json(server,row.preview_href),preview);
  }
});

test('archived pages, witnesses and cursors resolve identical revisions across collector processes',async t=>{
  const {tmp,dir,cli,start}=await fixture(t);
  cli('history','enable');
  const file=join(tmp,'PRIVATE_SELECTION.ndjson');
  const rows=Array.from({length:155},(_,n)=>JSON.stringify({schema_version:1,source:'PRIVATE_SOURCE',source_epoch:'PRIVATE_EPOCH',execution_id:'PRIVATE_EXECUTION',call_id:'PRIVATE_'+n,phase:'completed',tool:'docs.search',server:'srv',plugin:'provider',duration_ms:n,timestamp_ms:10+n,execution_success:n%3!==0,tool_error:n%5===0}));
  await writeFile(file,rows.join('\n')); cli('history','import','--file',file,'--apply');
  let server=await start();
  const summary=await json(server,'/api/activity/reliability?dataset=saved&range=all');
  const row=summary.rows[0], paths=[summary.href], expected=new Map();
  for(const cell of Object.values(row.metrics)){
    let href=cell.href;const ids=new Set();
    while(href){paths.push(href);const page=await json(server,href);
      for(const record of page.rows){assert.ok(!ids.has(record.id));ids.add(record.id);expected.set(record.href,record.revision);}
      href=page.next_href;
    }
    assert.equal(ids.size,cell.value);
  }
  assert.equal(expected.size,155);
  const p=await json(server,row.percentiles.p95.href);
  assert.equal(p.selection.witness.ms,147);assert.equal(p.selection.witness.rank,148);
  paths.push(p.selection.witness.sample_href,p.selection.witness.href);
  const snapshots=[];
  for(const href of paths) snapshots.push([href,await json(server,href)]);
  await server.close();server=await start();
  for(const [href,value] of snapshots) assert.deepEqual(await json(server,href),value);
  for(const [href,revision] of expected) assert.equal((await json(server,href)).revision,revision);
  const token=(await json(server,row.metrics.calls.href)).next_href;
  assert.equal((await fetch(new URL(token.replace('metric=calls','metric=execution_known'),server.url))).status,400);
  cli('history','purge');
  for(const href of [summary.href,token,p.selection.witness.href]) assert.equal((await fetch(new URL(href,server.url))).status,410);
  for(const f of await readdir(dir))assert.ok(!(await readFile(join(dir,f))).includes('PRIVATE_'));
});

test('saved MCP recovery opens the same ready witness after restart and expires on purge',async t=>{
  const {tmp,logs,cli,start}=await fixture(t);
  const browser=await chromium.launch();t.after(()=>browser.close());const page=await browser.newPage();
  let server=await start();
  await page.goto(server.url+'activity/reliability?dataset=saved&range=all');
  await page.getByText(/history preview/).waitFor();
  cli('history','enable');
  // The first collector picks up enablement without being restarted.
  await page.waitForFunction(()=>document.readyState==='complete');
  const deadline=Date.now()+8000;
  while(JSON.parse(cli('history','status')).active_since_ms==null){
    assert.ok(Date.now()<deadline);await new Promise(r=>setTimeout(r,50));
  }
  await server.close();
  const claude=join(tmp,'claude');await mkdir(claude);
  await writeFile(join(claude,'mcp-server-docs.log'),
    '2026-11-19T12:00:00.000Z [docs] [info] Initializing server...\n'+
    '2026-11-19T12:00:01.000Z [docs] [error] Server transport closed unexpectedly\n'+
    '2026-11-19T12:00:03.000Z [docs] [info] Server started and connected successfully\n');
  await writeFile(join(claude,'mcp.log'),'2026-11-19T12:00:01.025Z [error] [docs] Server transport closed unexpectedly\n');
  const capture=()=>cli('ai','--source','claude-desktop','--log-dir',claude,'--once','--output','json');
  // Process the aggregate before its authoritative per-server mirror, then reverse order.
  await utimes(join(claude,'mcp.log'),1700000002,1700000002);
  await utimes(join(claude,'mcp-server-docs.log'),1700000001,1700000001);
  capture();
  await utimes(join(claude,'mcp-server-docs.log'),1700000003,1700000003);
  capture();server=await start();
  await page.goto(server.url);
  await page.getByLabel('Time window').selectOption('saved');
  await page.getByLabel('Group saved evidence by').selectOption('mcp');
  await page.locator('#history-results [data-metric=recovered]').click();
  await page.getByRole('button',{name:/^Ready record/}).click();
  await page.getByText('2026-11-19T12:00:03.000Z',{exact:true}).waitFor();
  assert.equal(await page.locator('#state').innerText(),'Frozen');
  await page.goto(server.url+'activity/reliability');
  await page.locator('[name=dataset]').selectOption('saved');await page.locator('[name=range]').selectOption('all');
  await page.locator('[name=by]').selectOption('mcp');await page.getByRole('button',{name:'Apply filters'}).click();
  await page.locator('td > a[data-metric=recovered]').waitFor();
  await page.locator('#status').getByText(/Saved history · Capture enabled · 7 days · 100 MiB/).waitFor();
  assert.equal(await page.locator('.archive-rail').count(),0);
  assert.match(await page.locator('.archive-totals').textContent(),/Groups with evidenced recovery 1/);
  assert.equal(await page.locator('td > a[data-metric=observations]').innerText(),'3');
  assert.equal(await page.locator('td > a[data-metric=failures]').innerText(),'1');
  await page.locator('td > a[data-metric=recovered]').click();
  const witness=page.getByRole('link',{name:/^Ready record/});await witness.waitFor();
  const bookmark=new URL(page.url()).pathname+new URL(page.url()).search;
  await witness.click();await page.getByText('2026-11-19T12:00:03.000Z',{exact:true}).waitFor();
  await server.close();server=await start();await page.goto(new URL(bookmark,server.url).href);
  await page.getByRole('link',{name:/^Group /}).click();
  await page.getByRole('link',{name:/^Record /}).click();
  await page.getByRole('heading',{name:'Source references'}).waitFor();
  assert.equal(await page.locator('tbody tr').count(),2);
  assert.match(page.url(),/dataset=saved/);
  cli('history','disable');
  await page.locator('#status').getByText(/Capture disabled/).waitFor();
  assert.equal(await page.locator('tbody tr').count(),2);
  cli('history','purge');await page.getByText(/snapshot expired/).waitFor();
  assert.equal(await page.locator('#results a').count(),0);
});

async function receiver(tmp,start) {
  const key=join(tmp,'key'),config=join(tmp,'config.toml');
  const server=await start('--trace-port','0','--trace-token-file',key,'--trace-config-out',config);
  const endpoint=(await readFile(config,'utf8')).match(/endpoint = "([^"]+)"/)[1];
  const headers={'content-type':'application/x-protobuf','x-tell-tail-probe-key':(await readFile(key,'utf8')).trim()};
  async function post(body) {
    const r=await fetch(endpoint,{method:'POST',headers,body});
    assert.equal(r.status,200);
  }
  return {server,post};
}

test('an explicitly imported OTLP batch reconciles with its authenticated live call', async t => {
  const {tmp,dir,cli,start}=await fixture(t);
  cli('history','enable');
  const file=join(tmp,'PRIVATE_SELECTED.pb');
  const {server,post}=await receiver(tmp,start);
  const body=batch([record('PRIVATE_NATIVE_ID')]);
  await post(body);
  const url='/api/activity/reliability?dataset=saved&range=all';
  const deadline=Date.now()+5000;
  let before;
  do {
    before=await json(server,url);
    if(before.rows.length) break;
    assert.ok(Date.now()<deadline);await new Promise(r=>setTimeout(r,40));
  } while(true);
  const member=async(summary)=>(await json(server,summary.rows[0].metrics.calls.href)).rows[0];
  const original=await member(before);
  await writeFile(file,body);
  const run=flag=>JSON.parse(cli('history','import','--file',file,'--format','otlp',flag));
  assert.equal(run('--dry-run').sources[0].selected,1);
  for(let i=0;i<2;i++){
    const report=run('--apply').sources[0];
    assert.equal(report.complete,true);assert.equal(report.committed_through,1);
    const after=await json(server,url);
    assert.equal(after.rows[0].metrics.calls.value,1);
    const matched=await member(after);
    assert.equal(matched.id,original.id);assert.equal(matched.revision,original.revision);
  }
  assert.deepEqual((await json(server,url.replace('saved','unmatched'))).rows,[]);
  await server.close();
  for(const f of await readdir(dir))assert.ok(!(await readFile(join(dir,f))).includes('PRIVATE_'));
});

test('live counts stay responsive during a locked archive and the next commit discloses the loss',async t=>{
  const {tmp,dir,cli,start}=await fixture(t);
  cli('history','enable');
  const {server,post}=await receiver(tmp,start);
  await post(batch([record('PRIVATE_BEFORE_LOCK')]));
  const until=async predicate=>{
    const deadline=Date.now()+8000;
    while(!(await predicate())) {assert.ok(Date.now()<deadline);await new Promise(r=>setTimeout(r,40));}
  };
  await until(()=>JSON.parse(cli('history','status')).records===1);
  const db=new DatabaseSync(join(dir,'history.sqlite3'));
  try {
    db.exec('BEGIN EXCLUSIVE; UPDATE versions SET saved=saved-1');
    const journal=await readFile(join(dir,'history.sqlite3-journal'));
    assert.ok(journal.length>512);assert.ok(!journal.includes('PRIVATE_'));
    for(let i=0;i<4;i++) await post(batch(Array.from({length:96},(_,j)=>record('PRIVATE_BUSY_'+(i*96+j)))));
    await until(async()=>{
      const v=await json(server,'/api/activity/reliability?range=all');
      return v.rows[0]?.metrics.calls.value===385;
    });
    // Hold beyond SQLite's bounded busy timeout so at least one complete write fails.
    await new Promise(r=>setTimeout(r,350));
    db.exec('ROLLBACK');
  } finally {db.close();}
  await post(batch([record('PRIVATE_AFTER_LOCK','false','mcp__codex_apps__afterlock')]));
  const url='/api/activity/reliability?dataset=saved&range=all';
  await until(async()=>{
    const data=await json(server,url);
    return data.rows.some(r=>r.metrics.calls.value===1 && r.metrics.execution_failed?.value===1);
  });
  const status=JSON.parse(cli('history','status'));
  assert.ok(status.gaps>0);
  assert.ok(status.records<386);
  assert.ok(status.last_gap_start_ms<=status.last_gap_end_ms);
});

for(const limit of ['age','size']) {
  test(`saved count and witness bookmarks expire together after ${limit} pruning`,async t=>{
    const {tmp,dir,cli,start}=await fixture(t);
    cli('history','enable','--days','1','--mib','1');
    const file=join(tmp,'selected.ndjson');
    const writeRows=async(first,n)=>writeFile(file,Array.from({length:n},(_,i)=>JSON.stringify({
      schema_version:1, source:'fixture',source_epoch:'original',execution_id:'PRIVATE_CHAT',
      call_id:'PRIVATE_'+(first+i),tool:'docs.search',phase:'completed',duration_ms:first+i,
      timestamp_ms:first+i,execution_success:true,
    })).join('\n'));
    const apply=()=>cli('history','import','--file',file,'--apply');
    await writeRows(1,8); apply();
    const server=await start(),url='/api/activity/reliability?dataset=saved&range=all';
    const summary=await json(server,url),row=summary.rows[0], members=await json(server,row.metrics.calls.href);
    const dist=await json(server,row.percentiles.p95.href);
    assert.equal(members.rows.length,8);
    if(limit==='age'){
      const db=new DatabaseSync(join(dir,'history.sqlite3'));
      try{db.exec('UPDATE versions SET saved=1');}finally{db.close();}
    }else{
      await writeRows(9,1600);apply();
    }
    const current=await json(server,url);
    for(const href of [summary.href,row.metrics.calls.href,members.rows[0].href,dist.selection.witness.href]){
      assert.equal((await fetch(new URL(href,server.url))).status,410,href);
    }
    if(limit==='age'){assert.deepEqual(current.rows,[]);return;}
    const retained=current.rows[0].metrics.calls;
    assert.ok(retained.value>0 && retained.value<1608);
    let href=retained.href;const ids=new Set();
    while(href){
      const page=await json(server,href);
      for(const record of page.rows){assert.ok(!ids.has(record.id));ids.add(record.id);}
      href=page.next_href;
    }
    assert.equal(ids.size,retained.value);
  });
}

test('a project-filtered CLI cohort preserves exact evidence across overlap, reimport and offline open',async t=>{
  const {tmp,dir,cli,start}=await fixture(t);
  const seed=(await readFile(join(root,'tests/fixtures/codex-rollout/exec-0.171.jsonl'),'utf8')).trim().split('\n').map(r=>JSON.parse(r));
  const header=seed[0],calls=seed.filter(r=>['function_call','function_call_output','item_completed'].includes(r.payload.type));
  const generated=Array.from({length:125},(_,i)=>calls.map(row=>{
    const r=structuredClone(row),p=r.payload,id='native_'+i;
    if(p.item){p.item.id=id;p.item.exit_code=i%7===0?2:0;p.item.duration={secs:0,nanos:i*1_000_000};}
    else p.call_id=id;
    return r;
  })).flat();
  const file=join(tmp,'PRIVATE_rollout.jsonl');
  const contents=[...seed.slice(0,3),...generated,seed.at(-1)].map(r=>JSON.stringify(r)).join('\n')+'\n';
  await writeFile(file,contents);
  const run=flag=>JSON.parse(cli('history','import','--file',file,'--format','codex-rollout',flag)).sources[0];
  assert.equal(run('--dry-run').selected,125);
  cli('history','enable');
  const project=JSON.parse(cli('history','workspace','--path','/PRIVATE/worktree','--alias','Demo')).id;
  const applied=run('--apply');assert.equal(applied.committed_through,125);
  const {server,post}=await receiver(tmp,start);
  const sources=await json(server,'/api/activity/sources');
  assert.deepEqual(sources.host_capabilities,JSON.parse(cli('doctor','--json')).host_capabilities);
  const cliHost=sources.host_capabilities.find(h=>h.adapter==='codex-rollout-v1');
  assert.equal(cliHost.mode,'Selected rollout file import');
  const base='/api/activity/reliability?dataset=saved&range=all&by=tool&client=codex_cli&project='+project;
  const summary=await json(server,base);assert.equal(summary.projects[project],'Demo');
  const row=summary.rows[0];assert.equal(row.metrics.calls.value,125);assert.equal(row.metrics.exit_failed.value,18);
  const graph=await evidenceGraph(server.url,row);assert.equal(graph.members.timed.length,125);assert.equal(graph.percentiles.p95.rank,119);
  const memberPage=await json(server,row.metrics.calls.href);
  assert.ok(memberPage.next_href);
  assert.equal((await fetch(new URL(memberPage.next_href.replace(project,'unknown'),server.url))).status,400);
  const originals=await pages(server.url,row.metrics.calls.href);
  const first=originals.rows.find(r=>r.duration_ms===0);
  const original=await json(server,first.href);
  assert.equal(original.client,'codex_cli');assert.equal(original.workspace.alias,'Demo');assert.equal(original.rollout.witnesses.length,3);
  const raw=Buffer.from(contents);
  for(const w of original.rollout.witnesses){assert.equal(w.file,applied.source_ref);const record=JSON.parse(raw.subarray(w.offset).toString().split('\n')[0]);assert.equal(record.payload.item?.id??record.payload.call_id,'native_0');}
  assert.equal((await json(server,base.replace(project,'unknown'))).rows.length,0);
  const before=JSON.parse(cli('history','status')).watermark;run('--apply');assert.equal(JSON.parse(cli('history','status')).watermark,before);

  const otlp=batch([Buffer.concat(Object.entries({'event.name':'codex.tool_result','tool_name':'exec_command',
    'conversation.id':header.payload.id,call_id:'native_0',duration_ms:'12',success:'true'}).map(([k,v])=>attr(k,v)))]);
  await post(otlp);
  const deadline=Date.now()+8000;let updated;
  do{updated=await json(server,base);if(updated.rows.length===2)break;assert.ok(Date.now()<deadline);await new Promise(r=>setTimeout(r,40));}while(true);
  const combined=new Set();
  for(const group of updated.rows){
    await evidenceGraph(server.url,group);
    for(const r of (await pages(server.url,group.metrics.calls.href)).rows){assert.ok(!combined.has(r.id));combined.add(r.id);}
  }
  assert.deepEqual(combined,new Set(originals.rows.map(r=>r.id)));
  const imported=await json(server,base+'&historical=true');
  assert.equal(imported.rows.reduce((n,r)=>n+r.metrics.calls.value,0),125);
  const liveCli=await json(server,base+'&historical=false');assert.equal(liveCli.rows.length,0);
  assert.deepEqual(await json(server,first.href),original);
  const merged=updated.rows.find(r=>r.dimensions.client==='codex_exporter');
  const matched=(await pages(server.url,merged.metrics.calls.href)).rows[0],detail=await json(server,matched.href);
  assert.equal(detail.id,first.id);assert.notEqual(detail.revision,first.revision);assert.equal(detail.rollout.exporter,true);
  assert.equal(detail.duration_ms,12);assert.equal(detail.rollout.fields.exit_code,2);
  const investigation=await json(server,merged.investigation_href),preview=await json(server,investigation.selection.preview_href);
  assert.equal(preview.cli_evidence,true);assert.equal(preview.workspace_context,true);
  const bytes=await (await fetch(new URL(preview.download_href,server.url))).text();assert.doesNotMatch(bytes,/PRIVATE_|call_smoke|native_0/);assert.ok(!bytes.includes(project));
  const bundle=join(tmp,'incident.json');await writeFile(bundle,bytes);
  const offline=await openIncident(bundle);t.after(()=>offline.close());
  const reopened=await json(offline,'/api/activity/reliability');assert.equal(reopened.incident.project,'project-1');
  assert.deepEqual(await evidenceGraph(offline.url,reopened.rows[0]),await evidenceGraph(server.url,merged));
  const offDetail=await json(offline,(await pages(offline.url,reopened.rows[0].metrics.calls.href)).rows[0].href);
  assert.deepEqual(offDetail.rollout.witnesses.map(w=>[w.shape,w.offset]),detail.rollout.witnesses.map(w=>[w.shape,w.offset]));
  assert.ok(offDetail.rollout.witnesses.every(w=>/^source-\d+$/.test(w.file)));
  const browser=await chromium.launch();t.after(()=>browser.close());const page=await browser.newPage();
  await page.goto(new URL('activity/reliability?'+new URL(updated.href,server.url).searchParams,server.url).href);
  const groups=page.locator('.archive-rail button');
  await groups.nth(1).waitFor();
  const pin=page.url();
  await groups.first().focus();await page.keyboard.press('ArrowDown');
  assert.equal(await groups.nth(1).getAttribute('aria-pressed'),'true');
  assert.equal(page.url(),pin);
  const selection=page.locator('.archive-focus');
  assert.ok((await selection.innerText()).includes(updated.rows[1].dimensions.client));
  await page.setViewportSize({width:360,height:780});
  assert.equal(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth),true);
  await selection.getByRole('link',{name:'Inspect'}).click();
  await page.getByRole('heading',{name:'Highlights'}).waitFor();
  assert.equal(new URL(page.url()).searchParams.get('as_of'),new URL(pin).searchParams.get('as_of'));
  await page.goBack();await groups.nth(1).waitFor();
  assert.equal(await groups.nth(1).getAttribute('aria-pressed'),'true');
  await groups.first().click();
  await page.locator('td > a[data-metric=calls]').first().click();await page.getByRole('link',{name:/^Record /}).first().click();
  await page.getByRole('heading',{name:'Codex CLI rollout evidence'}).waitFor();
  assert.equal(new URL(page.url()).searchParams.get('project'),project);
  await page.goto(new URL('activity',server.url).href);await page.locator('[data-view="sources"]').click();
  const capabilityRow=page.getByRole('row').filter({hasText:cliHost.adapter});
  await capabilityRow.waitFor();assert.ok((await capabilityRow.textContent()).includes(cliHost.limitations));
  for(const f of await readdir(dir))assert.ok(!(await readFile(join(dir,f))).includes('PRIVATE_'));
});

test('the workspace picker pages frozen IDs independently of metric members',async t=>{
  const {tmp,cli,start}=await fixture(t);
  cli('history','enable');
  const ids=new Set(),rows=[];
  for(let i=0;i<65;i++){
    const cwd='/PRIVATE_PROJECT/'+i;
    ids.add(JSON.parse(cli('history','workspace','--path',cwd,'--alias','Example')).id);
    rows.push(JSON.stringify({schema_version:1,source:'fixture',source_epoch:'one',execution_id:'fixture',call_id:'call'+i,
      tool:'read',phase:'completed',timestamp_ms:10,workspace:{cwd}}));
  }
  const file=join(tmp,'fixture.ndjson');await writeFile(file,rows.join('\n'));cli('history','import','--file',file,'--apply');
  const server=await start(),path='activity/reliability?dataset=saved&range=all';
  const summary=await json(server,'api/'+path);
  assert.equal(summary.rows[0].metrics.calls.value,65);
  assert.equal(Object.keys(summary.projects).length,64);
  const rest=await json(server,summary.projects_next_href);
  assert.deepEqual(new Set([...Object.keys(summary.projects),...Object.keys(rest.projects)]),ids);
  assert.equal(rest.projects_next_href,null);
  const id=Object.keys(rest.projects)[0];
  assert.equal((await fetch(new URL(summary.projects_next_href+'&project='+id,server.url))).status,400);
  const browser=await chromium.launch();t.after(()=>browser.close());const page=await browser.newPage();
  await page.goto(new URL(path,server.url).href);
  await page.getByRole('button',{name:'Load more workspaces'}).click();
  await page.locator('select[name=project] option[value="'+id+'"]').waitFor({state:'attached'});
  await page.locator('select[name=project]').selectOption(id);
  await page.getByRole('button',{name:'Apply filters'}).click();
  const link=page.locator('td > a[data-metric=calls]').first();
  await link.waitFor();assert.equal(await link.textContent(),'1');
  await link.click();
  const records=page.getByRole('link',{name:/^Record /});await records.first().waitFor();assert.equal(await records.count(),1);
});
