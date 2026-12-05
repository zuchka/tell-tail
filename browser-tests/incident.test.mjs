import assert from 'node:assert/strict';
import {test} from 'node:test';
import {chromium,monitorDesktop,openIncident,root} from './helpers.mjs';

import {mkdtemp,mkdir,rm,writeFile,readFile,access} from 'node:fs/promises';
import {execFileSync,spawnSync} from 'node:child_process';
import {tmpdir} from 'node:os';
import {join,resolve} from 'node:path';

const worked=['--trace-replay','tests/fixtures/tool-trace/reliability.ndjson'];
async function read(base,href){
  const response=await fetch(new URL(href,base));
  if(!response.ok)assert.fail(href+' returned '+response.status+' '+await response.text());
  return response.json();
}
async function investigation(base,query){
  const summary=await read(base,'/api/activity/reliability?'+query);
  const row=summary.rows[0];
  const detail=await read(base,row.investigation_href);
  return {row,detail};
}
test('complete portable selection uses the preview pin and refuses expired evidence',async t=>{
  const live=await monitorDesktop(worked);t.after(()=>live.close());
  const {detail}=await investigation(live.url,'by=transport&range=all');
  const preview=await read(live.url,detail.selection.preview_href);
  const response=await fetch(new URL(preview.download_href,live.url));
  assert.match(response.headers.get('content-disposition'),/attachment/);
  const bytes=await response.arrayBuffer(),b=JSON.parse(new TextDecoder().decode(bytes));
  assert.equal(bytes.byteLength,preview.bytes);
  assert.equal(b.records.length,5);assert.equal(b.records.length,preview.records);
  assert.equal(b.relationships.members.calls.length,4);
  assert.equal(b.relationships.members.undated.length,1);
  assert.equal(b.relationships.percentiles.p95.rank,3);
  assert.equal((await fetch(new URL('/api/activity/reliability/preview?group=1&range=all',live.url))).status,400);
  const next=await monitorDesktop(worked);t.after(()=>next.close());
  assert.equal((await fetch(new URL(preview.download_href,next.url))).status,410);
});

test('saving requires an explicit preview and downloads the pinned bytes',async t=>{
  const live=await monitorDesktop(worked);t.after(()=>live.close());
  const {detail}=await investigation(live.url,'by=transport&range=all');
  const browser=await chromium.launch();t.after(()=>browser.close());
  const page=await browser.newPage();
  await page.goto(new URL('/activity/reliability'+new URL(detail.href,live.url).search,live.url).href);
  const save=page.getByRole('button',{name:'Save selected incident'});
  assert.equal(await save.count(),0);
  await page.getByRole('button',{name:'Preview incident export'}).click();
  await page.getByText(/Omits prompts/).waitFor();
  const event=page.waitForEvent('download');await save.click();
  const download=await event;
  assert.equal(download.suggestedFilename(),'tell-tail-incident.json');
  const chunks=[];for await(const chunk of await download.createReadStream())chunks.push(chunk);
  const preview=await read(live.url,detail.selection.preview_href);
  const expected=await fetch(new URL(preview.download_href,live.url));
  assert.deepEqual(Buffer.concat(chunks),Buffer.from(await expected.arrayBuffer()));
});

