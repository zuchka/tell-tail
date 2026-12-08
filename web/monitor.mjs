import { drawStrip } from './time-strip.mjs';
import { integer } from './frame.mjs';
import { watchMonitor } from './monitor-frame.mjs';
import { updateInputs } from './log-sources.mjs';
import { renderFacts, renderNearby, requestFields } from './monitor-inspect.mjs';

const $ = id => document.getElementById(id);
const activity = document.body.dataset.kind === 'activity';
const mcp = document.body.dataset.kind === 'mcp';
$('time-window').hidden = !activity;
$('minute-label').hidden = activity;
$('diagnostics').hidden = !mcp;
if (activity || mcp) $('tool-search').href = activity ? '/activity?view=tools' : '/mcp?view=traces';
for (const link of document.querySelectorAll('[data-ai]')) link.hidden = !activity;
for (const link of document.querySelectorAll('[data-mcp]')) link.hidden = !mcp;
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

function strip(target, row, mini = false) {
  const cells = row.marks.map((m, i) => {
    const rate = Number(m.records) / (row.measure.Log && m.seconds || 1);
    const error = m.errors !== '0';
    const empty = !m.seconds && m.records === '0';
    const cue = row.cues[i];
    const glyph = error ? '!' : cue === 'Recovery' ? '+' : cue === 'OtherRun' ? 'o' : '';
    let value;
    if (!mini) {
      const unit = row.measure.Log ? 'record' : row.measure.Calls ? 'result' : 'event';
      value = empty ? 'Unobserved' : [plural(m.records, unit), m.seconds + 's covered',
        plural(m.errors, row.measure.Log ? 'error' : 'failure'),
        row.measure.Log && m.seconds && average(m.records, m.seconds) + ' records/s',
        cue === 'OtherRun' ? 'Other run' : cue === 'Recovery' && 'Recovery'].filter(Boolean).join(' · ');
    }
    return { rate, empty, glyph, value };
  });
  drawStrip(target, cells, mini ? null : i => inspect(i, 0));
}

function evidence(row) {
  const log = row.measure.Log;
  const notes = row.notes.slice(0, 3);
  const ended = ['Complete', 'Stopped', 'Failed'].includes(row.status);
  const requests = log ? notes.map(requestFields) : [];
  const http = requests.length > 0 && requests.every(Boolean);
  const heading = row.key === 'desktop' ? 'Desktop log coverage' : row.measure.Calls ? 'Tool results' : row.measure.Server ? 'Startup evidence'
    : !log ? 'No retained evidence' : log.all_timeouts ? (log.errors === '3' ? 'Three upstream timeouts' : plural(log.errors, 'upstream timeout'))
    : notes.length ? 'Recent errors' : log.errors !== '0' ? 'Error evidence unavailable'
    : log.seconds ? 'No errors in covered intervals' : ended ? 'No retained error previews'
    : row.status === 'Waiting' ? 'Waiting for the file' : 'Waiting for a completed second';
  text($('heading'), heading);
  $('columns').hidden = !http || shown.rows.length > 1;
  $('kind').hidden = row.key === 'desktop' || !log || shown.rows.length > 1;
  const list = $('notes');
  while (list.childElementCount > notes.length) list.lastChild.remove();
  notes.forEach((n, i) => {
    const el = list.children[i] || list.appendChild(node('button'));
    el.onclick = () => inspect(null, i);
    el.className = 'evidence' + (http ? ' http' : '') + ((inspection ? inspection.notes[inspection.index] === n : selected === i) ? ' selected' : '');
    const label = log ? (n.fatal ? 'FATAL' : 'ERROR') : row.measure.Calls
      ? n.details.find(x => x.startsWith('Process exit')) || (n.failed ? 'Failed' : 'View call')
      : n.details.find(x => /^(Recovered|Other run)/.test(x))?.split(' · ')[0] || (n.failed ? 'Failed' : 'Observed');
    const fields = [clock(n.received_ms), ...(http ? requests[i] : [n.title, label])];
    while (el.childElementCount > fields.length) el.lastChild.remove();
    fields.forEach((value, j) => {
      const field = el.children[j] || el.appendChild(node('span'));
      field.className = j === 2 && n.failed ? 'bad' : j === 2 && label.startsWith('Recovered') ? 'good' : '';
      text(field, value);
    });
    el.title = n.title;
  });
  const inside = row.notes.filter(n => n.mark !== null).length;
  const coverage = [];
  if (log && (!log.seconds || ended)) {
    const session = row.context.find(line => line.startsWith('Session · '));
    if (session) coverage.push(session);
  }
  if (row.key === 'desktop') {
    coverage.push('Aggregate counts only. Log bodies are never retained. Waiting for tool or MCP observations.');
  } else if (log && BigInt(log.errors) > inside) coverage.push(`${inside} of ${integer(log.errors)} error previews retained in this window`);
  if (log && inside < row.notes.length) coverage.push('Includes receipts outside the completed intervals');
  if (row.partial) coverage.push('Partial coverage');
  text($('coverage'), coverage.join(' · '));
}

