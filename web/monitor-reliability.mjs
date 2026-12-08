import {el} from './activity-format.mjs';
import {coverageText, metricName} from './reliability-render.mjs';

// Watch places results on the strip. Reliability uses the first receipt
// of a call, which can be earlier. Only widen the range on request.
function query(frame, row, note, mark, by, range) {
  const q = new URLSearchParams({epoch:row.revision, as_of:row.generation, anchor:note.id, by, clock:'receipt'});
  if (!frame.demo) q.set('historical', 'false');
  if (range === 'all') q.set('range','all');
  else {
    const end = range === 'mark' ? Math.floor(frame.at_ms / 1000) * 1000 - (29 - mark) * 2000 : frame.at_ms + 1;
    q.set('since', Math.max(0, end - (range === 'mark' ? 2000 : 60000)));
    q.set('until', end);
  }
  return '/api/activity/reliability?' + q;
}

function choice(label, options) {
  const select = el('select');
  select.setAttribute('aria-label', label);
  for (const [value, title] of options) select.add(new Option(title, value));
  return select;
}

function readerLink(label, href) {
  const a = el('a','',label);
  a.href = '/activity/reliability' + new URL(href, location.origin).search;
  a.target = '_blank';
  a.rel = 'noopener';
  return a;
}

function counts(group) {
  const list = el('dl','counts');
  const rest = new Set(Object.keys(group.metrics));
  function add(label, ...metrics) {
    const value = el('dd');
    for (const key of metrics) {
      const cell = group.metrics[key] ?? group.percentiles[key];
      const display = cell.unit ? cell.value : cell.witness ? cell.witness.ms + ' ms' : 'Unavailable';
      const a = readerLink(display, cell.href);
      a.dataset.metric = key;
      a.setAttribute('aria-label', metricName(key) + ', ' + display + ' (new tab)');
      if (value.childElementCount) value.append(' / ');
      value.append(a);
      rest.delete(key);
    }
    list.append(el('dt','',label), value);
  }
  if (group.metrics.calls) {
    add('Identified calls','calls');
    add('Reported failure','reported_failure');
    for (const [key, label] of [['execution','Execution failed / known'],['tool_result','Tool errors / known'],['timing','Timed / eligible']]) {
      const rate = group.rates[key];
      add(label,rate.numerator,rate.denominator);
    }
    add('p50 / p95','p50','p95');
  } else {
    for (const key of ['observations','failures','ready','groups','recovered']) add(metricName(key),key);
  }
  const main = list.cloneNode(false);
  main.append(...list.children);
  const extra = el('details');
  extra.append(el('summary','','Other counts'),list);
  for (const key of rest) add(metricName(key),key);
  return [main,extra];
}

export function reviewSelection(target, frame, row, note, mark, signal) {
  const server = !!row.measure.Server;
  const by = choice('Reliability group', server
    ? [['mcp','This server'],['mcp_execution','This server run']]
    : [['tool','This tool'],['execution','This execution'],['transport','This transport']]);
  by.options[1].disabled = !note.investigation?.scope;
  const range = choice('Reliability range', [['minute','Frozen 60s'],['all','All retained']]);
  if (mark !== null) range.add(new Option('Selected 2s','mark'),1);
  const controls = el('div','nearby-filters');
  controls.append(by,range);
  const body = el('div');
  target.replaceChildren(controls, body);
  let pending;
  async function load() {
    pending?.abort();
    pending = new AbortController();
    const current = AbortSignal.any([signal,pending.signal]);
    body.textContent = 'Reading frozen counts…';
    try {
      const r = await fetch(query(frame,row,note,mark,by.value,range.value), {signal:current,cache:'no-store'});
      if (current.aborted) return;
      if (r.status === 410) {
        body.textContent = 'This snapshot expired. Go live and select a new observation.';
        return;
      }
      if (!r.ok) throw Error();
      const data = await r.json();
      if (current.aborted) return;
      if (data.epoch !== row.revision || data.as_of !== row.generation) throw Error();
      const [group] = data.rows;
      if (!group) {
        body.textContent = 'No matching first receipt in this range. Choose a wider range or go live to check the source.';
        return;
      }
      const d = group.dimensions;
      const title = [d.provider,d.tool,d.server,d.scope,d.client].filter(Boolean).join(' · ');
      body.replaceChildren(el('strong','',title),
        el('p','context','First receipt · snapshot ' + data.as_of + '. Select a count for records.'),
        ...counts(group), el('p','context',coverageText(data.coverage)),
        readerLink('Full investigation at this snapshot (new tab)',group.investigation_href));
    } catch {
      if (!current.aborted) body.textContent = 'Reliability unavailable. Reopen to retry.';
    }
  }
  by.onchange = range.onchange = load;
  load();
}
