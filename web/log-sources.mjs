// Application logs use the original metrics UI. No file bodies enter AI Activity.
const monitorButton=document.getElementById('manage-monitor');
const collector = monitorButton && document.body.dataset.collector === 'managed';
const managed=document.body.dataset.collector==='desktop'||document.getElementById('user-sources');
const selected=new URL(location.href).searchParams.get('source');
const validId=value=>/^[1-9]\d{0,15}$/.test(value||'');
export const sourceId=location.pathname==='/logs'&&validId(selected)?selected:null;
if(sourceId)document.querySelector('.monitor-link').href='/monitor?source='+sourceId;
export const metricsEndpoint=kind=>sourceId?`/api/log-sources/${sourceId}/${kind}`:`/api/${kind}`;
if(sourceId&&document.body.dataset.collector==='desktop')document.body.dataset.collector='application';
function logUrl(id){return id?`/logs?source=${encodeURIComponent(id)}`:'/logs';}
const el=(tag,cls,text)=>{const node=document.createElement(tag);if(cls)node.className=cls;if(text!=null)node.textContent=text;return node;};
const button=(text,fn,cls='')=>{const b=el('button',cls,text);b.type='button';b.addEventListener('click',fn);return b;};
let data=null,busy=false,editing=null,returnFocus=null,refreshing=false,selectionKey;
let dialog,home,inputs,list,form,status,overview,toolbar,select,persistence;
async function request(path='',method='GET',value){const response=await fetch(`/api/log-sources${path}`,{method,cache:'no-store',headers:method==='GET'?{}:{'Content-Type':'application/json','X-Tell-Tail-Action':'manage-sources'},...(value===undefined?{}:{body:JSON.stringify(value)})});const result=await response.json().catch(()=>({error:'Source management is unavailable'}));if(!response.ok)throw new Error(result.error||`Source request failed (${response.status})`);return result;}
function showStatus(message,error=false){status.textContent=message;status.dataset.error=String(error);}
function stateLabel(s){return {following:'Following',waiting:'Waiting for file',reading:'Starting',stopped:'Stopped',failed:'Needs attention',paused:'Paused',complete:'Complete'}[s.state]||s.state;}
function sourceRow(label, state, tone, path) {
  const row = el('article', 'log-source-row');
  const info = el('div', 'log-source-info');
  const title = el('div', 'log-source-title');
  title.append(el('strong', '', label), el('span', 'log-source-state ' + tone, state));
  info.append(title);
  if (path && path !== label) info.append(el('code', 'log-source-path', path));
  row.append(info);
  return row;
}

// Source management follows the reader even when Watch is frozen. Use the
// existing monitor feed for launch inputs, which have no registry entry.
let latest, trouble;
export function updateInputs(frame, problem) {
  latest = frame;
  trouble = problem;
  if (dialog.open && !home.hidden) renderInputs();
}
function renderInputs() {
  if (collector) {
    for (const [kind, id] of [['Calls', 'calls'], ['Server', 'servers']]) {
      const labels = latest?.rows.filter(r => r.measure[kind]).map(r => r.label + ' · ' + r.status) || [];
      const target = document.getElementById(id);
      const text = labels.join('\n');
      if (text !== target.textContent) target.textContent = text;
    }
  }
  const launch = latest?.rows.find(row => row.key === 'primary');
  const key = JSON.stringify([launch?.revision, launch?.status, trouble]);
  if (inputs.dataset.key === key) return;
  inputs.dataset.key = key;
  inputs.replaceChildren();
  if (trouble) inputs.append(el('p', 'log-source-error', trouble + ' · Current input state unavailable'));
  if (!launch) return;
  const state = (trouble ? 'Last known · ' : '') + launch.status;
  const row = sourceRow(launch.label, state, launch.status.toLowerCase(), launch.context[0]);
  row.append(el('span', 'log-source-state', latest.demo ? 'Demo input' : 'Launch input'));
  inputs.append(row);
}

