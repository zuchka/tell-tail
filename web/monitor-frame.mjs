import { counter, FrameError } from './frame.mjs';

const string = x => typeof x === 'string';
const boolean = x => typeof x === 'boolean';
const uint = x => Number.isSafeInteger(x) && x >= 0;
const time = x => x === null || (Number.isSafeInteger(x) && Math.abs(x) <= 8640000000000000);
const lines = x => Array.isArray(x) && x.length <= 32 && x.every(string);
const strip = x => Array.isArray(x) && x.length === 30;
function check(ok, field) {
  if (!ok) throw new FrameError(field, 'a valid monitor value');
}
function counts(data, ...keys) {
  for (const key of keys) counter(data[key], key);
}

function validateInvestigation(note, row) {
  const e = note.investigation;
  if (e === undefined) return; // Older monitor frames only supplied text.
  check(e && (e.scope === null || string(e.scope)), 'execution scope');
  if (e.kind === 'server') {
    check(row.measure.Server && string(e.client) && time(e.occurred_ms) && string(e.event)
      && [e.reason, e.advice].every(x => x === null || string(x)), 'server evidence');
    const r = e.recovery;
    if (r === null) return;
    check(r && ['matched','unresolved','indeterminate','other_run'].includes(r.state), 'recovery');
    if (r.state === 'matched') {
      counts(r, 'failure', 'ready');
      check(e.scope && r.failure !== r.ready && time(r.failure_ms) && time(r.ready_ms)
        && r.failure_ms !== null && r.ready_ms !== null && r.ready_ms > r.failure_ms
        && (note.failed || note.id === r.ready), 'recovery order');
      for (const n of row.notes) {
        if (n?.id !== r.failure && n?.id !== r.ready) continue;
        check(n.investigation?.scope === e.scope && n.failed === (n.id === r.failure)
          && n.investigation.occurred_ms === (n.failed ? r.failure_ms : r.ready_ms), 'recovery witness');
      }
    }
    return;
  }
  const v = e.verdict;
  check(row.measure.Calls && e.kind === 'tool' && v
    && (e.plugin === undefined || string(e.plugin))
    && ['running','completed','failed','cancelled','denied','incomplete','conflict'].includes(e.host)
    && time(e.first_ms) && e.first_ms !== null && time(e.result_ms)
    && boolean(e.start_observed) && boolean(e.gap)
    && [null,'source_reported','source_timestamps'].includes(e.duration_basis)
    && [v.execution,v.tool_error].every(x => x === null || boolean(x))
    && [null,'host_verdict','failed_terminal_phase'].includes(v.execution_basis)
    && (v.nonzero_exit === null || (Number.isSafeInteger(v.nonzero_exit) && v.nonzero_exit !== 0))
    && note.failed === (v.execution === false || v.tool_error === true || v.nonzero_exit !== null),
  'tool evidence');
  if (e.duration_ms !== null) counts(e, 'duration_ms');
}

function validateRow(row) {
  check(row && string(row.key) && row.key && string(row.label) && string(row.status)
    && string(row.revision) && time(row.last_ms) && time(row.observed_ms) && row.observed_ms !== null
    && lines(row.context) && boolean(row.partial), 'source');
  counts(row, 'generation');
  check(strip(row.marks) && strip(row.cues)
    && row.cues.every(c => ['None', 'Recovery', 'OtherRun'].includes(c)), 'strip');
  let seconds = 0, records = 0n, errors = 0n;
  for (const mark of row.marks) {
    check(mark && uint(mark.seconds) && mark.seconds <= 2, 'interval');
    counts(mark, 'records', 'errors');
    check(BigInt(mark.errors) <= BigInt(mark.records), 'interval errors');
    seconds += mark.seconds;
    records += BigInt(mark.records);
    errors += BigInt(mark.errors);
  }
  const m = row.measure;
  if (m !== 'Unavailable') {
    check(m && Object.keys(m).length === 1, 'measure');
    if (m.Log) {
      const log = m.Log;
      counts(log, 'records', 'errors');
      if (log.rate !== null) counts(log, 'rate');
      const capped = x => x > 18446744073709551615n ? 18446744073709551615n : x;
      check(boolean(log.all_timeouts) && log.seconds === seconds
        && BigInt(log.records) === capped(records) && BigInt(log.errors) === capped(errors), 'log total');
    } else if (m.Calls) {
      counts(m.Calls, 'calls', 'results', 'failed');
      check(records === BigInt(m.Calls.results) && errors === BigInt(m.Calls.failed), 'results');
    } else {
      check(m.Server && boolean(m.Server.ready) && boolean(m.Server.recovered), 'server');
      counts(m.Server, 'events');
      check(records === BigInt(m.Server.events), 'events');
    }
  }
  check(Array.isArray(row.notes) && row.notes.length <= 20, 'evidence');
  for (const note of row.notes) {
    check(note && string(note.title) && lines(note.details) && time(note.received_ms)
      && [note.fatal, note.truncated, note.failed].every(boolean)
      && (note.mark === null || (uint(note.mark) && note.mark < 30
        && row.marks[note.mark][note.failed ? 'errors' : 'records'] !== '0')), 'preview');
    counts(note, 'id');
    validateInvestigation(note, row);
  }
}

