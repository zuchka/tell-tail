import {test} from 'node:test';
import {DatabaseSync} from 'node:sqlite';
import {batch,record} from './otlp-fixture.mjs';
import assert from 'node:assert/strict';
import {mkdtemp,mkdir,writeFile,rm,readFile,readdir,utimes} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join,resolve} from 'node:path';
import {execFileSync} from 'node:child_process';
import {chromium,monitorDesktop,root} from './helpers.mjs';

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
  const r=await fetch(new URL(href,server.url));assert.equal(r.status,200,href);
  const v=await r.json();assert.doesNotMatch(JSON.stringify(v),/PRIVATE_/);return v;
}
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
  const capture=()=>cli('desktop','--source','claude-desktop','--log-dir',claude,'--once','--output','json');
  // Process the aggregate before its authoritative per-server mirror, then reverse order.
  await utimes(join(claude,'mcp.log'),1700000002,1700000002);
  await utimes(join(claude,'mcp-server-docs.log'),1700000001,1700000001);
  capture();
  await utimes(join(claude,'mcp-server-docs.log'),1700000003,1700000003);
  capture();server=await start();
  await page.goto(server.url+'activity/reliability');
  await page.locator('[name=dataset]').selectOption('saved');await page.locator('[name=range]').selectOption('all');
  await page.locator('[name=by]').selectOption('mcp');await page.getByRole('button',{name:'Apply filters'}).click();
  await page.locator('td > a[data-metric=recovered]').waitFor();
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
