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

// Use only the bounded evidence frozen by Inspect. Never request private
// arguments, tool output or a live replacement for an expired record.
export function renderFacts(target, note) {
  const e = note?.investigation;
  target.replaceChildren();
  if (!e) {
    target.textContent = note?.details.join('\n') || '';
    return;
  }
  const list = element('dl', '', 'inspect-fields');
  toolFacts(list, e);
  target.append(list);
}