let inspection, selected = 0;
function readout(row, compact = false) {
  const { Log: log, Calls: calls, Server: server } = row.measure;
  if (log) {
    const errors = log.errors !== '0';
    const value = log.rate === null ? '—' : integer(log.rate);
    const status = !compact && !log.seconds ? 'No coverage yet' : errors ? plural(log.errors, 'error') : compact ? row.status : '0 errors';
    const total = `${plural(log.records, 'record')} in ${log.seconds}s`;
    const summary = !log.seconds ? 'No completed seconds yet' : shown.rows.length > 1
      ? total : `${total} · Avg ${average(log.records, log.seconds)}/s`;
    return [value, compact ? '/s' : 'records/s', status, errors || row.status === 'Failed' ? 'bad' : '', summary];
  }
  if (calls) return [integer(calls.calls), calls.calls === '1' ? 'call' : 'calls', row.status,
    calls.failed === '0' ? '' : 'bad', `${plural(calls.results, 'result')} · ${row.context[1] || 'Bars count received results'}`];
  if (server) return [server.ready ? 'Ready' : '—', '', row.status,
    server.recovered ? 'good' : row.status === 'Unresolved' ? 'bad' : '', `${plural(server.events, 'event')} · Last observed state`];
  return ['—', '', row.status, row.status === 'Failed' ? 'bad' : '', 'No current measurements'];
}

const requested = new URL(location.href).searchParams.get('source');
let key = requested === null ? undefined : 'managed:' + requested;
let requestedKey = key;
const currentRow = () => shown?.rows.find(r => r.key === key) ?? (requestedKey ? undefined : shown?.rows[0]);
function select(id) {
  if (inspection || id === key) return;
  if (requestedKey) {
    requestedKey = undefined;
    history.replaceState(null, '', location.pathname);
  }
  key = id;
  selected = 0;
  paint();
  status(connection);
}
function sourceButton(id) {
  const el = node('button', 'source');
  el.dataset.key = id;
  const band = node('span', 'strip');
  band.setAttribute('aria-hidden', 'true');
  el.append(node('strong'), node('time'), band, node('span', 'rate'), node('span', 'outcome'));
  el.onclick = () => select(id);
  return el;
}
function rail() {
  const list = $('rail');
  const rows = currentRow() && shown.rows.length > 1 ? shown.rows : [];
  list.hidden = !rows.length;
  $('layout').classList.toggle('split', !!rows.length);
  const controls = new Map([...list.children].map(el => [el.dataset.key, el]));
  const present = new Set(rows.map(r => r.key));
  for (const [id, el] of controls) if (!present.has(id)) el.remove();
  rows.forEach((row, i) => {
    const el = controls.get(row.key) || sourceButton(row.key);
    if (list.children[i] !== el) list.insertBefore(el, list.children[i] || null);
    const [name, age, band, rate, outcome] = el.children;
    const [value, unit, state, tone] = readout(row, true);
    text(name, row.label);
    el.title = row.label;
    text(age, last(shown, row));
    text(rate, value + (unit && unit !== '/s' ? ' ' : '') + unit);
    text(outcome, state);
    outcome.className = 'outcome ' + tone;
    el.setAttribute('aria-pressed', String(row.key === key));
    el.setAttribute('aria-disabled', String(!!inspection));
    el.tabIndex = row.key === key && !inspection ? 0 : -1;
    strip(band, row, true);
  });
}
$('rail').onkeydown = e => {
  if (inspection || !['ArrowDown','ArrowUp','Home','End'].includes(e.key)) return;
  e.preventDefault();
  const el = { ArrowDown: e.target.nextElementSibling, ArrowUp: e.target.previousElementSibling,
    Home: $('rail').firstElementChild, End: $('rail').lastElementChild }[e.key];
  if (el) { select(el.dataset.key); el.focus(); }
};


