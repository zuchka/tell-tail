import {el, outcomes} from './activity-format.mjs';

const labels = {
  calls:'Identified calls', uncorrelated:'Uncorrelated observations', reported_failure:'Calls with a reported failure',
  execution_failed:'Execution failed', execution_known:'Known execution verdict', execution_unknown:'Execution verdict unavailable',
  tool_error:'Reported tool error', tool_known:'Known tool outcome', tool_unknown:'Tool outcome unavailable',
  exit_failed:'Nonzero process exit', timing_eligible:'Eligible for timing', timed:'Timed calls', running:'Running',
  denied:'Denied', cancelled:'Cancelled', incomplete:'Incomplete', conflict:'Conflicting evidence',
  observations:'MCP observations', ready:'Ready observations', failures:'Failure observations', startup_failed:'Startup failures',
  discovery_failed:'Discovery failures', diagnostic_failed:'Diagnostic failures', unexpected_close:'Unexpected closes',
  groups:'Failure groups', recovered:'Groups with evidenced recovery', no_ready:'Groups without a matching ready',
  indeterminate:'Groups with indeterminate recovery', undated:'Missing source time', group_members:'Failure observations in group',
  incident_records:'Records in incident',investigation:'Investigation',p50:'Median duration', p95:'95th percentile duration',
};
const name = k => labels[k] || k;
export {name as metricName};
const statusLabel = {recovered:'Ready observed',no_ready:'No matching ready observed',indeterminate:'Recovery indeterminate'};
export const stamp = ms => ms == null ? 'Unavailable' : new Date(ms).toISOString();
function groupName(d) {return d.scope ?? (d.unscoped_record?'Unscoped record '+d.unscoped_record:d.tool ?? d.server ?? 'Unknown server');}
function dimensions(d) {
  return [d.client,d.adapter,'Server '+(d.server ?? 'unknown'), ...(d.tool ? ['Provider '+(d.provider ?? 'unknown')] : [])].join(' · ');
}
function field(dl, label, value) {
  const dd=el('dd');
  dd.append(value instanceof Node ? value : String(value ?? 'Unavailable'));
  dl.append(el('dt','',label),dd);
}
function table(target, headings) {
  const wrap=el('div','table-wrap'), t=el('table'), head=t.createTHead().insertRow();
  for (const label of headings) { const th=el('th','',label); th.scope='col'; head.append(th); }
  const body=t.createTBody();
  wrap.append(t); target.append(wrap);
  return body;
}
export const rateLabels = {
  execution:'Execution failed / known', tool_result:'Tool errors / known', timing:'Timed / eligible',
};
const missing = {execution:'No host verdicts', tool_result:'No tool verdicts', timing:'No eligible calls'};
export const hasCount = cell => cell?.value != null && BigInt(cell.value) > 0n;

export function metricLink(row,key,link) {
  const count = row.metrics[key];
  const cell = count ?? row.percentiles[key];
  const text = count ? String(count.value ?? 'Unavailable')
    : cell.witness ? cell.witness.ms + ' ms' : 'Unavailable';
  const a = link(text, cell.href);
  a.dataset.metric = key;
  a.setAttribute('aria-label', name(key) + ', ' + text + (count?.unit ? ' ' + count.unit : ''));
  return a;
}

export function ratio(row,key) {
  const {numerator,denominator} = row.rates[key];
  const unavailable = !hasCount(row.metrics[denominator]) ? missing[key]
    : row.metrics[numerator].value == null ? 'Unavailable' : null;
  return {numerator,denominator,unavailable};
}

