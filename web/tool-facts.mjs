import { integer } from './frame.mjs';

export const exactTime = ms => ms == null ? 'Unknown'
  : new Date(ms).toISOString().replace('T', ' ').replace('Z', ' UTC');

// Activity items carry the collector's verdict separately from raw observations.
// Pick only the fields also available on a frozen Watch note.
export function activityToolFields(item) {
  if (item.facts?.domain !== 'tool' || !item.reliability_verdict) return null;
  return toolFields({
    plugin:item.plugin, host:item.facts.status, verdict:item.reliability_verdict,
    first_ms:item.received_ms, result_ms:item.terminal_received_ms ?? null,
    start_observed:item.start_observed, duration_ms:item.duration_ms,
    duration_basis:item.duration_basis, gap:item.gap_observed,
  }, exactTime);
}

export function toolFields(e, formatTime) {
  const v = e.verdict;
  const execution = v.execution_basis === 'failed_terminal_phase' ? 'Failed terminal phase'
    : v.execution == null ? 'Unknown' : v.execution ? 'Reported success' : 'Reported failure';
  const fields = [];
  if (e.plugin) fields.push(['Plugin', e.plugin]);
  fields.push(['Host', e.host[0].toUpperCase() + e.host.slice(1)],
    ['Execution', execution, v.execution === false ? 'bad' : ''],
    ['Tool error', v.tool_error == null ? 'Unknown' : v.tool_error ? 'Yes' : 'No', v.tool_error ? 'bad' : '']);
  if (v.nonzero_exit != null) fields.push(['Process', 'Exit ' + v.nonzero_exit, 'bad']);
  const basis = e.duration_basis === 'source_timestamps' ? 'source timestamps' : 'source reported';
  fields.push(['Duration', e.duration_ms == null || !e.duration_basis ? 'Unknown' : integer(e.duration_ms) + ' ms · ' + basis],
    ['First receipt', formatTime(e.first_ms) + (e.start_observed ? ' · start seen' : ' · start unseen')],
    ['Result receipt', e.result_ms == null ? 'No result observed' : formatTime(e.result_ms)]);
  if (e.gap) fields.push(['Coverage', 'Missing observations', 'bad']);
  return fields;
}