test('open an incident with the collector stopped and the replay removed',async t=>{
  const dir=await mkdtemp(join(tmpdir(),'tell-tail-offline-'));t.after(()=>rm(dir,{recursive:true,force:true}));
  const replay=join(dir,'PRIVATE_SOURCE.ndjson');
  await writeFile(replay,await readFile(resolve(root,worked[1])));
  const live=await monitorDesktop(['--trace-replay',replay]);t.after(()=>live.close());
  const {detail}=await investigation(live.url,'by=transport&range=all');
  const preview=await read(live.url,detail.selection.preview_href);
  const response=await fetch(new URL(preview.download_href,live.url));
  const file=join(dir,'incident.json');await writeFile(file,Buffer.from(await response.arrayBuffer()));
  await live.close();await rm(replay);
  const history=join(dir,'absent-history');
  const offline=await openIncident(file,{...process.env,TELL_TAIL_HISTORY_DIR:history});t.after(()=>offline.close());
  const browser=await chromium.launch();t.after(()=>browser.close());const page=await browser.newPage();
  const errors=[];page.on('pageerror',e=>errors.push(e.message));
  await page.goto(offline.url);await page.locator('[data-metric=p95]').click();
  await page.getByText(/Nearest rank 3 of 3/).waitFor();
  await page.getByRole('link',{name:/240 ms · Record/}).click();
  await page.getByRole('heading',{name:/Record .*docs.search/}).waitFor();
  await page.getByRole('link',{name:'Incident overview'}).click();
  await page.getByRole('link',{name:'Investigate'}).click();
  await page.getByRole('heading',{name:'Highlights'}).waitFor();
  assert.equal(await page.getByRole('button',{name:/Save|Preview/}).count(),0);
  assert.equal((await fetch(offline.url+'api/activity/history')).status,404);
  assert.equal((await fetch(offline.url,{method:'POST'})).status,405);
  assert.equal((await fetch(offline.url,{headers:{origin:'https://example.org'}})).status,403);
  await assert.rejects(access(history));assert.deepEqual(errors,[]);
});

// Traverse the public links, including continuation pages. Canonicalize only the
// identities the file deliberately replaces. Keep order, nulls and evidence values.
async function pages(url,href){
  const first=await read(url,href),rows=[...first.rows];
  let next=first.next_href;
  while(next){const more=await read(url,next);assert.equal(more.offset,rows.length);rows.push(...more.rows);next=more.next_href;}
  assert.equal(rows.length,first.total);
  assert.equal(new Set(rows.map(r=>r.id)).size,rows.length);
  return {...first,rows};
}
async function evidenceGraph(url,row){
  const timeline=await pages(url,row.investigation_href),undated=await pages(url,row.metrics.undated.href);
  const references=new Map([...timeline.rows,...undated.rows].map(r=>[r.id,r]));
  const ordered=[...references.keys()].sort((a,b)=>Number(BigInt(a)-BigInt(b)));
  const rank=id=>{if(id==null)return null;assert.ok(references.has(id),id);return ordered.indexOf(id)+1;};
  const revisions=[...new Set([...references.values()].map(r=>r.revision))].sort((a,b)=>Number(BigInt(a)-BigInt(b)));
  const all=await pages(url,timeline.selection.incident_records.href);
  assert.equal(timeline.selection.incident_records.value,ordered.length);assert.deepEqual(all.rows.map(r=>r.id),ordered);
  const records=[],sourceNames=new Map(),scopes=new Map(),generations=new Map(),hrefs=new Map();
  const alias=(m,s)=>{if(s==null)return null;if(!m.has(s))m.set(s,m.size+1);return m.get(s);};
  for(const id of ordered){
    const r=references.get(id),d=await read(url,r.href);hrefs.set(r.href,id);assert.equal(d.id,id);assert.equal(d.revision,r.revision);
    const {call_id,event_id,...facts}=d.facts;
    const fields=['subject','client','adapter','server','plugin','outcome','source_level','occurred_ms','received_ms','completed_ms','terminal_received_ms','historical','duration_ms','duration_basis','execution_success','tool_error','gap_observed','gap_observed_ms','start_observed','completion_observed','reliability_verdict'];
    records.push({...Object.fromEntries(fields.map(k=>[k,d[k]])),facts,revision:revisions.indexOf(d.revision)+1,
      source:alias(sourceNames,d.source_ref),scope:alias(scopes,d.scope_ref),exit:d.inspection?.exit_code,
      evidence:d.evidence.map(e=>[alias(sourceNames,e.source),alias(generations,e.source+'|'+e.generation),e.offset])});
  }
  const ref=w=>{if(!w)return null;assert.equal(hrefs.get(w.href),w.id,w.href);return rank(w.id);};
  const ids=rows=>rows.map(r=>{assert.equal(references.get(r.id).revision,r.revision);return ref(r);});
  const members={},groups={},percentiles={};
  for(const [key,cell] of Object.entries(row.metrics)){
    const p=await pages(url,cell.href);
    assert.equal(p.total,cell.value,key);
    if(['groups','recovered','indeterminate','no_ready'].includes(key)){
      members[key]=p.rows.map(g=>rank(g.id));
      for(const group of p.rows){
        const failures=await pages(url,group.href);assert.equal(group.count,failures.total);
        groups[rank(group.id)]={failures:ids(failures.rows),status:group.status,ready:ref(group.witness)};
      }
    }else members[key]=ids(p.rows);
  }
  for(const [key,cell] of Object.entries(row.percentiles)){
    const p=await pages(url,cell.href),w=p.selection.witness;
    assert.deepEqual(w?.id,cell.witness?.id);
    assert.deepEqual(ids(p.rows),members.timed);
    if(w){
      assert.equal(p.rows[w.rank-1].id,w.id);
      if(w.sample_href){const at=await read(url,w.sample_href);assert.equal(at.rows[w.rank-at.offset-1].id,w.id);}
    }
    percentiles[key]=w?{id:ref(w),rank:w.rank,ms:w.ms,basis:w.basis}:null;
  }
  const h=timeline.selection.highlights,highlights={};
  for(const k of ['first_failure','undated_failure','first_gap','undated_gap','slowest']){
    highlights[k]=h[k]?{id:ref(h[k]),time:h[k].at_ms}:null;
  }
  highlights.recovery=h.recovery?{ready:ref(h.recovery.ready),failures:ids((await pages(url,h.recovery.failures_href)).rows)}:null;
  return {members,groups,percentiles,highlights,records,timeline:ids(timeline.rows),rates:row.rates};
}

