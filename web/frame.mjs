/** @typedef {{records: string, levels: Record<string, string>, parse_failures: string, oversized_records: string}} Counts */
/** @typedef {{configured_seconds: number, resolution_seconds: number, observed_seconds: number, counts: Counts, bytes_read: string, records_per_second: number, bytes_per_second: number, warning_ratio: number|null, error_ratio: number|null}} Window */
/** @typedef {{kind: string, session_id: string, source: string, state: string, elapsed_seconds: number, observed_at_unix_seconds: number, totals: Counts, bytes_read: string, pending_bytes: string, skipped_bytes: string, discarded_partial_records: string, backlog_bytes: string|null, warning_ratio: number|null, error_ratio: number|null, window: Window, history: string[]}} Metrics */
/** @typedef {{record: string, elapsed_seconds: number, level: 'error'|'fatal', preview: string, truncated: boolean}} RecentError */
/** @typedef {{web_schema_version: 1, sequence: string, metrics: Metrics, activity?: {last_record_age_seconds:number|null,last_error_age_seconds:number|null}, severity_history?: {warn:string,error:string}[], recent_errors?: RecentError[]}} Frame */

export const levels = ['trace', 'debug', 'info', 'warn', 'error', 'fatal', 'unknown'];
export const finalStates = new Set(['complete', 'stopped', 'failed']);
const states = new Set(['reading', 'following', 'waiting', ...finalStates]);
const maxCounter = 18446744073709551615n;
const integerFormat = new Intl.NumberFormat('en-US');
const rateFormat = new Intl.NumberFormat('en-US', { maximumFractionDigits: 1 });
const percentFormat = new Intl.NumberFormat('en-US', { style: 'percent', maximumFractionDigits: 1 });

export class FrameError extends Error {
  constructor(field, expected) {
    super(`Unsupported or invalid metrics frame: ${field} must be ${expected}.`);
    this.name = 'FrameError';
    this.field = field;
  }
}
function requireField(valid, field, expected) {
  if (!valid) throw new FrameError(field, expected);
}
function object(value, path) {
  requireField(value !== null && typeof value === 'object' && !Array.isArray(value), path, 'an object');
}
export function counter(value, path) {
  requireField(typeof value === 'string' && /^(0|[1-9][0-9]{0,19})$/.test(value), path, 'a decimal u64 string');
  requireField(BigInt(value) <= maxCounter, path, 'at most u64::MAX');
}
function number(value, path) {
  requireField(typeof value === 'number' && Number.isFinite(value) && value >= 0, path, 'a finite nonnegative number');
}
function ratio(value, path) {
  if (value === null) return;
  number(value, path);
  requireField(value <= 1, path, 'at most 1');
}
function counts(value, path) {
  object(value, path);
  counter(value.records, `${path}.records`);
  object(value.levels, `${path}.levels`);
  for (const level of levels) counter(value.levels[level], `${path}.levels.${level}`);
  counter(value.parse_failures, `${path}.parse_failures`);
  counter(value.oversized_records, `${path}.oversized_records`);
}

/** Validate the bounded production contract before any DOM updates.
 * Errors name only known fields and constraints, never payload values.
 * @param {string} json
 * @returns {Frame}
 */
