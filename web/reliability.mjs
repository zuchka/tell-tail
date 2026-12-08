import {frozenReader} from './frozen-read.mjs';
import {watchHistory} from './history-status.mjs';
import {offerSave} from './incident-export.mjs';
import {el} from './activity-format.mjs';
import {summary,historicalSummary,evidence,record,stamp,coverageText} from './reliability-render.mjs';

const $=id=>document.getElementById(id);
const base='/api/activity/reliability', path='/activity/reliability';
const form=document.querySelector('form'), results=$('results');
let request;
function stopWatching(){
  request?.abort();
  $('more-projects').hidden=true;
}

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
  q.delete('as_of');q.delete('epoch');q.delete('floor');
  if (Number(q.get('until'))-Number(q.get('since'))===3_600_000) {q.delete('since');q.delete('until');}
  return q;
}
function projectOptions(data) {
  const select=form.elements.project;
  for(const [id,alias] of Object.entries(data.projects??{})){
    const label=alias+' · '+id.slice(0,8);
    const option=[...select.options].find(o=>o.value===id);
    if(option)option.textContent=label;else select.add(new Option(label,id));
  }
  const button=$('more-projects');
  button.hidden=!data.projects_next_href;
  button.dataset.href=data.projects_next_href??'';
}
function projectPages(signal) {
  const button=$('more-projects');
  function failed() {
    button.disabled=false;
    $('status').textContent='Could not read the next page of workspaces.';
  }
  const reader=frozenReader(signal,expired,failed);
  button.disabled=false;
  button.addEventListener('click',()=>{
    button.disabled=true;
    reader.read(button.dataset.href,data=>{
      projectOptions(data);
      button.disabled=false;
    });
  },{signal});
}
function controls(q) {
  for(const key of ['dataset','by','clock','client','historical']) form.elements[key].value=q.get(key) ?? form.elements[key].options[0].value;
  const project=q.get('project');
  if(project && ![...form.elements.project.options].some(o=>o.value===project))form.elements.project.add(new Option(project,project));
  form.elements.project.value=project??'';
  const custom=q.has('until') && Number(q.get('until'))-Number(q.get('since'))!==3_600_000;
  if (custom && !form.elements.range.querySelector('[value=custom]')) form.elements.range.add(new Option('Selected interval','custom'));
  form.elements.range.value=custom?'custom':q.get('range')==='all'?'all':'hour';
  $('refresh').textContent=q.has('dataset')?'Latest saved snapshot':'Refresh to current evidence';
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
  for(const key of ['dataset','client','historical','project']) if (!q.get(key)) q.delete(key);
  location.assign(path+'?'+q);
});
function frozen(q) {
  const interval=q.has('since')?stamp(Number(q.get('since')))+' to '+stamp(Number(q.get('until')))+' (exclusive)':'All retained times';
  $('bounds').textContent=interval+' · '+(q.get('clock')==='receipt'?'First receipt':'Source time')+' · Snapshot '+q.get('as_of');
}
function expired() {
  stopWatching();results.replaceChildren();$('coverage').textContent='';
  $('summary-link').removeAttribute('href');
  $('status').textContent='This snapshot expired or the collector restarted. Refresh to current evidence to continue.';
}
function watch(q,signal) {
  if(q.has('dataset')){
    const prefix=q.get('dataset')==='unmatched'?'Unmatched imports':'Saved history';
    watchHistory(q,signal,message=>{$('status').textContent=prefix+' · '+message;},expired);
    return;
  }
  const events=new EventSource('/api/activity/events');
  signal.addEventListener('abort',()=>events.close(),{once:true});
  events.addEventListener('activity',e=>{
    const v=JSON.parse(e.data), at=BigInt(q.get('as_of'));
    if (v.collector_epoch!==q.get('epoch') || BigInt(v.oldest_watermark)>at) expired();
    else $('status').textContent=BigInt(v.watermark)>at?'New evidence available. This view is frozen.':'Showing frozen evidence.';
  },{signal});
  events.addEventListener('error',()=>{$('status').textContent='Live connection interrupted. This view is frozen.';},{signal});
}
document.addEventListener('click',e=>{
  const a=e.target.closest('a');
  if (a && !e.metaKey && !e.ctrlKey && !e.shiftKey) {
    // The same drill may be linked from a count, a percentage and an expanded list.
    const same=[...document.links].filter(n=>n.href===a.href);
    history.replaceState({...history.state,focus:a.href,occurrence:same.indexOf(a)},'');
  }
});
function restoreFocus() {
  const saved=history.state;
  if (!saved?.focus) return;
  const a=[...document.links].filter(n=>n.href===saved.focus)[saved.occurrence];
  if (a) {const details=a.closest('details');if(details) details.open=true;a.focus();}
}
function narrower(target,href) {
  const q=summaryQuery(new URL(href,location.origin).searchParams);
  const form=el('form'), start=el('input'),end=el('input');
  for(const [input,label,key] of [[start,'From (local time)','since'],[end,'Until (exclusive, local time)','until']]){
    const wrap=el('label','',label);input.type='datetime-local';input.required=true;input.step='0.001';
    if(q.has(key)){
      const at=new Date(Number(q.get(key)));
      input.value=new Date(+at-at.getTimezoneOffset()*60000).toISOString().slice(0,-1);
    }
    wrap.append(input);form.append(wrap);
  }
  form.append(el('button','','Show narrower selection'));
  form.onsubmit=e=>{
    e.preventDefault();const a=Date.parse(start.value),b=Date.parse(end.value);
    if(a>=b){end.setCustomValidity('Choose an end after the start.');end.reportValidity();return;}
    q.delete('range');q.set('since',a);q.set('until',b);location.assign(path+'?'+q);
  };
  form.oninput=()=>end.setCustomValidity('');
  target.append(form);
}
function load() {
  stopWatching();request=new AbortController();
  results.replaceChildren();$('coverage').textContent='';
  const q=new URLSearchParams(location.search);
  controls(q);
  const id=q.get('id'), drill=q.has('metric');
  let endpoint=base+(drill?'/evidence':'')+'?'+q;
  if (q.has('id')) {
    if (!/^\d+$/.test(id) || !q.has('epoch') || !q.has('as_of')) {expired();return;}
    const pin=new URLSearchParams({epoch:q.get('epoch'),as_of:q.get('as_of')});
    for(const k of ['dataset','floor']) if(q.has(k))pin.set(k,q.get(k));
    endpoint='/api/activity/item/'+id+'?'+pin;
  }
  const reader=frozenReader(request.signal,()=>{
    if(q.has('dataset') && !q.has('epoch')){
      $('status').textContent='Saved history is off. Use tell-tail history preview to see the fields and limits, then tell-tail history enable to start saving.';
    } else expired();
  },error=>{
    results.replaceChildren();
    $('status').textContent=error.message;
  });
  reader.read(endpoint,(data,signal)=>{
    let pinned=q;
    if(id) {
      if(data.id!==id) return expired();
      if(drill) {const parent=new URLSearchParams(q);parent.delete('id');const back=el('a','','Return to evidence list');back.href=path+'?'+parent;results.append(back);}
      record(results,data);
    } else {
      projectOptions(data);
      projectPages(signal);
      pinned=new URL(data.href,location.origin).searchParams;
      history.replaceState(history.state,'',path+'?'+pinned);controls(pinned);
      if(drill) evidence(results,data,link);
      else if(pinned.has('dataset')) historicalSummary(results,data,pinned.get('by'),link,
        pinned.get('dataset')==='unmatched'?'Unmatched imports':'Saved history');
      else summary(results,data,pinned.get('by'),link);
      if(data.selection?.preview_href)offerSave(results,data.selection,{signal,link,expired,narrower});
      if(data.next_href){const nav=el('nav');nav.append(link('Next page',data.next_href));results.append(nav);}
      $('coverage').textContent=coverageText(data.coverage);
    }
    frozen(pinned);$('status').textContent='Showing frozen evidence.';watch(pinned,signal);restoreFocus();
  });
}
window.addEventListener('pagehide',stopWatching);
window.addEventListener('pageshow',load);