function inspect(mark = null, index = selected) {
  if (!shown || !currentRow()) return;
  const row = currentRow();
  const notes = mark === null ? row.notes : row.notes.filter(n => n.mark === mark);
  if (mark !== null && row.marks[mark].errors !== '0') {
    // A failure and a later success can share a mark. Never open the success
    // as the explanation for a failure whose evidence has expired.
    const failure = notes.findIndex(n => n.failed);
    if (failure < 0) notes.length = 0;
    else index = failure;
  } else if (mark === null && !inspection) {
    selected = index;
  }
  const restore = inspection?.restore || { target: document.activeElement, y: scrollY, rail: $('rail').scrollTop };
  inspection = { mark, notes, index: Math.min(index, Math.max(0, notes.length - 1)), restore };
  $('nearby-range').value = mark !== null || notes.length ? 'near' : 'retained';
  $('nearby-source').value = 'current';
  $('failures-only').checked = false;
  $('nearby').open = !!(row.measure.Calls || row.measure.Server);
  frozen = true;
  paint();
  status(connection);
  $('back').focus({ preventScroll: true });
  $('focus').scrollIntoView({ block: 'nearest' });
}

let review;
function closeReview() {
  review?.abort();
  $('reliability').open = false;
  $('review').replaceChildren();
}
$('reliability').ontoggle = async () => {
  if (!$('reliability').open) return closeReview();
  if (!inspection || $('reliability').hidden) return;
  const {notes, index, mark} = inspection;
  const {signal} = review = new AbortController();
  text($('review'), 'Reading frozen counts…');
  try {
    const {reviewSelection} = await import('./monitor-reliability.mjs');
    if (!signal.aborted) reviewSelection($('review'), shown, currentRow(), notes[index], mark, signal);
  } catch {
    if (!signal.aborted) text($('review'), 'Reliability unavailable. Reopen to retry.');
  }
};

