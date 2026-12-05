import assert from 'node:assert/strict';
import {test} from 'node:test';
import {chromium,monitorDesktop,openIncident} from './helpers.mjs';

import {mkdtemp,rm,writeFile,readFile,access} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join} from 'node:path';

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
  await writeFile(replay,await readFile(worked[1]));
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
