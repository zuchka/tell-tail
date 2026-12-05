import assert from 'node:assert/strict';
import {test} from 'node:test';
import {monitorDesktop} from './helpers.mjs';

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
