import { clock, el, outcomes, scopes, sourceNames } from './activity-format.mjs';
import { title } from './activity-feed.mjs';
import { toolFacts } from './monitor-inspect.mjs';

const $ = id => document.getElementById('find-' + id);
const names = {tools:'Tools', mcp:'MCP', desktop:'Desktop', connections:'Connections'};
const exact = ms => ms == null ? 'Unknown' : new Date(ms).toISOString().replace('T', ' ').replace('Z', ' UTC');
const label = row => outcomes[row.outcome] || 'Observed';
const tone = row => row.severity === 'error' ? 'bad' : '';

function evidence(row, item) {
  const fields = el('dl', 'inspect-fields');
  const field = (key, value) => fields.append(el('dt', '', key), el('dd', '', value));
  field(row.result_receipt ? 'Result received' : 'Received', exact(row.watch_ms));
  field('Source time', exact(item.occurred_ms));
  field('Source', sourceNames[item.source] || item.source);
  field('Scope', [scopes[item.scope] || 'Unknown', item.scope_ref].filter(Boolean).join(' · '));
  if (item.client === 'synthetic_replay') field('Origin', 'Synthetic replay');
  else if (item.historical) field('Origin', 'Read at startup');
  if (item.facts?.domain === 'tool' && item.reliability_verdict) {
    toolFacts(fields, {plugin:item.plugin, host:item.facts.status, verdict:item.reliability_verdict,
      first_ms:item.received_ms, result_ms:item.terminal_received_ms ?? null,
      start_observed:item.start_observed, duration_ms:item.duration_ms, duration_basis:item.duration_basis,
      gap:item.gap_observed});
  } else {
    field('Log level', item.source_level);
    if (item.attempt != null) field('Retry count', item.attempt);
  }
  const origin = el('details');
  origin.append(el('summary', '', 'Provenance'), el('p', '', [item.adapter, item.source_ref].filter(Boolean).join(' · ')));
  for (const ref of item.evidence) {
    origin.append(el('p', '', `${ref.source} · generation ${ref.generation} · byte ${ref.offset}`));
  }
  $('detail').replaceChildren(el('p', tone(row), `${names[row.category]} · #${row.id} · ${label(row)}`),
    el('h1', '', title(row)), el('p', '', item.note), fields, origin);
  if (item.advice) $('detail').append(el('p', '', item.advice));
}

export function mountFind(frame, signal, exit) {
  const pin = new URLSearchParams({epoch:frame.epoch, as_of:frame.activity.as_of});
  const end = Math.floor(frame.at_ms / 1000) * 1000;
  const narrow = matchMedia('(max-width: 760px)');
  let selected, opened = false, expired = false, active, pending;
  const rail = $('rail'), detail = $('detail'), results = $('results');
  const category = $('category');
  category.value = '';
  $('range-label').textContent = clock(end - 60000) + ' – ' + clock(end);

  function layout() {
    const single = narrow.matches && opened;
    rail.hidden = single;
    detail.hidden = narrow.matches && !opened;
    $('back').textContent = single ? '‹ Results' : '‹ Back';
  }
  function back() {
    if (!narrow.matches || !opened) return exit();
    opened = false;
    layout();
    selected?.focus({preventScroll:true});
  }
  function message(text, action, run) {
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
    active?.abort();
    pending = null;
    category.disabled = true;
    rail.replaceChildren();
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
        message('Check the collector connection and retry this snapshot.', 'Retry', load);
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
    active?.abort();
    category.disabled = false;
    rail.replaceChildren();
    detail.replaceChildren();
    results.hidden = $('message').hidden = true;
    $('message').replaceChildren();
    $('back').textContent = '‹ Back';
  });
  function select(button, row, open) {
    selected?.setAttribute('aria-pressed', 'false');
    selected = button;
    selected.setAttribute('aria-pressed', 'true');
    opened = open;
    layout();
    if (open && narrow.matches) $('back').focus();
    detail.textContent = 'Reading event…';
    read('item/' + row.id + '?' + pin, item => {
      if (item.id !== row.id || item.revision !== row.revision) return expire();
      evidence(row, item);
    });
  }
  function render(page) {
    if (page.collector_epoch !== frame.epoch || page.as_of !== frame.activity.as_of) return expire();
    $('status').textContent = `${page.matched} ${page.matched === 1 ? 'match' : 'matches'} · This collector · Receipt time`;
    if (!page.items.length) return message(page.retained ? 'No matching activity in this minute.' : 'No retained activity yet.');
    results.hidden = false;
    $('message').hidden = true;
    rail.replaceChildren();
    for (const row of page.items) {
      const button = el('button', 'source find-hit');
      button.dataset.id = row.id;
      button.setAttribute('aria-pressed','false');
      button.append(el('time', '', clock(row.watch_ms)), el('span', 'outcome ' + tone(row),
        names[row.category] + ' · ' + label(row)), el('strong', '', title(row)));
      button.onclick = () => select(button, row, true);
      rail.append(button);
    }
    rail.scrollTop = 0;
    layout();
    if (!narrow.matches) select(rail.firstElementChild, page.items[0], false);
  }
  function load() {
    selected = null;
    opened = false;
    detail.replaceChildren();
    layout();
    results.hidden = $('message').hidden = true;
    $('status').textContent = 'Reading activity…';
    const params = new URLSearchParams(pin);
    params.set('watch_at', frame.at_ms);
    params.set('since', end - 60000);
    params.set('until', end);
    if (category.value) params.set('category', category.value);
    read('items?' + params, render);
  }
  rail.addEventListener('keydown', event => {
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
    if (!narrow.matches && !selected && !results.hidden) rail.firstElementChild?.click();
  }, {signal});
  category.addEventListener('change', load, {signal});
  load();
  category.focus({preventScroll:true});
  return {back, expire};
}