for(const domain of ['tool','mcp']){
  test(domain+' export reproduces every member, revision, rank and witness after shutdown',async t=>{
    const dir=await mkdtemp(join(tmpdir(),'tell-tail-parity-'));t.after(()=>rm(dir,{recursive:true,force:true}));
    const logs=join(dir,'logs');await mkdir(logs);
    let args,query,env={...process.env,TELL_TAIL_HISTORY_DIR:join(dir,'history')};
    const cli=(...args)=>execFileSync(resolve(root,process.env.TELL_TAIL_BIN||'target/debug/tell-tail'),args,{cwd:root,env,encoding:'utf8'});
    if(domain==='tool'){
      // Materialize a saved execution with a conflicting terminal, duration ties and a witness past page one.
      const sample=JSON.parse((await readFile(resolve(root,worked[1]),'utf8')).split('\n')[0]);
      const rows=Array.from({length:125},(_,i)=>({...sample,timestamp_ms:i+1,event_id:'PRIVATE_EVT_'+i,
        call_id:'PRIVATE_CALL_'+i,duration_ms:Math.floor(i/2),execution_success:i%4!==0,tool_error:i%9===0}));
      rows.push({...rows[10],event_id:'PRIVATE_OTHER',execution_success:false});
      const file=join(logs,'PRIVATE_INPUT.ndjson');await writeFile(file,rows.map(r=>JSON.stringify(r)).join('\n'));
      cli('history','enable');cli('history','import','--file',file,'--apply');
      args=['--source','codex-desktop','--log-dir',logs];query='dataset=saved&range=all&by=execution';
    }else{
      const line=(second,status,scope)=>'2026-11-19T12:00:0'+second+'Z info [AppServerConnection] mcp_server_startup_status_updated server=docs status='+status+' threadId=PRIVATE_'+scope+' hostId=local\n';
      await writeFile(join(logs,'desktop.log'),line(0,'failed','A')+line(1,'failed','A')+line(2,'ready','B')+line(3,'ready','A')+line(4,'failed','C')+
        '2026-11-19T12:00:05Z warning [electron-message-handler] Failed to discover app tools error="MCP startup failed: timed out" server=docs\n');
      args=['--source','codex-desktop','--log-dir',logs];query='range=all&by=mcp';
    }
    const live=await monitorDesktop(args,env);t.after(()=>live.close());
    const {row,detail}=await investigation(live.url,query);
    const original=await evidenceGraph(live.url,row);
    if(domain==='tool'){
      assert.equal(original.members.conflict.length,1);
      assert.ok(original.percentiles.p95.rank>100);
    }else{
      for(const k of ['recovered','no_ready','indeterminate'])assert.equal(original.members[k].length,1,k);
      assert.equal(original.highlights.recovery.failures.length,2);
    }
    const preview=await read(live.url,detail.selection.preview_href);
    const response=await fetch(new URL(preview.download_href,live.url));assert.equal(response.status,200);
    const bytes=Buffer.from(await response.arrayBuffer()),file=join(dir,'incident.json');
    assert.doesNotMatch(bytes.toString(),/PRIVATE_|localhost|127\.0\.0\.1/);await writeFile(file,bytes);
    await live.close();await rm(logs,{recursive:true});await rm(env.TELL_TAIL_HISTORY_DIR,{recursive:true,force:true});
    const offline=await openIncident(file,env);t.after(()=>offline.close());
    const summary=await read(offline.url,'/api/activity/reliability');assert.equal(summary.rows.length,1);
    assert.deepEqual(await evidenceGraph(offline.url,summary.rows[0]),original);
    await assert.rejects(access(env.TELL_TAIL_HISTORY_DIR));
    const drill=await read(offline.url,summary.rows[0].investigation_href);
    const witness=drill.rows[0];
    const wrong=new URL(witness.href,offline.url);wrong.searchParams.set('bundle','another-file');
    assert.equal((await fetch(wrong)).status,410);
    if(domain==='tool'){
      const ranked=await pages(offline.url,summary.rows[0].percentiles.p95.href);
      const href=ranked.selection.witness.sample_href;
      const sample=await read(offline.url,href);
      await offline.close();
      const reopened=await openIncident(file,env);t.after(()=>reopened.close());
      assert.deepEqual(await read(reopened.url,href),sample);
      assert.equal((await read(reopened.url,witness.href)).revision,witness.revision);
    }
    // An edited file must fail before announcing a listening address.
    const forged=JSON.parse(bytes);
    if(domain==='mcp')forged.relationships.groups[original.members.recovered[0]].ready=null;
    else forged.records[0].fact.raw_input='PRIVATE_FORGED';
    await writeFile(file,JSON.stringify(forged));
    const failed=spawnSync(resolve(root,process.env.TELL_TAIL_BIN||'target/debug/tell-tail'),['incident','open','--no-open',file],{encoding:'utf8',env,timeout:2000});
    assert.equal(failed.status,1);assert.doesNotMatch(failed.stderr,/Incident web|PRIVATE_FORGED/);
  });
}


