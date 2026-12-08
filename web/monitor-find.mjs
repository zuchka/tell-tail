import { clock, el, outcomes, scopes, sourceNames } from './activity-format.mjs';
import { title } from './activity-feed.mjs';
import { toolFacts } from './monitor-inspect.mjs';
import { drawStrip } from './time-strip.mjs';

const $ = id => document.getElementById('find-' + id);
const names = {tools:'Tools', mcp:'MCP', desktop:'Desktop', connections:'Connections'};
const exact = ms => ms == null ? 'Unknown' : new Date(ms).toISOString().replace('T', ' ').replace('Z', ' UTC');
const concise = {opened_observed:'Opened', closed_observed:'Closed', ready_observed:'Ready', start_observed:'Start'};
const label = row => concise[row.outcome] || outcomes[row.outcome] || 'Observed';
const tone = row => row.severity === 'error' ? 'bad' : '';

function matchStrip(marks, pin, end, row) {
  const chart = el('div', 'strip');
  chart.id = 'find-strip';
  chart.setAttribute('role', 'img');
  const start = end - 60000;
  const cells = marks.map(({count, failure, recovery}, i) => {
    const from = start + i * 2000;
    const empty = !count && (pin.partial || from < pin.since_ms);
    const cue = recovery ? `Recovery · failure #${recovery.failure}, Ready #${recovery.ready}` : '';
    const value = [clock(from), empty ? 'Incomplete coverage' : `${count} matches`,
      failure && 'Failure', cue].filter(Boolean).join(' · ');
    return {rate:count, empty, glyph:failure ? '!' : recovery ? '+' : '', value};
  });
  drawStrip(chart, cells);
  const chosen = Math.floor((row.watch_ms - start) / 2000);
  cells.forEach((cell, i) => {
    chart.children[i].title = cell.value;
    if (i === chosen) chart.children[i].classList.add('current');
  });
  chart.setAttribute('aria-label', 'Matching receipts in two-second intervals. ' + cells.map(c => c.value).join('. '));
  const axis = el('div', 'axis');
  axis.append(el('time', '', clock(start)), el('span', '', 'Matches · 2s each'), el('time', '', clock(end)));
  const provenance = $('detail').querySelector('details');
  provenance.before(chart, axis);
  const witness = marks.find(m => m.recovery && [m.recovery.failure, m.recovery.ready].includes(row.id))?.recovery;
  if (witness) provenance.before(el('p', 'good', `Same run · failure #${witness.failure} followed by Ready #${witness.ready}`));
}

function evidence(item) {
  const fields = el('dl', 'inspect-fields');
  const field = (key, value) => fields.append(el('dt', '', key), el('dd', '', value));
  const tool = item.facts?.domain === 'tool' && item.reliability_verdict;
  if (!tool) field('Received', exact(item.watch_ms));
  field('Source time', exact(item.occurred_ms));
  field('Source', sourceNames[item.source] || item.source);
  field('Scope', scopes[item.scope] || 'Unknown');
  if (item.client === 'synthetic_replay') field('Origin', 'Synthetic replay');
  else if (item.historical) field('Origin', 'Read at startup');
  if (tool) {
    toolFacts(fields, {plugin:item.plugin, host:item.facts.status, verdict:item.reliability_verdict,
      first_ms:item.received_ms, result_ms:item.terminal_received_ms ?? null,
      start_observed:item.start_observed, duration_ms:item.duration_ms, duration_basis:item.duration_basis,
      gap:item.gap_observed}, exact);
  } else {
    field('Log level', item.source_level);
    if (item.attempt != null) field('Retry count', item.attempt);
  }
  const origin = el('details');
  origin.append(el('summary', '', 'Provenance'), el('p', '', [item.adapter, item.source_ref].filter(Boolean).join(' · ')));
  if (item.scope_ref) origin.append(el('p', '', 'Local scope · ' + item.scope_ref));
  for (const ref of item.evidence) {
    origin.append(el('p', '', `${ref.source} · generation ${ref.generation} · byte ${ref.offset}`));
  }
  $('detail').replaceChildren(el('p', tone(item), `${names[item.category]} · #${item.id} · ${label(item)}`),
    el('h1', '', title(item)), el('p', '', item.note), fields, origin);
  if (item.advice) $('detail').append(el('p', '', item.advice));
}