function detail(row) {
  const open = !!inspection;
  document.body.classList.toggle('inspecting', open);
  for (const id of ['detail', 'back', 'steps']) $(id).hidden = !open;
  for (const id of ['watch', 'inspect']) $(id).hidden = open;
  $('recent').hidden = open && !!(row.measure.Calls || row.measure.Server);
  $('nearby').hidden = !open || !shown.rows.some(r => r.measure.Calls || r.measure.Server);
  $('diagnostics').hidden = !mcp || (open && !!row.measure.Server);
  if (!open) return;
  $('tool-search').hidden = !(activity || mcp) || !row.measure.Calls;
  $('server-search').hidden = !(activity || mcp) || !row.measure.Server;
  const { notes, index, mark } = inspection;
  const note = notes[index];
  $('prev').disabled = !index;
  $('next').disabled = index + 1 >= notes.length;
  text($('position'), notes.length ? `${index+1}/${notes.length}` : '0/0');
  const record = $('record-link');
  record.hidden = !(activity && note && (row.measure.Calls || row.measure.Server));
  $('reliability').hidden = record.hidden;
  closeReview();
  if (!record.hidden) {
    const pin = new URLSearchParams({id:note.id, epoch:row.revision, as_of:row.generation, clock:'receipt'});
    record.href = '/activity/reliability?' + pin;
  } else record.removeAttribute('href');
  const interval = mark === null ? '' : $('strip').children[mark].title;
  text($('when'), [interval, note && `Received ${clock(note.received_ms)} · #${note.id}`].filter(Boolean).join(' · ') || 'Source details');
  const missing = mark !== null && row.marks[mark].errors !== '0';
  text($('preview'), note ? note.title : missing ? 'Error evidence unavailable for this interval.' : 'No retained preview for this selection.');
  renderFacts($('facts'), note, row);
  if (!$('nearby').hidden) renderNearby(shown, row, note, mark);
  if (mark !== null && BigInt(row.marks[mark].errors) > notes.filter(n => n.failed).length) {
    $('facts').append('\nSome error previews for this interval are unavailable.');
  }
  // These counts belong to the same publication as the selected preview.
  // The independent metrics reader can already be on a later revision.
  const managed = /^managed:[0-9]+$/.test(row.key);
  const file = managed || (row.key !== 'desktop' && !!row.measure.Log);
  text($('context').querySelector('summary'), file ? 'Measurements and parsing' : 'Source details');
  text($('observed'), file && row.measure.Log ? 'Frozen at ' + clock(row.observed_ms) : '');
  text($('measurements'), row.context.join('\n') || 'No measurements in Watch. Check this input in Sources.');
  const charts = $('charts');
  charts.hidden = !file;
  if (file) {
    charts.href = managed ? '/logs?source=' + row.key.slice(8) : '/logs';
    text(charts, row.measure.Log ? 'Live charts and exact totals (new tab)' : 'Check for retained totals (new tab)');
  } else charts.removeAttribute('href');
  if (!note) $('context').open = true;
  const cursor = mark ?? note?.mark;
  if (cursor != null) $('strip').children[cursor].classList.add('chosen');
}

