import {test} from 'node:test';
import assert from 'node:assert/strict';
import {mkdtemp,mkdir,writeFile,rm,readFile,readdir} from 'node:fs/promises';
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
  const start=async()=>{const s=await monitorDesktop(['--source','codex-desktop','--log-dir',logs],env);t.after(()=>s.close());return s;};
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