export function parseMonitor(json) {
  check(string(json) && json.length <= 524288, 'size');
  const size = new TextEncoder().encode(json).length;
  check(size <= 524288, 'size');
  let f;
  try { f = JSON.parse(json); } catch { throw new FrameError('monitor', 'valid JSON'); }
  check(f?.version === 1 && string(f.epoch) && f.epoch && time(f.at_ms) && f.at_ms !== null
    && boolean(f.demo) && uint(f.omitted) && Array.isArray(f.rows) && f.rows.length <= 64, 'monitor');
  if (f.rows.length === 1) check(size <= 65536, 'size');
  counts(f, 'sequence');
  if (f.activity !== undefined) {
    check(f.activity && time(f.activity.since_ms) && f.activity.since_ms !== null
      && boolean(f.activity.partial) && string(f.activity.tool_status), 'activity snapshot');
    counts(f.activity, 'as_of');
  }
  f.rows.forEach(validateRow);
  check(new Set(f.rows.map(row => row.key)).size === f.rows.length, 'source identities');
  return f;
}

export function advances(current, next) {
  if (!current || current.epoch !== next.epoch) return true;
  if (BigInt(next.sequence) <= BigInt(current.sequence)) return false;
  if (next.activity && current.activity && BigInt(next.activity.as_of) < BigInt(current.activity.as_of)) return false;
  const rows = new Map(current.rows.map(row => [row.key, row]));
  return next.rows.every(row => {
    const prev = rows.get(row.key);
    return !prev || prev.revision !== row.revision || BigInt(prev.generation) <= BigInt(row.generation);
  });
}

// One request in flight per visible monitor, including while Inspect is pinned.
// Each response replaces a complete minute. No replay queue or per-row streams.
export function watchMonitor(onFrame, onStatus) {
  let current, active, timer, lastAdvance = 0, failures = 0;
  function stop() {
    clearTimeout(timer);
    active?.abort();
    active = null;
  }
  async function refresh() {
    stop();
    if (document.hidden) return;
    const controller = active = new AbortController();
    const timeout = setTimeout(() => controller.abort(), 2000);
    try {
      const response = await fetch('/api/monitor/browser', {
        cache: 'no-store', signal: controller.signal, headers: { 'X-Tell-Tail-Monitor': '1' },
      });
      if (!response.ok) throw new Error('Disconnected');
      const json = await response.text();
      if (active !== controller) return;
      const frame = parseMonitor(json);
      if (advances(current, frame)) {
        lastAdvance = performance.now();
        current = frame;
        onFrame(frame);
      }
      const final = current.rows.length === 1 && ['Complete', 'Stopped', 'Failed'].includes(current.rows[0].status);
      const stale = !final && performance.now() - lastAdvance >= 1500;
      onStatus(stale ? 'Stale' : final ? current.rows[0].status : 'Live');
      failures = 0;
    } catch (error) {
      if (active !== controller) return;
      onStatus(error instanceof FrameError ? 'Invalid frame' : 'Reconnecting');
      failures++;
    } finally {
      clearTimeout(timeout);
      if (active === controller) {
        active = null;
        timer = setTimeout(refresh, Math.min(8000, 400 * 2 ** Math.min(failures, 5)));
      }
    }
  }
  document.addEventListener('visibilitychange', refresh);
  window.addEventListener('pagehide', stop);
  window.addEventListener('pageshow', e => { if (e.persisted && !active) refresh(); });
  refresh();
  return refresh;
}
