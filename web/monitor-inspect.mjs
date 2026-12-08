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

// Only expand complete structured evidence. The original preview stays available.
export function requestFields(note) {
  if (note.truncated || !note.title.trimStart().startsWith('{')) return null;
  try {
    const r = JSON.parse(note.title);
    if (typeof r.method !== 'string' || !/^[A-Z]{1,12}$/.test(r.method)
      || typeof r.path !== 'string' || !/^\/[!-~]*$/.test(r.path)
      || !Number.isInteger(r.status) || r.status < 100 || r.status > 599) return null;
    return [r.method + ' ' + r.path, 'HTTP ' + r.status,
      Number.isSafeInteger(r.duration_ms) && r.duration_ms >= 0 ? (r.duration_ms / 1000).toFixed(2) + 's' : '—',
      typeof r.request_id === 'string' ? r.request_id : '—'];
  } catch { return null; }
}

export function toolFacts(list, e, formatTime = timestamp) {
  const v = e.verdict;
  if (e.plugin) field(list, 'Plugin', e.plugin);
  field(list, 'Host', e.host[0].toUpperCase() + e.host.slice(1));
  const execution = v.execution_basis === 'failed_terminal_phase' ? 'Failed terminal phase'
    : v.execution === null ? 'Unknown' : v.execution ? 'Reported success' : 'Reported failure';
  field(list, 'Execution', execution, v.execution === false ? 'bad' : '');
  field(list, 'Tool error', v.tool_error === null ? 'Unknown' : v.tool_error ? 'Yes' : 'No', v.tool_error ? 'bad' : '');
  if (v.nonzero_exit !== null) field(list, 'Process', 'Exit ' + v.nonzero_exit, 'bad');
  const basis = e.duration_basis === 'source_timestamps' ? 'source timestamps' : 'source reported';
  field(list, 'Duration', e.duration_ms === null || !e.duration_basis ? 'Unknown' : integer(e.duration_ms) + ' ms · ' + basis);
  field(list, 'First receipt', formatTime(e.first_ms) + (e.start_observed ? ' · start seen' : ' · start unseen'));
  field(list, 'Result receipt', e.result_ms === null ? 'No result observed' : formatTime(e.result_ms));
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

// A result belongs to its projected receipt interval, even if the source
// clock or the time its host started the call differs. Each reader has its
// own ID space. Only an exact scope within that reader links executions.
export function nearbyEvents(frame, row, note, mark, { source, failures, range }) {
  const rows = source === 'all' ? frame.rows : [row];
  const scope = note?.investigation?.scope;
  const events = [];
  let partial = source === 'all' && frame.omitted > 0;
  for (const reader of rows) {
    const receipts = reader.notes.filter(n => n.mark !== null);
    const expected = reader.marks.reduce((sum, m) => sum + BigInt(reader.measure.Log ? m.errors : m.records), 0n);
    partial ||= reader.partial || expected > BigInt(receipts.length);
    for (const item of reader.notes) {
      if (item === note || (failures && !item.failed)) continue;
      if (source === 'linked' && (!scope || item.investigation?.scope !== scope)) continue;
      if (range === 'near') {
        if (mark !== null) {
          if (item.mark !== mark) continue;
        } else if (note?.received_ms == null || item.received_ms === null
          || Math.abs(note.received_ms - item.received_ms) > 5000) continue;
      }
      events.push({reader, item});
    }
  }
  events.sort((a,b) => (b.item.received_ms ?? -Infinity) - (a.item.received_ms ?? -Infinity));
  return {events:events.slice(0,20), total:events.length, partial};
}

export function renderNearby(frame, row, note, mark) {
  const panel = document.getElementById('nearby');
  const range = document.getElementById('nearby-range');
  const source = document.getElementById('nearby-source');
  const failures = document.getElementById('failures-only');
  const list = document.getElementById('nearby-events');
  range.options[0].text = mark !== null ? 'Selected 2s' : 'Within 5s';
  range.options[0].disabled = mark === null && note?.received_ms == null;
  source.options[1].disabled = !note?.investigation?.scope;
  source.options[2].disabled = frame.rows.length < 2;
  if (source.selectedOptions[0].disabled) source.value = 'current';
  function update() {
    document.getElementById('problems').hidden = !failures.checked || document.body.dataset.kind !== 'activity';
    const result = nearbyEvents(frame, row, note, mark, {
      range:range.value, source:source.value, failures:failures.checked,
    });
    const count = result.total > result.events.length ? 'Latest 20 of ' + result.total
      : result.total ? String(result.total) : 'No';
    const messages = [count + ' other matching ' + (result.total === 1 ? 'preview' : 'previews') + '.'];
    if (result.partial) messages.push('Coverage is partial.');
    if (source.value !== 'linked') messages.push('Timing alone cannot establish a connection.');
    document.getElementById('nearby-count').textContent = messages.join(' ');
    list.replaceChildren();
    for (const {reader, item} of result.events) {
      const event = element('details', '');
      const summary = element('summary', '');
      summary.append(element('span', item.received_ms === null ? 'Unknown' : timestamp(item.received_ms)),
        element('span', reader.label + ' #' + item.id, 'nearby-id'));
      if (item.failed) summary.append(element('span', reader.measure.Log ? 'Error' : 'Failed', 'bad'));
      const request = reader.measure.Log && requestFields(item);
      summary.append(element('span', request ? request.join(' · ') : item.title, 'nearby-title'));
      const more = element('div', '');
      renderFacts(more, item, reader);
      if (request) more.prepend(element('pre', item.title));
      event.append(summary, more);
      list.append(event);
    }
  }
  panel.onchange = update;
  update();
}