const percent = new Intl.NumberFormat(undefined,{style:'percent',maximumFractionDigits:1});
function rate(td,row,key,link) {
  const {numerator,denominator,unavailable} = ratio(row,key);
  td.append(metricLink(row,numerator,link),' / ',metricLink(row,denominator,link));
  const note = el('div','context');
  if (unavailable) note.textContent = unavailable;
  else {
    // Round the ratio to tenths of a percent before converting to Number.
    const n = BigInt(row.metrics[numerator].value), d = BigInt(row.metrics[denominator].value);
    const text = percent.format(Number((n*1000n + d/2n)/d) / 1000);
    const a = link(text,row.metrics[numerator].href);
    a.setAttribute('aria-label',text+' · '+name(numerator)+' · '+n+' of '+d);
    note.append(a);
  }
  td.append(note);
}
export function summary(target,data,by,link) {
  const noun={tool:'Tool groups',transport:'Transport server groups',mcp:'MCP server groups',execution:'Tool executions',mcp_execution:'MCP server executions'}[by];
  const heading=el('h2'); heading.append(noun+' · ',link(data.total,data.summary_href)); target.append(heading);
  if (!data.rows.length) {
    target.append(el('p','','No retained observations match this selection. Try all retained evidence or a different source.'));
    return;
  }
  const mcp=by==='mcp'||by==='mcp_execution', execution=by==='execution'||by==='mcp_execution';
  const headings=mcp ? [execution?'Server execution':'Server','Observations','Failures','Ready','Failure groups','Recovered groups']
    : [execution?'Execution':by==='tool'?'Qualified tool':'Transport server','Calls','Reported failure',...Object.values(rateLabels),'p50','p95'];
  const body=table(target,headings);
  for (const row of data.rows) {
    const tr=body.insertRow(), first=tr.insertCell();
    const d=row.dimensions;
    first.append(el('strong','',groupName(d)),el('p','context',dimensions(d)));
    first.append(link('Investigate',row.investigation_href));
    if (hasCount(row.metrics.undated)) {
      const missing=el('p','context');
      missing.append('Missing source time · ',metricLink(row,'undated',link));first.append(missing);
    }
    const more=el('details'), defs=el('dl');
    more.append(el('summary','','All metrics'),defs);
    for (const key of Object.keys(labels).filter(k=>row.metrics[k])) field(defs,name(key),metricLink(row,key,link));
    first.append(more);
    for (const key of mcp ? ['observations','failures','ready','groups','recovered'] : ['calls','reported_failure']) {
      tr.insertCell().append(metricLink(row,key,link));
    }
    if (!mcp) {
      for (const key of Object.keys(rateLabels)) rate(tr.insertCell(),row,key,link);
      for (const key of ['p50','p95']) {
        tr.insertCell().append(metricLink(row,key,link));
      }
    }
  }
}
// A frozen page contains group totals, not a time series. Keep the page's
// own drill links and never infer a minute of activity from those totals.
export function historicalSummary(target, data, by, link, label) {
  if (!data.rows.length) return summary(target, data, by, link);
  const heading = el('h2');
  heading.append(label + ' · ', link(data.total, data.summary_href), Number(data.total) === 1 ? ' group' : ' groups');
  target.append(heading);
  savedGroups(target,data,(focus,row,title) => {
    title.append(link('Inspect',row.investigation_href));
    const totals = el('div', 'archive-totals');
    for (const key of ['calls','reported_failure','observations','failures','recovered']) {
      const cell = row.metrics[key];
      if (!cell) continue;
      const tone = !hasCount(cell) || key === 'observations' || key === 'calls' ? '' : key === 'recovered' ? 'recovered' : 'failed';
      const item = el('div', tone);
      item.append(name(key) + ' ', el('strong','',cell.value));
      totals.append(item);
    }
    focus.append(totals);
    const body = table(focus, ['Measurement', 'Evidence']);
    function add(label) {
      const tr = body.insertRow(), th = el('th','',label);
      th.scope = 'row';
      tr.append(th);
      return tr.insertCell();
    }
    for (const key of Object.keys(labels).filter(k => row.metrics[k])) {
      add(name(key)).append(metricLink(row,key,link));
    }
    if (row.metrics.calls) {
      for (const [key,label] of Object.entries(rateLabels)) {
        rate(add(label),row,key,link);
      }
      for (const key of ['p50','p95']) {
        add(name(key)).append(metricLink(row,key,link));
      }
    }
  }, {remember:true});
}