test('over-limit exports stay complete by offering a smaller pinned interval',async t=>{
  const dir=await mkdtemp(join(tmpdir(),'tell-tail-limits-'));t.after(()=>rm(dir,{recursive:true,force:true}));
  const env={...process.env,TELL_TAIL_HISTORY_DIR:join(dir,'history')},logs=join(dir,'logs');await mkdir(logs);
  const cli=(...args)=>execFileSync(resolve(root,process.env.TELL_TAIL_BIN||'target/debug/tell-tail'),args,{cwd:root,env});
  const sample=JSON.parse((await readFile(resolve(root,worked[1]),'utf8')).split('\n')[0]),first=Date.UTC(2026,9,3);
  const file=join(dir,'calls.ndjson');
  const rows=Array.from({length:2050},(_,i)=>JSON.stringify({...sample,timestamp_ms:first+i*1000,
    tool:'tool'+('x'.repeat(119)),server:'server'+('s'.repeat(115)),plugin:'provider'+('p'.repeat(115)),event_id:'e'+i,call_id:'c'+i}));
  await writeFile(file,rows.join('\n'));cli('history','enable');cli('history','import','--file',file,'--apply');
  const live=await monitorDesktop(['--source','codex-desktop','--log-dir',logs],env);t.after(()=>live.close());
  const base='dataset=saved&by=tool&clock=source';
  const all=await investigation(live.url,base+'&range=all');
  assert.equal(all.row.metrics.calls.value,2050);
  const overBytes=await investigation(live.url,base+'&since='+first+'&until='+(first+1980*1000));
  assert.equal(overBytes.row.metrics.calls.value,1980);
  for(const {detail} of [all,overBytes]){
    for(const action of ['preview','download']){
      const r=await fetch(new URL(detail.selection.preview_href.replace('/preview?','/'+action+'?'),live.url));
      assert.equal(r.status,413);assert.match(await r.text(),/narrow the time range/);
    }
  }
  const browser=await chromium.launch();t.after(()=>browser.close());
  const page=await browser.newPage({timezoneId:'UTC'});
  await page.goto(new URL('/activity/reliability'+new URL(all.detail.href,live.url).search,live.url).href);
  await page.getByRole('button',{name:'Preview incident export'}).click();
  await page.getByLabel('From (local time)').fill('2026-10-03T00:00');
  await page.getByLabel('Until (exclusive, local time)').fill('2026-10-03T00:00:10');
  await page.getByRole('button',{name:'Show narrower selection'}).click();
  await page.getByRole('link',{name:'Investigate'}).click();
  await page.getByRole('button',{name:'Preview incident export'}).click();
  await page.getByRole('link',{name:'10 records'}).waitFor();
  assert.equal(new URL(page.url()).searchParams.get('as_of'),all.detail.as_of);
  await page.getByRole('button',{name:'Save selected incident'}).waitFor();
  const narrow=await read(live.url,'/api/activity/reliability/evidence'+new URL(page.url()).search);
  const ok=await read(live.url,narrow.selection.preview_href);
  cli('history','purge');
  assert.equal((await fetch(new URL(ok.download_href,live.url))).status,410);
});