export function parseFrame(json) {
  requireField(typeof json === 'string' && json.length <= 65536 && new TextEncoder().encode(json).length <= 65536, 'frame', 'at most 65536 UTF-8 bytes');
  let frame;
  try { frame = JSON.parse(json); }
  catch { throw new FrameError('frame', 'valid JSON'); }
  object(frame, 'frame');
  requireField(frame.web_schema_version === 1, 'web_schema_version', '1');
  counter(frame.sequence, 'sequence');
  const m = frame.metrics;
  object(m, 'metrics');
  requireField(typeof m.session_id === 'string' && m.session_id.length > 0 && !/[\r\n\0]/.test(m.session_id), 'metrics.session_id', 'a nonempty string without CR, LF or NUL');
  requireField(typeof m.source === 'string', 'metrics.source', 'a string');
  requireField(states.has(m.state), 'metrics.state', 'a supported input state');
  requireField(m.kind === (finalStates.has(m.state) ? 'final' : 'snapshot'), 'metrics.kind', 'consistent with the input state');
  number(m.elapsed_seconds, 'metrics.elapsed_seconds');
  if (frame.activity !== undefined) {
    object(frame.activity, 'activity');
    for (const name of ['last_record_age_seconds', 'last_error_age_seconds']) {
      const value = frame.activity[name];
      if (value !== null) {
        number(value, `activity.${name}`);
        requireField(value <= m.elapsed_seconds, `activity.${name}`, 'no greater than session elapsed time');
      }
    }
  }
  number(m.observed_at_unix_seconds, 'metrics.observed_at_unix_seconds');
  counts(m.totals, 'metrics.totals');
  if (frame.parsing !== undefined) {
    const p = frame.parsing;
    object(p, 'parsing');
    requireField(Array.isArray(p.recognized) && p.recognized.length === 6, 'parsing.recognized', 'six rule counters');
    p.recognized.forEach(value => counter(value, 'parsing.recognized[]'));
    counter(p.numeric, 'parsing.numeric');
    counter(p.conflicting, 'parsing.conflicting');
    const recognized = p.recognized.reduce((sum, value) => sum + BigInt(value), 0n);
    requireField(recognized <= BigInt(m.totals.records) - BigInt(m.totals.levels.unknown), 'parsing.recognized', 'no greater than recognized session records');
    requireField(BigInt(p.numeric) + BigInt(p.conflicting) <= BigInt(m.totals.levels.unknown), 'parsing', 'issue counts no greater than session unknowns');
  }
  for (const key of ['bytes_read', 'pending_bytes', 'skipped_bytes', 'discarded_partial_records']) counter(m[key], `metrics.${key}`);
  if (m.backlog_bytes !== null) counter(m.backlog_bytes, 'metrics.backlog_bytes');
  ratio(m.warning_ratio, 'metrics.warning_ratio');
  ratio(m.error_ratio, 'metrics.error_ratio');
  const w = m.window;
  object(w, 'metrics.window');
  requireField(Number.isInteger(w.configured_seconds) && w.configured_seconds >= 1 && w.configured_seconds <= 3600, 'metrics.window.configured_seconds', 'an integer from 1 through 3600');
  requireField(w.resolution_seconds === 0.1, 'metrics.window.resolution_seconds', '0.1');
  number(w.observed_seconds, 'metrics.window.observed_seconds');
  // The engine retains the whole oldest bucket; its partial edge adds <100 ms.
  requireField(w.observed_seconds < w.configured_seconds + w.resolution_seconds, 'metrics.window.observed_seconds', 'less than configured_seconds + resolution_seconds');
  counts(w.counts, 'metrics.window.counts');
  counter(w.bytes_read, 'metrics.window.bytes_read');
  number(w.records_per_second, 'metrics.window.records_per_second');
  number(w.bytes_per_second, 'metrics.window.bytes_per_second');
  ratio(w.warning_ratio, 'metrics.window.warning_ratio');
  ratio(w.error_ratio, 'metrics.window.error_ratio');
  requireField(Array.isArray(m.history) && m.history.length <= 60, 'metrics.history', 'an array of at most 60 counters');
  for (const point of m.history) counter(point, 'metrics.history[]');
  if (frame.severity_history !== undefined) {
    requireField(Array.isArray(frame.severity_history) && frame.severity_history.length === m.history.length,
      'severity_history', 'an array aligned with metrics.history');
    for (const [i, point] of frame.severity_history.entries()) {
      object(point, 'severity_history[]');
      counter(point.warn, 'severity_history[].warn');
      counter(point.error, 'severity_history[].error');
      requireField(BigInt(point.warn) + BigInt(point.error) <= BigInt(m.history[i]), 'severity_history[]', 'counts no greater than total entries');
    }
  }
  if (frame.recent_errors !== undefined) {
    const entries = frame.recent_errors;
    requireField(Array.isArray(entries) && entries.length <= 20, 'recent_errors', 'an array of at most 20 previews');
    for (const entry of entries) {
      object(entry, 'recent_errors[]');
      counter(entry.record, 'recent_errors[].record');
      number(entry.elapsed_seconds, 'recent_errors[].elapsed_seconds');
      requireField(entry.level === 'error' || entry.level === 'fatal', 'recent_errors[].level', 'error or fatal');
      requireField(typeof entry.preview === 'string' && new TextEncoder().encode(entry.preview).length <= 512, 'recent_errors[].preview', 'a string of at most 512 UTF-8 bytes');
      requireField(typeof entry.truncated === 'boolean', 'recent_errors[].truncated', 'a boolean');
    }
  }
  return frame;
}

