import { integer } from './frame.mjs';
import { watchMonitor } from './monitor-frame.mjs';

const $ = id => document.getElementById(id);
function text(el, value) {
  if (el.textContent !== value) el.textContent = value;
}
function node(tag, className = '') {
  const el = document.createElement(tag);
  el.className = className;
  return el;
}
const clock = time => time === null ? 'Unknown' : new Date(time).toTimeString().slice(0, 8);
const plural = (value, unit) => `${integer(value)} ${unit}${value === '1' ? '' : 's'}`;
function average(records, seconds) {
  const tenths = (BigInt(records) * 10n + BigInt(Math.floor(seconds / 2))) / BigInt(seconds);
  return `${integer(tenths / 10n)}.${tenths % 10n}`;
}
function last(frame, row) {
  if (row.last_ms === null) return 'No receipt yet';
  const age = Math.max(0, Math.floor((frame.at_ms - row.last_ms) / 1000));
  return age < 60 ? `${age}s ago` : age < 3600 ? `${Math.floor(age / 60)}m ago` : `${Math.floor(age / 3600)}h ago`;
}

function strip(target, row) {
  if (!target.children.length) {
    for (let i = 0; i < 30; i++) {
      const mark = node('span', 'mark');
      mark.append(node('i'));
      target.append(mark);
    }
  }
  const rates = row.marks.map(m => Number(m.records) / (m.seconds || 1));
  const max = Math.max(1, ...rates);
  row.marks.forEach((m, i) => {
    const mark = target.children[i], bar = mark.firstChild;
    const error = m.errors !== '0';
    const empty = !m.seconds && m.records === '0';
    const value = empty ? 'Unobserved' : `${plural(m.records, 'record')} · ${m.seconds}s covered · ${plural(m.errors, 'error')}`;
    const label = `−${60 - i * 2}s to −${58 - i * 2}s · ${value}`;
    mark.title = label;
    mark.setAttribute('aria-label', label);
    bar.className = error ? 'failure' : rates[i] ? '' : 'idle';
    bar.style.height = empty ? '0' : !rates[i] ? '3px' : `max(${error ? 16 : 4}px, ${100 * rates[i] / max}%)`;
    text(bar, error ? '!' : '');
  });
}

// Only expand complete structured evidence. The original preview stays available.
function request(note) {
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

function evidence(row) {
  const log = row.measure.Log;
  const notes = row.notes.slice(0, 3);
  const requests = notes.map(request);
  const http = notes.length > 0 && requests.every(Boolean);
  const heading = log.all_timeouts ? (log.errors === '3' ? 'Three upstream timeouts' : plural(log.errors, 'upstream timeout'))
    : notes.length ? 'Recent errors' : log.errors !== '0' ? 'Error evidence unavailable'
    : log.seconds ? 'No errors in covered intervals' : 'Waiting for a completed second';
  text($('heading'), heading);
  $('columns').hidden = !http;
  const list = $('notes');
  while (list.childElementCount > notes.length) list.lastChild.remove();
  notes.forEach((n, i) => {
    const el = list.children[i] || list.appendChild(node('div'));
    el.className = 'evidence' + (http ? ' http' : '') + (i === 0 ? ' selected' : '');
    const fields = [clock(n.received_ms), ...(http ? requests[i] : [n.title, n.fatal ? 'FATAL' : 'ERROR'])];
    while (el.childElementCount > fields.length) el.lastChild.remove();
    fields.forEach((value, j) => {
      const field = el.children[j] || el.appendChild(node('span'));
      field.className = j === 2 ? 'bad' : '';
      text(field, value);
    });
    el.title = n.title;
  });
  const inside = row.notes.filter(n => n.mark !== null).length;
  const coverage = [];
  if (BigInt(log.errors) > inside) coverage.push(`${inside} of ${integer(log.errors)} error previews retained in this window`);
  if (inside < row.notes.length) coverage.push('Includes receipts outside the completed intervals');
  if (row.partial) coverage.push('Partial coverage');
  text($('coverage'), coverage.join(' · '));
}

let latest, shown, frozen = false;
function paint() {
  if (!frozen) shown = latest;
  if (!shown) return;
  const row = shown.rows[0];
  $('empty').hidden = !!row;
  $('focus').hidden = !row;
  $('freeze').disabled = !row;
  $('freeze').setAttribute('aria-pressed', String(frozen));
  text($('freeze'), frozen ? 'Go live' : 'Freeze');
  text($('edge'), frozen ? 'End' : 'Now');
  text($('clock'), clock(shown.at_ms));
  if (!row) return;
  const log = row.measure.Log;
  text($('name'), row.label);
  $('name').title = row.context[0] || row.label;
  text($('status'), row.status === 'Following' ? 'Following file' : row.status);
  text($('record-rate'), log.rate === null ? '—' : integer(log.rate));
  text($('unit'), 'records/s');
  text($('finding'), plural(log.errors, 'error'));
  $('finding').className = log.errors === '0' ? '' : 'bad';
  text($('age'), row.last_ms === null ? 'No receipt yet' : 'Last ' + last(shown, row));
  text($('summary'), log.seconds
    ? `${plural(log.records, 'record')} in ${log.seconds}s · Avg ${average(log.records, log.seconds)}/s`
    : 'No completed seconds yet');
  strip($('strip'), row);
  evidence(row);
}

let connection = 'Connecting';
function status(value) {
  connection = value;
  const trouble = ['Stale', 'Invalid frame', 'Reconnecting'].includes(value);
  $('notice').hidden = !trouble;
  text($('connection'), trouble ? value + (shown ? ' · Last valid view retained' : ' · Waiting for data') : '');
  text($('state'), frozen ? 'Frozen' : trouble ? 'Offline' : value);
}
function freeze() {
  frozen = !frozen;
  paint();
  status(connection);
}
$('freeze').onclick = freeze;
document.addEventListener('keydown', event => {
  if (event.altKey || event.ctrlKey || event.metaKey || event.repeat || !shown) return;
  if (event.key === ' ' && !event.target.closest('button, a, input, select, dialog')) {
    event.preventDefault();
    freeze();
  }
});
$('retry').onclick = watchMonitor(frame => {
  latest = frame;
  if (!frozen) paint();
}, status);
