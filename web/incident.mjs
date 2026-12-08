import {el} from './activity-format.mjs';
import {historicalSummary,evidence,record,stamp,coverageText} from './reliability-render.mjs';

const base='/api/activity/reliability', results=document.getElementById('results');
const query=new URLSearchParams(location.search);
const id=query.get('id');query.delete('id');
function link(text,href){
  const api=new URL(href,location.origin);
  const item=api.pathname.match(/^\/api\/activity\/item\/(\d+)$/);
  const q=item?new URLSearchParams(query):api.searchParams;
  if(item){q.set('id',item[1]);q.set('bundle',api.searchParams.get('bundle'));}
  const a=el('a','',text);a.href='/?'+q;return a;
}
async function get(url){
  const response=await fetch(url,{cache:'no-store'});
  if(!response.ok)throw Error('This evidence link is unavailable (HTTP '+response.status+').');
  return response.json();
}
async function render(){
  const drill=query.has('metric');
  const data=await get(base+(drill?'/evidence':'')+'?'+query);
  const s=data.incident;
  const overview='/?'+new URLSearchParams({bundle:data.epoch});
  document.getElementById('overview').href=overview;
  if (!query.has('bundle') && !drill && id==null) history.replaceState(null,'',overview);
  const range=s.since==null?'All retained times':stamp(s.since)+' to '+stamp(s.until)+' (exclusive)';
  const origin=s.historical==null?'All origins':s.historical?'Imported history':'Captured during intake';
  const dataset={live:'Collector snapshot',saved:'Saved history',unmatched:'Unmatched imports'}[s.dataset] ?? s.dataset;
  document.getElementById('selection').textContent=[dataset,s.by.replaceAll('_',' '),s.clock+' clock',range,s.client??'All sources',s.project??'All workspaces',origin].join(' · ');
  document.getElementById('coverage').textContent=coverageText(data.coverage);
  if(id!=null){
    if(!/^\d+$/.test(id) || !query.has('bundle'))throw Error('Invalid record reference.');
    results.append(link('Return to evidence list',data.href));
    record(results,await get('/api/activity/item/'+id+'?bundle='+query.get('bundle')));
  }else{
    if(drill)evidence(results,data,link);else historicalSummary(results,data,s.by,link,'Read-only incident');
    if(data.next_href)results.append(link('Next page',data.next_href));
  }
}
render().catch(e=>{results.textContent=e.message;});
