import {el} from './activity-format.mjs';
import {summary,evidence,record,stamp} from './reliability-render.mjs';

const $=id=>document.getElementById(id);
const base='/api/activity/reliability', path='/activity/reliability';
const form=document.querySelector('form'), results=$('results');
let events, request;

function pageURL(href) {
  const api=new URL(href,location.origin);
  // The detail API needs just the pin. Keep the drill and filters in its page URL.
  const id=api.pathname.match(/^\/api\/activity\/item\/(\d+)$/)?.[1];
  if (id) {
    const q=new URLSearchParams(location.search);
    q.set('epoch',api.searchParams.get('epoch')); q.set('as_of',api.searchParams.get('as_of')); q.set('id',id);
    return path+'?'+q;
  }
  return path+api.search;
}
function link(text,href) {const a=el('a','',text);a.href=pageURL(href);return a;}
function summaryQuery(params) {
  const q=new URLSearchParams(params);
  for (const key of ['id','group','metric','issue','cursor']) q.delete(key);
  return q;
}
function currentQuery(params) {
  const q=summaryQuery(params);
  q.delete('as_of');q.delete('epoch');
  if (Number(q.get('until'))-Number(q.get('since'))===3_600_000) {q.delete('since');q.delete('until');}
  return q;
}
function controls(q) {
  for(const key of ['by','clock','client','historical']) form.elements[key].value=q.get(key) ?? form.elements[key].options[0].value;
  const custom=q.has('until') && Number(q.get('until'))-Number(q.get('since'))!==3_600_000;
  if (custom && !form.elements.range.querySelector('[value=custom]')) form.elements.range.add(new Option('Selected interval','custom'));
  form.elements.range.value=custom?'custom':q.get('range')==='all'?'all':'hour';
  $('refresh').href=path+'?'+currentQuery(q);
  $('summary-link').href=path+'?'+summaryQuery(q);
}
form.addEventListener('submit',event=>{
  event.preventDefault();
  const q=new URLSearchParams(new FormData(form));
  if (q.get('range')==='custom') {
    const original=new URLSearchParams(location.search);
    q.set('since',original.get('since'));q.set('until',original.get('until'));
  }
  if (q.get('range')!=='all') q.delete('range');
  for(const key of ['client','historical']) if (!q.get(key)) q.delete(key);
  location.assign(path+'?'+q);
});
function frozen(q) {
  const interval=q.has('since')?stamp(Number(q.get('since')))+' to '+stamp(Number(q.get('until')))+' (exclusive)':'All retained times';
  $('bounds').textContent=interval+' · '+(q.get('clock')==='receipt'?'First receipt':'Source time')+' · Snapshot '+q.get('as_of');
}
function expired() {
  events?.close();results.replaceChildren();$('coverage').textContent='';
  $('summary-link').removeAttribute('href');
  $('status').textContent='This snapshot expired or the collector restarted. Refresh to current evidence to continue.';
}
function watch(q) {
  events=new EventSource('/api/activity/events');
  events.addEventListener('activity',e=>{
    const v=JSON.parse(e.data), at=BigInt(q.get('as_of'));
    if (v.collector_epoch!==q.get('epoch') || BigInt(v.oldest_watermark)>at) expired();
    else $('status').textContent=BigInt(v.watermark)>at?'New evidence available. This view is frozen.':'Showing frozen evidence.';
  });
  events.onerror=()=>{$('status').textContent='Live connection interrupted. This view is frozen.';};
}
const notes={
  evicted:'Older observations were evicted.',limited_history:'Some source history was omitted.',missing_roots:'Some source roots are missing.',
  projection_gap:'Intermediate trace revisions were missed or coalesced.',limited_discovery:'Source discovery was limited.',
  unread_sources:'Some source files could not be read.',unsupported:'Some records were unsupported or ignored.',rejected_trace:'Some trace batches were rejected.'
};
function coverage(c) {
  $('coverage').textContent=['Counts cover retained observations.', 'Tool telemetry: '+c.trace.replaceAll('_',' ')+'.',
    ...(c.demo?['Synthetic evidence.']:[]),
    ...(c.trace_enabled && c.result_only?['The live Codex exporter reports host results. Explicit tool-error flags are unavailable from this adapter.']:[]),
    ...Object.entries(notes).filter(([key])=>c[key]).map(([,note])=>note)].join(' ');
}
document.addEventListener('click',e=>{
  const a=e.target.closest('a');
  if (a && !e.metaKey && !e.ctrlKey && !e.shiftKey) {
    // The same drill may be linked from a count, a percentage and an expanded list.
    const same=[...document.links].filter(n=>n.href===a.href);
    history.replaceState({focus:a.href,occurrence:same.indexOf(a)},'');
  }
});
function restoreFocus() {
  const saved=history.state;
  if (!saved?.focus) return;
  const a=[...document.links].filter(n=>n.href===saved.focus)[saved.occurrence];
  if (a) {const details=a.closest('details');if(details) details.open=true;a.focus();}
}
async function load() {
  request?.abort();events?.close();request=new AbortController();
  results.replaceChildren();$('coverage').textContent='';
  const q=new URLSearchParams(location.search);
  controls(q);
  const id=q.get('id'), drill=q.has('metric');
  let endpoint=base+(drill?'/evidence':'')+'?'+q;
  if (q.has('id')) {
    if (!/^\d+$/.test(id) || !q.has('epoch') || !q.has('as_of')) {expired();return;}
    const pin=new URLSearchParams({epoch:q.get('epoch'),as_of:q.get('as_of')});
    endpoint='/api/activity/item/'+id+'?'+pin;
  }
  try {
    const r=await fetch(endpoint,{cache:'no-store',signal:request.signal});
    if(r.status===410){expired();return;}
    if(!r.ok)throw new Error('Could not read this selection (HTTP '+r.status+').');
    const data=await r.json();
    let pinned=q;
    if(id) {
      if(drill) {const parent=new URLSearchParams(q);parent.delete('id');const back=el('a','','Return to evidence list');back.href=path+'?'+parent;results.append(back);}
      record(results,data);
    } else {
      pinned=new URL(data.href,location.origin).searchParams;
      history.replaceState(history.state,'',path+'?'+pinned);controls(pinned);
      if(drill) evidence(results,data,link); else summary(results,data,pinned.get('by'),link);
      if(data.next_href){const nav=el('nav');nav.append(link('Next page',data.next_href));results.append(nav);}
      coverage(data.coverage);
    }
    frozen(pinned);$('status').textContent='Showing frozen evidence.';watch(pinned);restoreFocus();
  } catch(e) {
    if(e.name!=='AbortError') {results.replaceChildren();$('status').textContent=e.message;}
  }
}
window.addEventListener('pagehide',()=>{events?.close();request?.abort();});
window.addEventListener('pageshow',load);