export function savedGroups(target, data, render, {remember=false}={}) {
  const layout = el('div', 'archive');
  const rail = el('aside', 'archive-rail');
  rail.setAttribute('aria-label', 'Saved groups');
  const focus = el('section', 'archive-focus');
  focus.setAttribute('aria-label', 'Selected group');
  target.append(layout);
  if (data.rows.length > 1) layout.append(rail);
  layout.append(focus);

  function select(index) {
    const row = data.rows[index];
    for (const [i, button] of [...rail.children].entries()) {
      button.setAttribute('aria-pressed', String(i === index));
      button.tabIndex = i === index ? 0 : -1;
    }
    const title = el('div', 'archive-title');
    title.append(el('h3','',groupName(row.dimensions)));
    const context = el('p','context',dimensions(row.dimensions));
    focus.replaceChildren(title, context);
    render(focus,row,title);
  }
  function choose(index) {
    if (remember) history.replaceState({...history.state, groupIndex:index}, '');
    select(index);
  }
  if (data.rows.length > 1) {
    data.rows.forEach((row, index) => {
      const button = el('button');
      const count = row.metrics.calls ?? row.metrics.observations;
      const total = row.record_count != null && row.record_count !== count.value
        ? 'Records · ' + row.record_count : (row.metrics.calls ? 'Calls · ' : 'Observations · ') + count.value;
      button.append(el('strong','',groupName(row.dimensions)), el('span','',dimensions(row.dimensions)),
        el('span','',total));
      button.onclick = () => choose(index);
      button.onkeydown = e => {
        const next = {ArrowUp:index-1, ArrowDown:index+1, Home:0, End:data.rows.length-1}[e.key];
        if (!rail.children[next]) return;
        e.preventDefault();
        choose(next);
        rail.children[next].focus();
      };
      rail.append(button);
    });
  }
  const saved = remember ? history.state?.groupIndex : 0;
  select(Number.isInteger(saved) && data.rows[saved] ? saved : 0);
}