test('per-call gap, failure with missing terminal time and undated members survive offline',async t=>{
  const dir=await mkdtemp(join(tmpdir(),'tell-tail-gap-'));t.after(()=>rm(dir,{recursive:true,force:true}));
  const input=join(dir,'input.ndjson'),template=JSON.parse((await readFile(resolve(root,worked[1]),'utf8')).split('\n')[0]);
  const line=(id,phase,time)=>({...template,call_id:id,event_id:id+phase,phase,timestamp_ms:time,
    execution_success:phase==='completed'?false:undefined,tool_error:undefined,duration_ms:undefined});
  const rows=[line('gap','started',12),line('late','started',10),line('late','completed',undefined),
    line('observed','completed',17),line('undated','completed',undefined)];
  await writeFile(input,rows.map(r=>JSON.stringify(r)).join('\n'));
  const live=await monitorDesktop(['--trace-replay',input]);t.after(()=>live.close());
  const {row,detail}=await investigation(live.url,'by=execution&since=10&until=20');
  const g=await evidenceGraph(live.url,row);
  assert.equal(g.members.undated.length,1);assert.equal(g.timeline.length,3);
  assert.equal(g.highlights.first_failure.time,17);
  assert.ok(g.highlights.undated_failure);
  assert.equal(g.highlights.first_gap.time,g.records[g.highlights.first_gap.id-1].gap_observed_ms);
  assert.ok(g.highlights.first_gap.time>20);
  const preview=await read(live.url,detail.selection.preview_href);
  assert.equal(preview.records,4);
  assert.equal((await pages(live.url,preview.records_href)).total,4);
  const file=join(dir,'incident.json');const r=await fetch(new URL(preview.download_href,live.url));
  await writeFile(file,Buffer.from(await r.arrayBuffer()));await live.close();await rm(input);
  const offline=await openIncident(file);t.after(()=>offline.close());
  const opened=await read(offline.url,'/api/activity/reliability');
  assert.deepEqual(await evidenceGraph(offline.url,opened.rows[0]),g);
});
