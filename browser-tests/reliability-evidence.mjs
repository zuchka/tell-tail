import assert from 'node:assert/strict';

export async function read(base,href){
  const response=await fetch(new URL(href,base));
  if(!response.ok)assert.fail(href+' returned '+response.status+' '+await response.text());
  return response.json();
}
// Traverse the public links, including continuation pages. Canonicalize only the
// identities the file deliberately replaces. Keep order, nulls and evidence values.
export async function pages(url,href){
  const first=await read(url,href),rows=[...first.rows];
  let next=first.next_href;
  while(next){const more=await read(url,next);assert.equal(more.offset,rows.length);rows.push(...more.rows);next=more.next_href;}
  assert.equal(rows.length,first.total);
  assert.equal(new Set(rows.map(r=>r.id)).size,rows.length);
  return {...first,rows};
}
export async function evidenceGraph(url,row){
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