export function evidence(target,data,link,{inline=false}={}) {
  const s=data.selection, heading=el('h2');
  const first=new URL(data.href,location.origin); first.searchParams.delete('cursor');
  heading.append(name(s.metric)+' · ',link(data.total,first.pathname+first.search)); target.append(heading);
  if (!inline) target.append(el('p','context',groupName(s.dimensions)+' · '+dimensions(s.dimensions)));
  if(s.highlights){
    const h=s.highlights,dl=el('dl');target.append(el('h3','','Highlights'),dl);
    const witness=(w,empty='Unavailable')=>w?link('Record '+w.id,w.href):empty;
    field(dl,'Records in incident',link(s.incident_records.value,s.incident_records.href));
    field(dl,'First dated failure',witness(h.first_failure));
    if(h.first_failure)field(dl,'Failure observed at',stamp(h.first_failure.at_ms));
    if(h.undated_failure) field(dl,'Failure with unknown ordering',witness(h.undated_failure));
    field(dl,'Slowest timed call',witness(h.slowest));
    field(dl,'First dated per-call gap',witness(h.first_gap));
    if(h.first_gap) field(dl,'Gap observed at',stamp(h.first_gap.at_ms));
    if(h.undated_gap) field(dl,'Per-call gap with unknown time',witness(h.undated_gap));
    field(dl,'First qualifying recovery',witness(h.recovery?.ready));
    if(h.recovery) field(dl,'Recovered failure group',link('Failure records',h.recovery.failures_href));
    if(data.coverage.projection_gap || data.coverage.archive_gap) target.append(el('p','context','Collector-wide coverage is uncertain. The first collector gap time is unavailable for this execution.'));
  }
  if (s.metric==='undated') target.append(el('p','','These observations have no recorded source time.'));
  if (Object.hasOwn(s,'witness')) {
    const p=el('p');
    if (s.witness) {
      p.append('Nearest rank '+s.witness.rank+' of '+data.total+' timed calls · ',link(s.witness.ms+' ms · Record '+s.witness.id,s.witness.href),' · '+s.witness.basis.replaceAll('_',' '));
      if (s.witness.sample_href) p.append(' · ',link('Show witness in ranked sample',s.witness.sample_href));
    }
    else p.textContent='Percentile unavailable. No eligible duration was recorded.';
    target.append(p);
  }
  if (!data.rows.length) {target.append(el('p','','No members at this snapshot.'));return;}
  const groups=['groups','recovered','no_ready','indeterminate'].includes(s.metric);
  const ranked=['timed','p50','p95'].includes(s.metric);
  const headings=groups ? ['Failure group','Failures','Recovery','Ready evidence'] :
    [ranked?'Rank · record':'Record','Recorded evidence','Duration','Source time'];
  const body=table(target,headings);
  for (const [index,r] of data.rows.entries()) {
    const tr=body.insertRow();
    if (groups) {
      const a=link('Group '+r.id,r.href);
      tr.insertCell().append(a,el('div','context',[r.facts.phase,r.facts.reason,r.scope ?? 'Unknown scope'].filter(Boolean).join(' · ')));
      tr.insertCell().append(link(r.count,r.href)); tr.insertCell().append(statusLabel[r.status]);
      tr.insertCell().append(r.witness ? link('Ready record '+r.witness.id,r.witness.href) : 'Unavailable');
    } else {
      if (r.id===s.witness?.id) tr.dataset.witness='true';
      const a=link('Record '+r.id,r.href);
      tr.insertCell().append(...(ranked?[String(data.offset+index+1)+' · ']:[]),a,el('div','context',r.subject));
      const desc=tr.insertCell();
      desc.append(r.facts.domain==='tool' ? r.facts.status : (outcomes[r.outcome] ?? r.outcome));
      const facts=[];
      if (r.execution_success!=null) facts.push('Host '+(r.execution_success?'success':'failure'));
      if (r.tool_error!=null) facts.push('Tool error '+r.tool_error);
      if (r.exit_code!=null) facts.push('Exit '+r.exit_code);
      if (r.facts.terminal_phase) facts.push('Terminal phase '+r.facts.terminal_phase);
      if (r.reliability_verdict?.execution_basis==='failed_terminal_phase') facts.push('Execution failure from terminal phase');
      if (r.facts.reason) facts.push(r.facts.reason);
      if (facts.length) desc.append(el('div','context',facts.join(' · ')));
      tr.insertCell().append(r.duration_ms==null?'Unavailable':r.duration_ms+' ms',el('div','context',r.duration_basis?.replaceAll('_',' ') ?? ''));
      tr.insertCell().append(stamp(r.occurred_ms));
    }
    if (inline) for (const cell of tr.cells) cell.dataset.label=headings[cell.cellIndex];
  }
}
export function record(target,r) {
  target.append(el('h2','','Record '+r.id+' · '+r.subject));
  const dl=el('dl');
  const fields={
    'Activity revision':r.revision,'Recorded outcome':r.facts?.domain==='tool'?r.facts.status:(outcomes[r.outcome] ?? r.outcome),'Source':r.source,'Client':r.client,
    'Adapter':r.adapter,'Source reference':r.source_ref,'Server':r.server,'Provider':r.plugin,
    'Scope':r.scope_ref ?? r.scope,'Source time':stamp(r.occurred_ms),'First receipt':stamp(r.received_ms),
    'Workspace':r.workspace?.alias??'Unknown','Branch':r.workspace?.branch,'Recorded revision':r.workspace?.revision,'Checkout observed at':stamp(r.workspace?.checkout_ms),
    'Origin':r.historical?'Imported history':'Live intake'
  };
  if (r.facts?.domain==='tool') Object.assign(fields,{
    'Local call ID':r.facts.call_id,'Correlated':r.facts.correlated,'Terminal phase':r.facts.terminal_phase,
    'Completion source time':stamp(r.completed_ms),'First terminal receipt':stamp(r.terminal_received_ms),
    'Start observed':r.start_observed,'Completion observed':r.completion_observed,'Host success':r.execution_success,
    'Tool error':r.tool_error,'Execution verdict used in counts':r.reliability_verdict.execution==null?null:(r.reliability_verdict.execution?'Succeeded':'Failed'),
    'Execution verdict basis':r.reliability_verdict.execution_basis?.replaceAll('_',' '),
    'Tool error used in counts':r.reliability_verdict.tool_error,'Nonzero exit used in counts':r.reliability_verdict.nonzero_exit,
    'Captured process exit':r.inspection?.exit_code,'Duration':r.duration_ms==null?null:r.duration_ms+' ms',
    'Duration basis':r.duration_basis,'Per-call gap observed':r.gap_observed,'Gap observed at':stamp(r.gap_observed_ms)
  });
  if (r.facts?.domain==='mcp') Object.assign(fields,{
    'Local event ID':r.facts.event_id,'Event kind':r.facts.kind,'Phase':r.facts.phase,'Reason':r.facts.reason
  });
  for (const [k,v] of Object.entries(fields)) field(dl,k,v);
  target.append(dl);
  if(r.rollout){
    const native=r.rollout, f=native.fields;
    target.append(el('h3','','Codex CLI rollout evidence'));
    const facts=el('dl');target.append(facts);
    for(const [k,v] of Object.entries({'Adapter':'codex-rollout-v1','Sources':native.exporter?'CLI rollout and Codex exporter':'CLI rollout',
      'Recorded tool':native.tool,'Turn reference':native.turn,'Request time':stamp(f.request_ms),'Result record time':stamp(f.result_ms),'Output time':stamp(f.output_ms),
      'Native start':stamp(f.started_ms),'Native completion':stamp(f.ended_ms),'Native status':f.status,
      'Reported duration (ms)':f.duration_ms,'Native process exit':f.exit_code}))field(facts,k,v);
    const body=table(target,['Record shape','Source reference','Byte offset']);
    for(const w of native.witnesses){const tr=body.insertRow();for(const v of [w.shape,w.file,w.offset])tr.insertCell().textContent=v;}
    if(native.limited)target.append(el('p','','Additional source references exceeded the retained witness limit.'));
  }
  if (r.evidence.length) {
    target.append(el('h3','','Source references'));
    const body=table(target,['Source','Generation','Offset']);
    for (const ref of r.evidence) {
      const tr=body.insertRow();
      for(const value of [ref.source,ref.generation,ref.offset]) tr.insertCell().append(value);
    }
  }
}

const notes={
  legacy_tie:'This older incident counted a Ready at the failure time. Their order is unknown.',
  archive_gap:'Saved history has a collection gap.',evicted:'Older observations were evicted.',limited_history:'Some source history was omitted.',missing_roots:'Some source roots are missing.',
  projection_gap:'Intermediate trace revisions were missed or coalesced.',limited_discovery:'Source discovery was limited.',
  unread_sources:'Some source files could not be read.',unsupported:'Some records were unsupported or ignored.',rejected_trace:'Some trace batches were rejected.'
};
export function coverageText(c) {
  return ['Counts cover retained observations.', 'Tool telemetry: '+c.trace.replaceAll('_',' ')+'.',
    ...(c.demo?['Synthetic evidence.']:[]),
    ...(c.trace_enabled && c.result_only?['The live Codex exporter reports host results. Explicit tool-error flags are unavailable from this adapter.']:[]),
    ...(c.last_gap_ms?['Last recorded gap from '+stamp(c.last_gap_ms[0])+' to '+stamp(c.last_gap_ms[1])+'.']:[]),
    ...Object.entries(notes).filter(([key])=>c[key]).map(([,note])=>note)].join(' ');
}
