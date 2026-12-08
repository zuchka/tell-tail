import { integer } from './frame.mjs';

function element(tag, value, tone = '') {
  const el = document.createElement(tag);
  el.className = tone;
  el.textContent = value;
  return el;
}

function field(list, label, value, tone) {
  list.append(element('dt', label), element('dd', value, tone));
}

const timestamp = ms => new Date(ms).toISOString().slice(11, 23) + ' UTC';
const clients = {chatgpt_codex_desktop:'Codex Desktop', claude_desktop:'Claude Desktop'};

function toolFacts(list, e) {
  const v = e.verdict;
  field(list, 'Host', e.host[0].toUpperCase() + e.host.slice(1));
  const execution = v.execution_basis === 'failed_terminal_phase' ? 'Failed terminal phase'
    : v.execution === null ? 'Unknown' : v.execution ? 'Reported success' : 'Reported failure';
  field(list, 'Execution', execution, v.execution === false ? 'bad' : '');
  field(list, 'Tool error', v.tool_error === null ? 'Unknown' : v.tool_error ? 'Yes' : 'No', v.tool_error ? 'bad' : '');
  if (v.nonzero_exit !== null) field(list, 'Process', 'Exit ' + v.nonzero_exit, 'bad');
  const basis = e.duration_basis === 'source_timestamps' ? 'source timestamps' : 'source reported';
  field(list, 'Duration', e.duration_ms === null || !e.duration_basis ? 'Unknown' : integer(e.duration_ms) + ' ms · ' + basis);
  field(list, 'First receipt', timestamp(e.first_ms) + (e.start_observed ? ' · start seen' : ' · start unseen'));
  field(list, 'Result receipt', e.result_ms === null ? 'No result observed' : timestamp(e.result_ms));
  if (e.gap) field(list, 'Coverage', 'Missing observations', 'bad');
}

function serverFacts(list, note, row) {
  const e = note.investigation;
  const r = e.recovery;
  field(list, 'Client', clients[e.client] || e.client);
  field(list, 'Run', e.scope || 'Unknown');
  field(list, 'Event', e.event, note.failed ? 'bad' : '');
  field(list, 'Source time', e.occurred_ms === null ? 'Unknown' : timestamp(e.occurred_ms));
  const failure = note.failed ? e : row.notes.find(n => n.id === r?.failure)?.investigation;
  if (failure?.reason) field(list, 'Reason', failure.reason);
  if (r?.state === 'matched') {
    const elapsed = (r.ready_ms - r.failure_ms) / 1000;
    field(list, 'Same run', 'Failure #' + r.failure + ' at ' + timestamp(r.failure_ms)
      + '\nReady #' + r.ready + ' at ' + timestamp(r.ready_ms));
    field(list, 'Recovery', 'Recovered after ' + elapsed + 's', 'good');
    if (!failure) field(list, 'Coverage', 'Failure preview no longer retained');
  } else if (r?.state === 'unresolved') {
    field(list, 'Recovery', 'No later Ready observed for this run');
  } else if (r?.state === 'indeterminate') {
    field(list, 'Recovery', 'Indeterminate · no verifiable match');
  } else if (r?.state === 'other_run') {
    field(list, 'Recovery', 'Other run · no recovery evidence');
  }
  if (e.scope && (note.failed || r?.state === 'matched')) {
    const others = row.notes.filter(n => n.investigation?.scope && n.investigation.scope !== e.scope);
    if (others.length) field(list, 'Other runs', others.slice(0, 3).map(n =>
      '#' + n.id + ' · ' + n.investigation.event + ' · run ' + n.investigation.scope).join('\n')
      + '\nExcluded from this recovery check');
  }
  if (note.failed && e.advice && r?.state !== 'matched') field(list, 'Check', e.advice);
}

// Use only the bounded evidence frozen by Inspect. Never request private
// arguments, tool output or a live replacement for an expired record.
export function renderFacts(target, note, row) {
  const e = note?.investigation;
  target.replaceChildren();
  if (!e) {
    target.textContent = note?.details.join('\n') || '';
    return;
  }
  const list = element('dl', '', 'inspect-fields');
  if (e.kind === 'server') serverFacts(list, note, row);
  else toolFacts(list, e);
  target.append(list);
}