export function mountFind(frame, signal, exit) {
  const pin = new URLSearchParams({epoch:frame.epoch, as_of:frame.activity.as_of});
  const end = Math.floor(frame.at_ms / 1000) * 1000;
  const narrow = matchMedia('(max-width: 760px)');
  let selected, opened = false, expired = false, active, pending;
  const rail = $('rail'), detail = $('detail'), results = $('results');
  const list = $('list'), older = $('older'), newer = $('newer');
  // Six rows fit the rail. Server pages also have a byte limit, so keep
  // their actual boundaries and only the cursors needed to retrace them.
  const positions = [];
  const trail = [];
  let page, next, listTop, windowTop, detailParams;
  const category = $('category'), range = $('range'), query = $('query'), diagnostics = $('diagnostics');
  const filters = [query, category, range, diagnostics];
  const minute = () => range.value === 'minute';
  let timer, openFirst = false;
  function reset() {
    category.value = query.value = '';
    range.value = 'minute';
    diagnostics.checked = false;
  }
  reset();
  for (const field of filters) field.disabled = false;

  function layout() {
    const single = narrow.matches && opened;
    rail.hidden = single;
    detail.hidden = narrow.matches && !opened;
    $('back').textContent = trail.length ? '‹ Previous' : single ? '‹ Results' : '‹ Back';
  }
  function back() {
    if (trail.length) {
      const prior = trail.pop();
      return inspect(prior, prior.followed);
    }
    if (!narrow.matches || !opened) return exit();
    active?.abort();
    pending = null;
    opened = false;
    layout();
    selected?.focus({preventScroll:true});
    list.scrollTop = listTop;
    window.scrollTo(0, windowTop);
  }
  function message(text, action, run) {
    trail.length = 0;
    results.hidden = true;
    opened = false;
    layout();
    $('message').hidden = false;
    $('message').replaceChildren(el('p', '', text));
    if (action) {
      const button = el('button', 'primary', action);
      button.onclick = run;
      $('message').append(button);
    }
  }
  function expire() {
    if (expired) return;
    expired = true;
    clearTimeout(timer);
    active?.abort();
    pending = null;
    for (const field of filters) field.disabled = true;
    $('hidden').textContent = '';
    list.replaceChildren();
    detail.replaceChildren();
    $('status').textContent = 'This snapshot expired';
    message('The collector restarted or dropped this revision. Choose Go live to see current activity.');
  }
  // Only the last request may update this mounted search. A hidden tab
  // resumes its pending read at the same revision, never at the live head.
  async function read(path, render) {
    if (signal.aborted || expired) return;
    active?.abort();
    const request = active = new AbortController();
    pending = () => read(path, render);
    if (document.hidden) return;
    try {
      const response = await fetch('/api/activity/' + path, {cache:'no-store', signal:request.signal});
      if (request.signal.aborted) return;
      if (response.status === 410) return expire();
      if (!response.ok) throw new Error('Activity unavailable');
      const data = await response.json();
      if (!request.signal.aborted) render(data);
    } catch {
      if (!request.signal.aborted) {
        $('status').textContent = 'Could not read frozen activity';
        message('Check the collector connection and retry this snapshot.', 'Retry', () => load(0, true));
      }
    } finally {
      if (active === request && !request.signal.aborted) pending = null;
    }
  }
  document.addEventListener('visibilitychange', () => {
    if (document.hidden) active?.abort();
    else pending?.();
  }, {signal});
  signal.addEventListener('abort', () => {
    clearTimeout(timer);
    active?.abort();
    reset();
    for (const field of filters) field.disabled = false;
    list.replaceChildren();
    detail.replaceChildren();
    results.hidden = $('message').hidden = true;
    $('message').replaceChildren();
    $('back').textContent = '‹ Back';
  });
  function select(row, open) {
    trail.length = 0;
    listTop = list.scrollTop;
    windowTop = scrollY;
    opened = open;
    inspect(row);
  }
  function inspect(row, restore) {
    selected?.setAttribute('aria-pressed', 'false');
    selected = [...list.children].find(button => button.dataset.id === row.id);
    selected?.setAttribute('aria-pressed', 'true');
    layout();
    if (opened && narrow.matches || trail.length) $('back').focus();
    detail.textContent = 'Reading event…';
    read('item/' + row.id + '?' + detailParams, item => {
      if (item.id !== row.id || item.revision !== row.revision) return expire();
      evidence(item);
      if (minute() && page.strip?.length === 30) matchStrip(page.strip, frame.activity, end, item);
      if (!minute() && (item.watch_ms < end - 60000 || item.watch_ms >= end)) {
        const outside = el('p', '', 'Outside the frozen minute · Watch ends at ' + clock(end));
        outside.id = 'find-outside';
        detail.querySelector('dl').after(outside);
      }
      if (item.nearby.length) {
        const section = el('section', 'find-nearby');
        const headings = {tools:'tool calls', mcp:'MCP events', desktop:'desktop events', connections:'connection events'};
        section.append(el('h2', '', 'Nearby ' + headings[item.category]),
          el('p', '', 'Within 5s by receipt · Timing alone cannot establish a link.'));
        let returnTo;
        for (const peer of item.nearby) {
          const link = el('button');
          link.disabled = trail.length >= 16;
          link.append(el('time', '', clock(peer.watch_ms)), el('span', '', title(peer)), el('span', '', '→'));
          link.onclick = () => {
            // Store positions only. Re-read evidence at the pin on every return.
            trail.push({id:item.id, revision:item.revision, followed:peer.id, y:scrollY});
            opened = true;
            inspect(peer);
          };
          section.append(link);
          if (peer.id === restore) returnTo = link;
        }
        if (trail.length >= 16) section.append(el('p', '', 'Choose Previous to retrace these events.'));
        detail.querySelector('details').before(section);
        if (restore) {
          returnTo?.focus({preventScroll:true});
          window.scrollTo(0, row.y);
        }
      }
    });
  }
  function render(data, focus) {
    page = data;
    if (page.collector_epoch !== frame.epoch || page.as_of !== frame.activity.as_of) return expire();
    $('status').textContent = `${page.matched} ${page.matched === 1 ? 'match' : 'matches'} · This collector · Receipt time`;
    $('hidden').textContent = page.diagnostics_hidden ? `(${page.diagnostics_hidden} hidden)` : '';
    const warnings = [];
    if (frame.activity.partial) warnings.push('Partial coverage · Check Sources for gaps.');
    if ((!page.retained || category.value === 'tools') && !frame.demo) {
      const status = frame.activity.tool_status;
      if (status !== 'receiving') warnings.push('Tool telemetry · ' + status.replaceAll('_', ' '));
    }
    $('coverage').hidden = !warnings.length;
    $('coverage').textContent = warnings.join(' ');
    if (!page.items.length) {
      if (!page.retained) return message('No retained activity yet.');
      if (page.diagnostics_hidden) return message('Only hidden diagnostics match.', 'Show diagnostics', () => {
        diagnostics.checked = true;
        load();
        diagnostics.focus();
      });
      if (minute()) return message('No matching activity in this minute.', 'Search all retained', () => {
        range.value = 'retained';
        load();
        query.focus();
      });
      return message('No matching activity in collector memory.', 'Clear filters', () => {
        reset();
        load();
        query.focus();
      });
    }
    results.hidden = false;
    $('message').hidden = true;
    list.replaceChildren();
    // A narrow page change can reuse the same API response. Drop the old
    // preview so widening the panel selects a record from the new page.
    detail.replaceChildren();
    const {cursor, offset, start} = positions.at(-1);
    const rows = page.items.slice(offset, offset + 6);
    const after = offset + rows.length;
    next = after < page.items.length ? {cursor, offset:after, start:start + rows.length}
      : page.next_cursor && {cursor:page.next_cursor, offset:0, start:start + rows.length};
    older.disabled = !next;
    newer.disabled = positions.length === 1;
    $('position').textContent = `${start + 1}–${start + rows.length} of ${page.matched}`;
    for (const row of rows) {
      const button = el('button', 'source find-hit');
      button.dataset.id = row.id;
      button.setAttribute('aria-pressed','false');
      const date = new Date(row.watch_ms);
      const day = !minute() && date.toDateString() !== new Date(end).toDateString()
        ? date.toLocaleDateString() + ' · ' : '';
      button.append(el('time', '', day + clock(row.watch_ms)), el('span', 'outcome ' + tone(row),
        names[row.category] + ' · ' + label(row)), el('strong', '', title(row)));
      button.onclick = () => select(row, true);
      list.append(button);
    }
    list.scrollTop = 0;
    layout();
    if (focus) list.firstElementChild.focus();
    if (openFirst) list.firstElementChild.click();
    else if (!narrow.matches) select(rows[0], false);
  }
  function move(forward) {
    trail.length = 0;
    const before = positions.at(-1);
    if (forward) positions.push(next);
    else positions.pop();
    if (before.cursor !== positions.at(-1).cursor) return load(0, true);
    openFirst = false;
    selected = null;
    render(page, true);
  }
  older.addEventListener('click', () => move(true), {signal});
  newer.addEventListener('click', () => move(false), {signal});
  function load(delay = 0, keepPage = false) {
    trail.length = 0;
    active?.abort();
    pending = null;
    clearTimeout(timer);
    openFirst = false;
    selected = null;
    opened = false;
    if (!keepPage) positions.splice(0, positions.length, {cursor:null, offset:0, start:0});
    list.replaceChildren();
    detail.replaceChildren();
    layout();
    results.hidden = $('message').hidden = true;
    $('status').textContent = 'Reading activity…';
    $('range-label').textContent = minute() ? clock(end - 60000) + ' – ' + clock(end) : 'Collector memory only';
    $('hidden').textContent = '';
    $('coverage').hidden = true;
    const params = new URLSearchParams(pin);
    const {cursor} = positions.at(-1);
    params.set('watch_at', frame.at_ms);
    if (minute()) {
      params.set('since', end - 60000);
      params.set('until', end);
    }
    if (category.value) params.set('category', category.value);
    if (diagnostics.checked) params.set('diagnostics', 'true');
    const term = query.value.trim();
    if (new TextEncoder().encode(term).length > 256) {
      $('status').textContent = 'Search is too long. Use up to 256 bytes.';
      return;
    }
    if (term) params.set('q', term);
    detailParams = params.toString();
    if (cursor) params.set('cursor', cursor);
    timer = setTimeout(() => read('items?' + params, data => render(data, keepPage)), delay);
  }
  list.addEventListener('keydown', event => {
    if (!['ArrowDown','ArrowUp'].includes(event.key)) return;
    event.preventDefault();
    const next = event.key === 'ArrowDown' ? event.target.nextElementSibling : event.target.previousElementSibling;
    if (next) {
      next.focus();
      if (!narrow.matches) next.click();
    }
  }, {signal});
  narrow.addEventListener('change', () => {
    layout();
    if (!narrow.matches && !results.hidden && !detail.querySelector('dl')) {
      (selected || list.firstElementChild)?.click();
    }
  }, {signal});
  for (const field of [category, range, diagnostics]) field.addEventListener('change', () => load(), {signal});
  query.addEventListener('input', () => load(160), {signal});
  query.addEventListener('keydown', event => {
    if (event.isComposing || event.key !== 'Enter') return;
    event.preventDefault();
    if (list.firstElementChild) list.firstElementChild.click();
    else openFirst = true;
  }, {signal});
  load();
  query.focus({preventScroll:true});
  return {back, expire};
}