/** Decimal strings stay exact through display, including u64::MAX. */
export function integer(value) { return integerFormat.format(BigInt(value)); }
export function rate(value) { return rateFormat.format(value); }
export function percent(value) { return value === null ? '—' : percentFormat.format(value); }

/** Derive coverage from the unsampled rolling counts; no parser guessing. */
export function parsingCoverage(counts) {
  const total = BigInt(counts.records);
  const unknown = BigInt(counts.levels.unknown);
  const recognized = total - unknown;
  const malformed = BigInt(counts.parse_failures);
  const oversized = BigInt(counts.oversized_records);
  const other = unknown - malformed - oversized;
  return {
    summary: total === 0n ? 'No records in the rolling window; severity coverage is unavailable.'
      : `Severity recognized: ${percent(Number(recognized) / Number(total))} · ${integer(recognized)} of ${integer(total)} rolling records`,
    breakdown: `${integer(unknown)} unknown: ${integer(malformed)} malformed, ${integer(oversized)} oversized, ${integer(other)} without a recognized severity.`,
  };
}

/** Nonoverlapping completed intervals, independent of the configured rolling window. */
export function severityComparison(frame) {
  if (!frame.severity_history || frame.severity_history.length < 60) return 'Comparison needs 60 completed seconds.';
  const sum = values => values.reduce((a, b) => a + BigInt(b), 0n);
  const describe = (start, end) => {
    const errors = sum(frame.severity_history.slice(start, end).map(p => p.error));
    const total = sum(frame.metrics.history.slice(start, end));
    const ratio = total === 0n ? 'no records' : percent(Number(errors) / Number(total));
    return `${integer(errors)} / ${integer(total)} (${ratio})`;
  };
  return `Error + fatal logs · last 30 completed seconds: ${describe(30, 60)}; preceding 30: ${describe(0, 30)}.`;
}

export function activityText(frame) {
  const m = frame.metrics;
  const age = value => value === null ? 'None observed' : `${rate(value)}s ago`;
  let note = 'Ages at the displayed snapshot · errors include fatal records.';
  if (m.totals.records === '0') {
    if (finalStates.has(m.state)) note = 'No complete records observed in this session.';
    else if (m.state === 'waiting') note = 'Waiting for the input file to appear.';
    else if (m.pending_bytes !== '0') note = 'A partial record is buffered; waiting for a newline.';
    else if (m.state === 'following') note = 'Following new records. Use --from start to include existing file contents.';
    else note = 'Waiting for complete records from the input.';
  }
  return {
    record: frame.activity ? age(frame.activity.last_record_age_seconds) : 'Unavailable',
    error: frame.activity ? age(frame.activity.last_error_age_seconds) : 'Unavailable',
    note,
  };
}
export function elapsed(seconds) {
  const whole = Math.floor(seconds);
  return `${Math.floor(whole / 3600).toString().padStart(2, '0')}:${Math.floor(whole / 60 % 60).toString().padStart(2, '0')}:${(whole % 60).toString().padStart(2, '0')}`;
}

/** Rebuild completed seconds from each full snapshot; never append per event.
 * Floating point is only used for SVG coordinates; labels retain exact strings.
 * @param {Metrics} metrics
 */
export function historyPoints(metrics) {
  const end = Math.floor(metrics.elapsed_seconds);
  return metrics.history.map((count, i) => ({ second: end - metrics.history.length + i, count, value: Number(count) }));
}

export function parsingEvidence(frame) {
  const p = frame.parsing;
  if (!p) return {summary: 'Parser evidence unavailable.', hint: ''};
  const names = ['text', 'JSON', 'logfmt', 'profile', 'Apple', 'syslog'];
  const summary = 'Recognized in this session: ' + names.map((name, i) => `${name} ${integer(p.recognized[i])}`).join(' · ');
  const hints = [];
  if (BigInt(p.conflicting) > 0n) hints.push(`${integer(p.conflicting)} conflicting levels: select --level-field or --level-path explicitly.`);
  if (BigInt(p.numeric) > 0n) hints.push(`${integer(p.numeric)} unresolved numeric JSON levels: select/check --profile pino, python, or otel; mappings differ.`);
  if (!hints.length && BigInt(frame.metrics.totals.levels.unknown) > 0n) hints.push('For unknowns, check --level-field or --level-path. Some records contain no severity.');
  return {summary, hint: hints.join(' ')};
}
