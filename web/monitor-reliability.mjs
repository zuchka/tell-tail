import {clientNames, el} from './activity-format.mjs';
import {offerSave} from './incident-export.mjs';
import {coverageText, evidence, metricName, record} from './reliability-render.mjs';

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

export function readerLink(label, href) {
  const a = el('a','',label);
  a.href = '/activity/reliability' + new URL(href, location.origin).search;
  a.target = '_blank';
  a.rel = 'noopener';
  return a;
}

function counts(group, link) {
  const main = el('dl','counts');
  const list = el('dl','counts');
  const rest = new Set(Object.keys(group.metrics));
  function add(label, ...metrics) {
    const value = el('dd');
    for (const key of metrics) {
      const cell = group.metrics[key] ?? group.percentiles[key];
      const display = cell.unit ? cell.value : cell.witness ? cell.witness.ms + ' ms' : 'Unavailable';
      const a = link(display, cell.href);
      a.dataset.metric = key;
      a.setAttribute('aria-label', metricName(key) + ', ' + display);
      if (value.childElementCount) value.append(' / ');
      value.append(a);
      rest.delete(key);
    }
    return [el('dt','',label),value];
  }
  if (group.metrics.uncorrelated?.value) main.append(...add('Uncorrelated observations','uncorrelated'));
  if (group.metrics.calls?.value) {
    main.append(...add('Identified calls','calls'), ...add('Reported failure','reported_failure'));
    for (const [key, label] of [['execution','Execution failed / known'],['tool_result','Tool errors / known'],['timing','Timed / eligible']]) {
      const rate = group.rates[key];
      if (group.metrics[rate.denominator].value) main.append(...add(label,rate.numerator,rate.denominator));
      else main.append(el('dt','',label),el('dd','context',key === 'timing' ? 'No eligible calls' : 'No verdicts'));
    }
    if (group.metrics.timed.value) main.append(...add('p50 / p95','p50','p95'));
    else main.append(el('dt','','p50 / p95'),el('dd','context','No timings'));
  } else if (group.metrics.observations) {
    for (const key of ['observations','failures','ready','groups','recovered']) main.append(...add(metricName(key),key));
  }
  if (group.metrics.undated.value) main.append(...add('Missing source time','undated'));
  const extra = el('details');
  extra.append(el('summary','','Other counts'),list);
  for (const key of rest) list.append(...add(metricName(key),key));
  return [main,extra];
}

// Follow signed pages and their witnesses in place. Keep only URLs for
// retracing steps, not an accumulating copy of a busy collector's records.
function drill(target, pin, lifetime, expired) {
  const selection = new URL(pin.href, location.origin).searchParams;
  let pending, origin;
  const trail = [];
  function link(label, href) {
    const button = el('button','drill',label);
    button.onclick = () => {
      if (!target.contains(button)) {
        origin?.removeAttribute('aria-pressed');
        origin = button;
        origin.setAttribute('aria-pressed','true');
        trail.length = 0;
      }
      if (trail.at(-1) !== href) trail.push(href);
      show(href);
    };
    return button;
  }
  async function show(href) {
    pending?.abort();
    pending = new AbortController();
    const signal = AbortSignal.any([lifetime,pending.signal]);
    const close = el('button','','Return to counts');
    close.onclick = () => {
      pending.abort();
      target.replaceChildren();
      origin.removeAttribute('aria-pressed');
      origin.focus();
    };
    const content = el('div');
    content.setAttribute('role','region');
    content.setAttribute('aria-label','Contributing records');
    content.textContent = 'Reading frozen records…';
    target.replaceChildren(close);
    if (trail.length > 1) {
      const prev = el('button','','Previous evidence');
      prev.onclick = () => { trail.pop(); show(trail.at(-1)); };
      target.append(prev);
    }
    target.append(content);
    close.focus();
    try {
      const url = new URL(href,location.origin);
      const id = url.pathname.match(/^\/api\/activity\/item\/(\d+)$/)?.[1];
      if (url.origin !== location.origin || (!id && url.pathname !== '/api/activity/reliability/evidence')
        || url.searchParams.has('input') || url.searchParams.get('epoch') !== pin.epoch
        || url.searchParams.get('as_of') !== pin.as_of
        || ['dataset','floor'].some(key => url.searchParams.get(key) !== selection.get(key))) throw Error();
      const r = await fetch(url,{signal,cache:'no-store'});
      if (signal.aborted) return;
      if (r.status === 410) return expired();
      if (!r.ok) throw Error();
      const data = await r.json();
      if (signal.aborted) return;
      content.replaceChildren();
      if (id) {
        if (data.id !== id) throw Error();
        record(content,data);
      } else {
        if (data.epoch !== pin.epoch || data.as_of !== pin.as_of) throw Error();
        evidence(content,data,link,{inline:true});
        if (data.next_href) content.append(link('Next page',data.next_href));
      }
    } catch {
      if (!signal.aborted) content.textContent = 'Records unavailable. Select the count to retry.';
    }
  }
  return link;
}

export function reviewGroup(target, data, group, current, expired) {
  const members = el('div','members');
  const link = drill(members,data,current,expired);
  const save = el('div','save-incident');
  const size = group.record_count === 1 ? '1 record' : 'all ' + group.record_count + ' records';
  const bounds = new URL(data.href,location.origin).searchParams;
  const undated = group.metrics.undated.value && bounds.has('since') && bounds.get('clock') === 'source';
  save.append(el('p','','Export covers ' + size + (undated
    ? ' in this group, including records with no source time.'
    : ' in the selected group and time range.')));
  offerSave(save,group,{signal:current,link,expired,narrower(info) {
    info.append(el('p','','Choose a shorter range above or open the full investigation to set exact times.'));
  }});
  target.append(...counts(group,link), link('Highlights and records',group.investigation_href), members,
    el('p','context',coverageText(data.coverage)), save,
    readerLink('Full investigation at this snapshot (new tab)',group.investigation_href));
  return members;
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
    function expired() {
      if (current.aborted) return;
      pending.abort();
      body.textContent = 'This snapshot expired. Go live and select a new observation.';
    }
    body.textContent = 'Reading frozen counts…';
    try {
      const r = await fetch(query(frame,row,note,mark,by.value,range.value), {signal:current,cache:'no-store'});
      if (current.aborted) return;
      if (r.status === 410) return expired();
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
      const client = frame.demo ? 'Demo' : clientNames[d.client] || d.client;
      const title = [d.provider,d.tool,d.server,d.scope && 'Run containing #' + note.id,client].filter(Boolean).join(' · ');
      body.replaceChildren(el('strong','',title),
        el('p','context','First receipt · snapshot ' + data.as_of + '. Select a count for records.'));
      reviewGroup(body,data,group,current,expired).id = 'members';
    } catch {
      if (!current.aborted) body.textContent = 'Reliability unavailable. Reopen to retry.';
    }
  }
  by.onchange = range.onchange = load;
  load();
}