// Coverage is only needed with Sources open. Never infer a working reader
// from an old tool result or a server's last observed state.
async function coverage(path) {
  try {
    const response = await fetch(path, {cache:'no-store', signal:AbortSignal.timeout(4000)});
    if (response.ok) return await response.json();
  } catch { /* Each reader reports missing coverage independently. */ }
}
async function refreshReaders() {
  let logs, trace;
  if (document.body.dataset.kind === 'activity') {
    logs = (await coverage('/api/activity/sources'))?.sources;
    trace = logs?.trace;
  } else {
    [logs, trace] = await Promise.all([coverage('/api/mcp/snapshot'), coverage('/api/traces/snapshot')]);
  }
  const files = logs?.files ?? logs?.sources;
  const following = files?.filter(f => f.status === 'watching').length;
  const issues = (logs?.roots || []).filter(r => r.status !== 'watching').map(r => r.host + ' · ' + r.status);
  if (following < files?.length) issues.push((files.length - following) + ' unable to read');
  if (Number(logs?.open_failures)) issues.push(logs.open_failures + ' open failures');
  if (Number(logs?.rejected_files)) issues.push(logs.rejected_files + ' rejected files');
  if (logs?.discovery_limited) issues.push('Discovery limit reached');
  document.getElementById('desktop-state').textContent = !files ? 'Coverage unavailable'
    : logs.demo ? 'Demo · synthetic logs' : !logs.running ? 'Collector stopped'
    : following + (following === 1 ? ' file followed' : ' files followed');
  document.getElementById('access').textContent = issues.join('\n');
  const state = trace?.status?.replaceAll('_', ' ');
  document.getElementById('trace-state').textContent = !state ? 'Coverage unavailable'
    : state[0].toUpperCase() + state.slice(1);
}

