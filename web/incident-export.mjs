import {el} from './activity-format.mjs';
import {stamp} from './reliability-render.mjs';

// Only the server's pinned preview may authorize a download. Both readers
// cancel the operation when their current selection goes away.
export function offerSave(target,selection,{signal,link,expired,narrower}) {
  const section=el('section'), preview=el('button','','Preview incident export'),info=el('div');
  info.setAttribute('aria-live','polite');section.append(preview,info);target.append(section);
  async function fetchPinned(href){
    const r=await fetch(href,{cache:'no-store',signal});
    if(signal.aborted)return;
    if(r.status===410){expired();return;}
    if(!r.ok){
      info.textContent=await r.text();
      if(r.status===413)narrower(info,href);
      return;
    }
    return r;
  }
  async function perform(button,fn){
    button.disabled=true;
    try {await fn();}catch(e){if(e.name!=='AbortError')info.textContent='Could not read the frozen incident. Try the preview again.';}
    finally {button.disabled=false;}
  }
  preview.onclick=()=>perform(preview,async()=>{
    info.replaceChildren();
    const r=await fetchPinned(selection.preview_href);
    if(!r || !section.isConnected)return;
    const p=await r.json(), s=p.selection;
    if(signal.aborted || !section.isConnected)return;
    const range=s.since==null?'All retained times':stamp(s.since)+' to '+stamp(s.until)+' (exclusive)';
    const size=el('p');size.append(link(p.records+(p.records===1?' record':' records'),p.records_href),' · '+p.bytes+' bytes · '+p.source+' · '+p.adapter);
    info.append(el('h3','','Export preview'),size,
      el('p','',s.dataset+' · '+s.clock+' clock · '+range+'. Dated source evidence spans '+stamp(p.first_ms)+' to '+stamp(p.last_ms)+'.'),
      el('p','','Includes normalized outcomes, timing, numeric exit codes, source references, coverage, metric members and witnesses. Identifiers are local to the file.'),
      el('p','','Omits prompts, commands, output, chat titles, paths and raw identifiers.'));
    if(p.cli_evidence)info.append(el('p','','Includes Codex CLI rollout evidence, native field values and source byte offsets.'));
    if(p.workspace_context)info.append(el('p','','Includes workspace aliases and any recorded branch, revision and checkout time.'));
    const save=el('button','','Save selected incident');info.append(save);
    save.onclick=()=>perform(save,async()=>{
      const download=await fetchPinned(p.download_href);
      if(!download || !section.isConnected)return;
      const blob=await download.blob();
      // Back can restore a mounted but hidden investigation. Never start its
      // download while the user is reviewing a different time selection.
      if(signal.aborted || !save.getClientRects().length)return;
      const url=URL.createObjectURL(blob), a=el('a');
      a.href=url;a.download='tell-tail-incident.json';section.append(a);a.click();a.remove();
      setTimeout(()=>URL.revokeObjectURL(url),1000);
    });
  });
}