function leave(resume) {
  closeReview();
  $('reliability').hidden = true;
  const restore = inspection?.restore;
  inspection = null;
  frozen = !resume;
  $('context').open = false;
  $('nearby').onchange = null;
  $('nearby-events').replaceChildren();
  paint();
  status(connection);
  if (restore) {
    const target = restore.target?.isConnected && restore.target !== document.body ? restore.target : $('inspect');
    target.focus({ preventScroll: true });
    $('rail').scrollTop = restore.rail;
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

let latest, shown, frozen = false;
function paint() {
  if (!frozen) shown = latest;
  if (!shown) return;
  const row = currentRow();
  key = row?.key ?? requestedKey;
  $('missing').hidden = !requestedKey || !!row;
  rail();
  const launch = shown.rows.find(r => r.key === 'primary');
  const parent = launch?.context[0]?.split('/').at(-2);
  text($('scope'), shown.demo ? 'Demo' : parent || (document.body.dataset.collector === 'managed' ? 'Local collector' : ''));
  $('omitted').hidden = !shown.omitted;
  text($('omitted'), shown.omitted + ' additional sources omitted');
  text($('empty'), 'No sources yet. Add a log file or wait for activity.');
  $('empty').hidden = !!row || !!requestedKey;
  $('focus').hidden = !row;
  text($('clock'), clock(shown.at_ms));
  if (!row) return;
  const [value, unit, finding, tone, description] = readout(row);
  const mixed = shown.rows.some(r => r.measure.Calls || r.measure.Server);
  text($('legend-unit'), mixed ? 'Input' : 'Records/s');
  text($('legend-error'), mixed ? 'Failure' : 'Error');
  $('recovery').hidden = $('other').hidden = !shown.rows.some(r => r.measure.Server);
  text($('name'), row.label);
  $('name').title = row.measure.Log ? row.context[0] || row.label : row.label;
  const lifecycle = row.measure.Calls ? 'Tool calls' : row.measure.Server ? 'Server startup'
    : row.status === 'Following' ? 'Following file' : row.status;
  text($('status'), shown.demo ? 'Demo · ' + lifecycle : lifecycle);
  text($('record-rate'), value);
  text($('unit'), unit);
  text($('finding'), finding);
  $('finding').className = tone;
  text($('age'), row.last_ms === null ? 'No receipt yet' : 'Last ' + last(shown, row));
  text($('summary'), description);
  strip($('strip'), row);
  detail(row);
  evidence(row);
}

// Search and archive reads leave the selected minute mounted, even when
// the selected row disappears from the latest publication.
let finding;
async function openFind() {
  if (finding || archive || !activity || !shown?.activity) return;
  const controller = new AbortController();
  const target = document.activeElement;
  const y = scrollY, rail = $('rail').scrollTop;
  const exit = resume => {
    controller.abort();
    finding = null;
    document.body.classList.remove('finding');
    $('find-clock').hidden = $('find-panel').hidden = true;
    if (resume) leave(true);
    else status(connection);
    (resume ? $('freeze') : target !== document.body && target?.isConnected ? target : $('find-open')).focus({preventScroll:true});
    if (!resume) $('rail').scrollTop = rail;
    window.scrollTo(0, resume ? 0 : y);
  };
  finding = {exit, back: () => exit(false)};
  frozen = true;
  document.body.classList.add('finding');
  $('find-clock').hidden = $('find-panel').hidden = false;
  for (const field of $('find-panel').querySelectorAll('input, select')) field.disabled = true;
  text($('find-clock'), clock(Math.floor(shown.at_ms / 1000) * 1000));
  text($('find-status'), 'Reading activity…');
  $('find-back').onclick = () => finding.back();
  status(connection);
  window.scrollTo(0, 0);
  try {
    const {mountFind} = await import('./monitor-find.mjs');
    if (!controller.signal.aborted) {
      Object.assign(finding, mountFind(shown, controller.signal, () => exit(false)));
      if (latest.epoch !== shown.epoch) finding.expire();
    }
  } catch {
    if (!controller.signal.aborted) text($('find-status'), 'Find unavailable. Go back and try again.');
  }
}
$('find-open').onclick = openFind;

// Keep the minute and its open investigation mounted. Back must restore
// the exact selection, even if the collector has since dropped that row.
let archive;
async function openHistory() {
  const dataset = $('time-window').value;
  if (dataset === 'minute') return returnToMinute(false);
  const y = archive?.y ?? scrollY;
  if (archive?.dataset !== dataset) {
    for (const select of $('history-filters').children) select.selectedIndex = 0;
  }
  $('history-filters').hidden = true;
  archive?.controller.abort();
  const controller = new AbortController();
  archive = {controller, y, dataset};
  frozen = true;
  document.body.classList.add('past');
  $('history-panel').hidden = false;
  text($('history-title'), $('time-window').selectedOptions[0].text);
  text($('history-scope'), dataset === 'saved'
    ? 'Local archive · All workspaces. Unmatched imports are counted separately.'
    : 'All workspaces · Imports without a reliable match. Excluded from saved counts.');
  text($('history-status'), 'Reading local history…');
  $('history-results').replaceChildren();
  status(connection);
  try {
    const {readHistory} = await import('./monitor-history.mjs');
    if (!controller.signal.aborted) readHistory(dataset, controller.signal);
  } catch {
    if (!controller.signal.aborted) text($('history-status'), 'History unavailable. Refresh to retry.');
  }
}
function returnToMinute(resume) {
  const {controller, y} = archive;
  controller.abort();
  archive = null;
  document.body.classList.remove('past');
  $('time-window').value = 'minute';
  $('history-panel').hidden = true;
  $('history-results').replaceChildren();
  if (resume || !currentRow()) leave(true);
  else status(connection);
  $('time-window').focus({preventScroll:true});
  window.scrollTo(0, resume ? 0 : y);
}
if (activity) {
  $('time-window').onchange = $('history-refresh').onclick = openHistory;
  $('history-back').onclick = () => returnToMinute(false);
}

let connection = 'Connecting';
function status(value) {
  connection = value;
  const trouble = ['Stale', 'Invalid frame', 'Reconnecting'].includes(value);
  $('find-open').hidden = !activity || !shown?.activity;
  $('find-unavailable').hidden = $('timeline').hidden = !activity || !!shown?.activity || (!shown && !trouble);
  updateInputs(latest, trouble ? value : null);
  $('freeze').disabled = !archive && !frozen && !currentRow();
  $('freeze').setAttribute('aria-pressed', String(frozen));
  text($('freeze'), frozen ? 'Go live' : 'Freeze');
  text($('edge'), frozen || ['Complete', 'Stopped', 'Failed'].includes(currentRow()?.status) ? 'End' : 'Now');
  text($('state'), frozen ? 'Frozen' : trouble ? 'Offline' : value);
  if (archive) return;
  const now = latest?.rows.find(r => r.key === currentRow()?.key);
  const changed = frozen && currentRow() && (!now || now.revision !== currentRow()?.revision
    || ['Complete','Stopped','Failed','Paused','Stale'].includes(now.status) && currentRow()?.status !== now.status);
  $('notice').hidden = !trouble && !changed;
  $('retry').hidden = !trouble;
  text($('connection'), trouble ? value + (shown ? ' · Last valid view retained' : ' · Waiting for data') : changed ? (now ? 'Current source · ' + now.status + ' · Go live to refresh' : 'Source removed · Frozen evidence retained') : '');
}
function freeze() {
  if (finding) return finding.exit(true);
  if (archive) return returnToMinute(true);
  if (currentRow() || frozen) leave(frozen);
}
$('freeze').onclick = freeze;
document.addEventListener('keydown', event => {
  if (event.altKey || event.ctrlKey || event.metaKey || event.repeat || event.isComposing || event.defaultPrevented) return;
  if (event.target.closest('dialog')) return;
  if (finding) {
    if (event.key === 'Escape' && !event.target.closest('select')) {
      event.preventDefault();
      finding.back();
    } else if (event.key === ' ' && event.target === document.body) {
      event.preventDefault();
      finding.exit(true);
    }
    return;
  }
  if (archive) {
    if (event.key === 'Escape') returnToMinute(false);
    if (event.key === ' ' && event.target === document.body) {
      event.preventDefault();
      returnToMinute(true);
    }
    return;
  }
  if (!shown) return;
  if (event.key === 'Escape' && inspection) return leave(false);
  if (event.target.closest('input, select, textarea')) return;
  if (event.key === '/' && activity && shown.activity && !event.target.isContentEditable) {
    event.preventDefault();
    return openFind();
  }
  if (inspection && !event.target.closest('#strip') && ['ArrowRight','ArrowLeft'].includes(event.key)) {
    event.preventDefault();
    return step(event.key === 'ArrowRight' ? 1 : -1);
  }
  if (!inspection && (event.target === document.body || event.target.closest('#notes'))) {
    if (event.key === 'Enter' && event.target === document.body) return inspect();
    if (['ArrowDown', 'ArrowUp'].includes(event.key)) {
      event.preventDefault();
      const delta = event.key === 'ArrowDown' ? 1 : -1;
      if (shown.rows.length > 1) {
        const next = shown.rows[shown.rows.indexOf(currentRow()) + delta];
        if (next) select(next.key);
      } else if (currentRow()?.notes.length) {
        selected = Math.max(0, Math.min(2, currentRow().notes.length - 1, selected + delta));
        evidence(currentRow());
        $('notes').children[selected].focus();
      }
      return;
    }
  }
  if (event.key === ' ' && !event.target.closest('nav, a, summary, #retry, #freeze, #review button')) {
    event.preventDefault();
    freeze();
  }
});
$('retry').onclick = watchMonitor(frame => {
  latest = frame;
  if (finding && frame.epoch !== shown.epoch) finding.expire?.();
  if (!frozen) {
    const prior = currentRow();
    if (prior && selected) {
      const next = frame.rows.find(r => r.key === prior.key && r.revision === prior.revision);
      const id = prior.notes[selected]?.id;
      const index = next?.notes.slice(0, 3).findIndex(n => n.id === id) ?? -1;
      selected = Math.max(0, index);
      if ($('notes').contains(document.activeElement)) {
        (index < 0 ? $('inspect') : $('notes').children[index])?.focus({ preventScroll: true });
      }
    }
    paint();
  }
}, status);