function viewLogs(source) {
  const link = el('a', 'log-source-view', 'View logs');
  link.href = logUrl(source.id);
  return link;
}
function controls(source) {
  const group = el('div', 'log-source-actions');
  if (!monitorButton) group.append(viewLogs(source));
  const toggle = source.enabled ? 'Pause' : 'Resume';
  group.append(button('Edit', () => edit(source)),
    button(monitorButton ? toggle + ' source' : toggle, () => mutate(source, source.enabled ? 'pause' : 'resume')),
    button('Remove', () => confirmRemoval(source), 'quiet'));
  return group;
}
function rows(target, compact = false) {
  const key = JSON.stringify(data.sources);
  if (target.dataset.rows === key) return;
  target.dataset.rows = key;
  target.replaceChildren();
  if (!data.sources.length && !monitorButton) {
    target.append(el('p', 'log-source-empty', 'Add an application log to see its throughput, severity, charts, and recent errors here.'));
  }
  for (const source of data.sources) {
    const row = sourceRow(source.config.name, stateLabel(source), source.state, source.config.path);
    if (source.error) row.firstChild.append(el('p', 'log-source-error', source.error));
    row.append(compact ? viewLogs(source) : controls(source));
    target.append(row);
  }
}
function render() {
  const add = dialog.querySelector('[data-add]');
  const full = data && data.sources.length >= data.limit;
  add.hidden = !data || full;
  list.hidden = !data;
  if (!data) {
    persistence.textContent = 'Checking file settings…';
    return;
  }
  if (sourceId) {
    const source = data.sources.find(s => String(s.id) === sourceId);
    const key = source ? JSON.stringify([source.enabled, source.config, source.session_id]) : 'missing';
    if (selectionKey !== undefined && selectionKey !== key && !busy) {
      location.reload();
      return;
    }
    selectionKey = key;
  }
  const note = data.persistent ? 'File settings are saved on this computer and restored when the collector restarts.'
    : !monitorButton ? 'Sources last for this collector session. Use the installed plugin for automatic restoration.'
    : collector ? 'Added files last for this collector session.'
    : 'Added files last for this session. Stop Tell-Tail to close the launch input.';
  persistence.textContent = note + (full && !home.hidden
    ? ' File limit reached (' + data.limit + '). Remove a file to add another.' : '');
  if (overview) {
    rows(overview, true);
    document.getElementById('user-sources-note').textContent = note;
  }
 if(select){const optionsKey=JSON.stringify(data.sources.map(s=>[s.id,s.enabled,s.config.name]));if(select.dataset.options!==optionsKey){select.dataset.options=optionsKey;select.replaceChildren(new Option('Desktop logs · aggregate',''));for(const source of data.sources)select.add(new Option(`${source.config.name}${source.enabled?'': ' · paused'}`,String(source.id)));}if(sourceId&&!data.sources.some(s=>String(s.id)===sourceId)){if(![...select.options].some(o=>o.value===sourceId))select.add(new Option('Source unavailable',sourceId));document.getElementById('log-selection-note').textContent='This source was removed or is unavailable. Select another source or open Manage sources.';}else{const s=data.sources.find(s=>String(s.id)===sourceId);document.getElementById('log-selection-note').textContent=s?(s.state==='paused'?'Monitoring paused. Resume in Manage sources to start a new metrics session.':s.error||'Application log · original parsing, charts, and recent error previews.'):'Desktop aggregate and your own application logs share this dashboard.';}select.value=sourceId||'';}
 if (!home.hidden && dialog.open) rows(list);
}
async function refresh() {
  if (refreshing || busy || (monitorButton && (!dialog.open || home.hidden))) return;
  refreshing = true;
  const readers = collector && refreshReaders();
  try {
    data = await request();
    render();
  } catch (e) {
    if (monitorButton) {
      data = null;
      render();
      persistence.textContent = 'File settings unavailable. Retrying automatically.';
    } else if (dialog.open) showStatus(e.message, true);
    if (toolbar) document.getElementById('log-selection-note').textContent = e.message;
    if (overview) document.getElementById('user-sources-note').textContent = e.message;
  } finally {
    await readers;
    refreshing = false;
  }
}
function open() {
  returnFocus = document.activeElement;
  if (monitorButton) data = null;
  back();
  dialog.showModal();
  refresh();
}
function close(){dialog.close();returnFocus?.focus();}
function back() {
  editing = null;
  form.hidden = true;
  home.hidden = false;
  dialog.querySelector('h2').textContent = monitorButton ? 'Sources' : 'Application logs';
  showStatus('');
  if (monitorButton) renderInputs();
  render();
}
function edit(source = null) {
  editing = source?.id ?? null;
  form.reset();
  form.querySelector('details').open = false;
  for (const [name, value] of Object.entries(source?.config || {})) {
    const field = form.elements.namedItem(name);
    if (field) field.value = value ?? '';
  }
  home.hidden = true;
  form.hidden = false;
  dialog.querySelector('h2').textContent = source ? 'Edit log file' : 'Add log file';
  showStatus('');
  const note = form.querySelector('[data-edit-note]');
  note.hidden = !source;
  if (source) note.textContent = source.enabled ? 'Saving changes starts a new metrics session.'
    : 'Saving clears retained metrics. The file stays paused until you resume it.';
  form.elements.namedItem(source ? 'name' : 'path').focus();
}
async function saveFile() {
  const value = Object.fromEntries(new FormData(form));
  value.path = value.path.trim();
  value.name = value.name.trim() || value.path.split('/').at(-1);
  for (const key of ['profile','envelope','level_field','level_path']) {
    if (!value[key]) value[key] = null;
  }
  for (const key of ['window','max_record_bytes']) value[key] = Number(value[key]);
  const id = editing;
  const result = await request(id ? '/' + id : '', id ? 'PUT' : 'POST', value);
  data = await request();
  back();
  const paused = id && data.sources.find(s => s.id === id)?.enabled === false;
  showStatus(paused ? 'File updated. Monitoring is still paused.'
    : id ? 'File updated. A new metrics session has started.'
    : data.persistent ? 'File settings saved on this computer.' : 'File added to this session.');
  if (location.pathname === '/logs') location.assign(logUrl(result.id));
}
async function perform(fn){if(busy)return;busy=true;dialog.setAttribute('aria-busy','true');for(const b of dialog.querySelectorAll('button'))b.disabled=true;try{await fn();}catch(e){showStatus(e.message,true);}finally{busy=false;dialog.removeAttribute('aria-busy');for(const b of dialog.querySelectorAll('button'))b.disabled=false;}}
async function mutate(source,action){await perform(async()=>{await request(`/${source.id}`,'POST',{action});data=await request();render();showStatus(action==='pause'?'Monitoring paused. The log file is unchanged.':'Monitoring resumed in a new metrics session.');if(String(source.id)===sourceId)location.reload();});}
function confirmRemoval(source){home.hidden=true;const confirmation=el('div','log-source-confirm');confirmation.append(el('h3','',`Remove ${source.config.name}?`),el('p','','Tell-Tail will stop reading this file in every tab. The file stays on disk.'));const actions=el('div','log-source-actions');actions.append(button('Cancel',()=>{confirmation.remove();back();}),button('Remove source',()=>perform(async()=>{await request(`/${source.id}`,'DELETE');confirmation.remove();data=await request();back();if(String(source.id)===sourceId){location.assign('/logs');}}),'danger'));confirmation.append(actions);home.after(confirmation);actions.firstChild.focus();}
function setup(){
 dialog=el('dialog','log-source-dialog');dialog.setAttribute('aria-labelledby','log-source-dialog-title');
 // Constant markup only; filenames and server messages always use textContent.
 dialog.innerHTML=`<header><div><p class="eyebrow">SOURCES</p><h2 id="log-source-dialog-title">Application logs</h2></div><button type="button" data-close aria-label="Close source management">✕</button></header><p class="log-source-persistence"></p><p class="log-source-status" role="status" aria-live="polite"></p><div class="log-source-home"><div class="log-source-tools"><button type="button" data-add class="primary">Add log file</button></div><div class="log-source-inputs"></div><div class="log-source-list"></div></div><form hidden>
 <div class="log-source-fields"><label class="full">Local file path<input name="path" required maxlength="4096" placeholder="/Users/you/project/logs/app.log" autocomplete="off" spellcheck="false"><small>An absolute path on this computer. In Finder, hold Option and choose Copy as Pathname. Files stay local.</small></label>
 <label>Name<input name="name" maxlength="120" placeholder="Defaults to the filename" autocomplete="off"></label>
 <label>Read from<select name="from"><option value="end">New entries only</option><option value="start">Beginning of file</option></select></label><label class="full">Format<select name="format"><option value="auto">Auto detect</option><option value="text">Text</option><option value="json">JSON</option><option value="logfmt">Logfmt</option><option value="syslog">Syslog</option><option value="apple-unified">Saved Apple unified NDJSON</option></select></label></div>
 <details><summary>Parsing and limits</summary><div class="log-source-fields"><label>Severity profile<select name="profile"><option value="">Automatic named levels</option><option value="pino">Pino numeric levels</option><option value="python">Python numeric levels</option><option value="otel">OpenTelemetry severity numbers</option><option value="serilog">Serilog compact JSON</option></select></label><label>Container envelope<select name="envelope"><option value="">None</option><option value="docker">Docker JSON file</option><option value="cri">CRI</option></select></label><label>Severity field<input name="level_field" maxlength="1024" placeholder="level" autocomplete="off"></label><label>Nested severity path<input name="level_path" maxlength="1024" placeholder="/log/level" autocomplete="off"><small>Use either a field or a JSON Pointer path.</small></label><label>Rolling window (seconds)<input name="window" type="number" min="1" max="3600" value="60" required></label><label>Maximum record bytes<input name="max_record_bytes" type="number" min="1" max="16777216" value="1048576" required></label></div></details>
 <p class="log-source-disclosure">Recent error and fatal previews from files you add are visible in Logs and retained in memory. They are separate from the metadata-only AI Activity feed. Missing files are watched until they appear.</p><p class="log-source-disclosure">The read position applies whenever monitoring starts, including after a resume or collector restart.</p><p data-edit-note hidden>Saving changes starts a new metrics session.</p><div class="log-source-actions"><button type="button" data-cancel>Cancel</button><button class="primary" type="submit">Save source</button></div></form>`;
 document.body.append(dialog);list=dialog.querySelector('.log-source-list');form=dialog.querySelector('form');status=dialog.querySelector('.log-source-status');persistence=dialog.querySelector('.log-source-persistence');
 home=dialog.querySelector('.log-source-home');
 inputs=dialog.querySelector('.log-source-inputs');
 if (monitorButton) dialog.querySelector('.eyebrow').remove();
 if (collector) home.append(document.getElementById('collector-sources').content);
 if(monitorButton&&document.body.dataset.collector==='standalone'){
  const guide=el('a','log-source-view','How to add agent activity');
  guide.href='/activity';
  const note = el('p', 'log-source-disclosure', 'Agent activity needs a separate collector. ');
  note.append(guide);
  home.append(note);
 }
 dialog.querySelector('[data-close]').onclick=close;dialog.querySelector('[data-add]').onclick=()=>edit();dialog.querySelector('[data-cancel]').onclick=back;dialog.addEventListener('cancel',e=>{if(busy)e.preventDefault();});dialog.addEventListener('close',()=>{dialog.querySelector('.log-source-confirm')?.remove();returnFocus?.focus();});
 form.addEventListener('submit', e => {
   e.preventDefault();
   perform(saveFile);
 });
 const mount=document.getElementById('log-source-toolbar');if(mount){toolbar=mount;mount.hidden=false;const label=el('label','','Log source');select=el('select');select.id='log-source-select';label.htmlFor=select.id;select.add(new Option('Desktop logs · aggregate',''));select.onchange=()=>location.assign(logUrl(select.value));const row=el('div','log-source-picker');row.append(label,select,button('Manage sources',open));mount.append(row,el('p','', ''));mount.lastChild.id='log-selection-note';}
 const sourceMount=document.getElementById('user-sources');if(sourceMount){const header=el('div','source-section-header');header.append(el('h3','','Application logs'),button('Manage sources',open));overview=el('div','log-source-overview');const note=el('p');note.id='user-sources-note';sourceMount.append(header,note,overview);}
 if(monitorButton){
   monitorButton.addEventListener('click',open);
   form.querySelector('.log-source-disclosure').textContent='Recent error and fatal previews stay in memory and are visible in this local monitor. Missing files are watched until they appear.';
 }
 if(!monitorButton)refresh();let timer;const poll=()=>{clearInterval(timer);timer=setInterval(()=>{if(!document.hidden&&(!monitorButton||dialog.open))refresh();},5000);};poll();window.addEventListener('pagehide',()=>clearInterval(timer));window.addEventListener('pageshow',e=>{if(e.persisted){poll();refresh();}});
}
if(managed||monitorButton)setup();
