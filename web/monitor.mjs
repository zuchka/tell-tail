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
      const mark = node('button', 'mark');
      mark.onclick = () => inspect(i, 0);
      mark.tabIndex = i === 29 ? 0 : -1;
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
    mark.classList.remove('chosen');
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
    const el = list.children[i] || list.appendChild(node('button'));
    el.onclick = () => inspect(null, i);
    el.className = 'evidence' + (http ? ' http' : '') + ((inspection ? inspection.notes[inspection.index] === n : selected === i) ? ' selected' : '');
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

let inspection, selected = 0;
const currentRow = () => shown?.rows[0];

function inspect(mark = null, index = selected) {
  if (!shown || !currentRow()) return;
  const row = currentRow();
  const notes = mark === null ? row.notes : row.notes.filter(n => n.mark === mark);
  const restore = inspection?.restore || { target: document.activeElement, y: scrollY };
  inspection = { mark, notes, index: Math.min(index, Math.max(0, notes.length - 1)), restore };
  frozen = true;
  paint();
  status(connection);
  $('back').focus({ preventScroll: true });
  $('focus').scrollIntoView({ block: 'nearest' });
}

function detail(row) {
  const open = !!inspection;
  document.body.classList.toggle('inspecting', open);
  for (const id of ['detail', 'back', 'steps']) $(id).hidden = !open;
  for (const id of ['watch', 'inspect']) $(id).hidden = open;
  if (!open) return;
  const { notes, index, mark } = inspection;
  const note = notes[index];
  $('prev').disabled = !index;
  $('next').disabled = index + 1 >= notes.length;
  text($('position'), notes.length ? `${index+1}/${notes.length}` : '0/0');
  const interval = mark === null ? '' : $('strip').children[mark].title;
  text($('when'), [interval, note && `Received ${clock(note.received_ms)} · #${note.id}`].filter(Boolean).join(' · ') || 'Source details');
  const missing = mark !== null && row.marks[mark].errors !== '0';
  text($('preview'), note ? note.title : missing ? 'Error evidence unavailable for this interval.' : 'No retained preview for this selection.');
  const facts = note ? [...note.details] : [];
  if (mark !== null && BigInt(row.marks[mark].errors) > notes.filter(n => n.failed).length) {
    facts.push('Some error previews for this interval are unavailable.');
  }
  text($('facts'), facts.join('\n'));
  text($('context').querySelector('div'), row.context.join('\n'));
  if (!note) $('context').open = true;
  const cursor = mark ?? note?.mark;
  if (cursor != null) $('strip').children[cursor].classList.add('chosen');
}

function leave(resume) {
  const restore = inspection?.restore;
  inspection = null;
  frozen = !resume;
  $('context').open = false;
  paint();
  status(connection);
  if (restore) {
    const target = restore.target?.isConnected && restore.target !== document.body ? restore.target : $('inspect');
    target.focus({ preventScroll: true });
    window.scrollTo(0, restore.y);
  }
}
function step(delta) {
  const next = inspection.index + delta;
  if (next < 0 || next >= inspection.notes.length) return;
  inspection.index = next;
  const trigger = document.activeElement;
  paint();
  if (trigger.disabled) $(delta > 0 ? 'prev' : 'next').focus({ preventScroll: true });
}
$('inspect').onclick = () => inspect();
$('back').onclick = () => leave(false);
$('prev').onclick = () => step(-1);
$('next').onclick = () => step(1);
$('strip').onkeydown = event => {
  if (!['ArrowRight', 'ArrowLeft'].includes(event.key)) return;
  event.preventDefault();
  const peer = event.key === 'ArrowRight' ? event.target.nextElementSibling : event.target.previousElementSibling;
  if (peer) {
    event.target.tabIndex = -1;
    peer.tabIndex = 0;
    peer.focus();
  }
};

let latest, shown, frozen = false;
function paint() {
  if (!frozen) shown = latest;
  if (!shown) return;
  const row = currentRow();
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
  detail(row);
  evidence(row);
}

let connection = 'Connecting';
function status(value) {
  connection = value;
  const trouble = ['Stale', 'Invalid frame', 'Reconnecting'].includes(value);
  const now = latest?.rows.find(r => r.key === currentRow()?.key);
  const changed = frozen && (!now || now.revision !== currentRow()?.revision
    || ['Complete','Stopped','Failed','Paused','Stale'].includes(now.status) && currentRow()?.status !== now.status);
  $('notice').hidden = !trouble && !changed;
  $('retry').hidden = !trouble;
  text($('connection'), trouble ? value + (shown ? ' · Last valid view retained' : ' · Waiting for data') : changed ? (now ? 'Current source · ' + now.status + ' · Go live to refresh' : 'Source removed · Frozen evidence retained') : '');
  text($('state'), frozen ? 'Frozen' : trouble ? 'Offline' : value);
}
function freeze() {
  if (shown) leave(frozen);
}
$('freeze').onclick = freeze;
document.addEventListener('keydown', event => {
  if (event.altKey || event.ctrlKey || event.metaKey || event.repeat || !shown) return;
  if (event.target.closest('dialog, input, select, textarea')) return;
  if (event.key === 'Escape' && inspection) return leave(false);
  if (inspection && !event.target.closest('#strip') && ['ArrowRight','ArrowLeft'].includes(event.key)) {
    event.preventDefault();
    return step(event.key === 'ArrowRight' ? 1 : -1);
  }
  if (event.key === 'Enter' && event.target === document.body && !inspection) return inspect();
  if (event.key === ' ' && !event.target.closest('button, a, summary')) {
    event.preventDefault();
    freeze();
  }
});
$('retry').onclick = watchMonitor(frame => {
  latest = frame;
  if (!frozen) paint();
}, status);
