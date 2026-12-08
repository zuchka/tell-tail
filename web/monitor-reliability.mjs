import {clientNames, el} from './activity-format.mjs';
import {frozenReader} from './frozen-read.mjs';
import {offerSave} from './incident-export.mjs';
import {coverageText, evidence, hasCount, metricLink, metricName, rateLabels, ratio, record} from './reliability-render.mjs';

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
  return q;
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
      if (value.childElementCount) value.append(' / ');
      value.append(metricLink(group,key,link));
      rest.delete(key);
    }
    return [el('dt','',label),value];
  }
  if (hasCount(group.metrics.uncorrelated)) main.append(...add('Uncorrelated observations','uncorrelated'));
  if (hasCount(group.metrics.calls)) {
    main.append(...add('Identified calls','calls'), ...add('Reported failure','reported_failure'));
    for (const [key,label] of Object.entries(rateLabels)) {
      const {numerator,denominator,unavailable} = ratio(group,key);
      if (unavailable) main.append(el('dt','',label),el('dd','context',unavailable));
      else main.append(...add(label,numerator,denominator));
    }
    if (hasCount(group.metrics.timed)) main.append(...add('p50 / p95','p50','p95'));
    else main.append(el('dt','','p50 / p95'),el('dd','context','No timings'));
  } else if (group.metrics.observations) {
    for (const key of ['observations','failures','ready','groups','recovered']) main.append(...add(metricName(key),key));
  }
  if (hasCount(group.metrics.undated)) main.append(...add('Missing source time','undated'));
  const extra = el('details');
  extra.append(el('summary','','Other counts'),list);
  for (const key of rest) list.append(...add(metricName(key),key));
  return [main,extra];
}

// Follow signed pages and their witnesses in place. Keep only URLs for
// retracing steps, not an accumulating copy of a busy collector's records.
function drill(target, pin, lifetime, expired) {
  const selection = new URL(pin.href, location.origin).searchParams;
  let content, origin;
  function failed() {
    content.textContent = 'Records unavailable. Select the count to retry.';
  }
  const reader = frozenReader(lifetime, expired, failed);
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
  function show(href) {
    reader.cancel();
    const close = el('button','','Return to counts');
    close.onclick = () => {
      reader.cancel();
      target.replaceChildren();
      origin.removeAttribute('aria-pressed');
      origin.focus();
    };
    content = el('div');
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
    let url;
    try { url = new URL(href,location.origin); } catch { return failed(); }
    const id = url.pathname.match(/^\/api\/activity\/item\/(\d+)$/)?.[1];
    if (url.origin !== location.origin || (!id && url.pathname !== '/api/activity/reliability/evidence')
      || url.searchParams.has('input') || url.searchParams.get('epoch') !== pin.epoch
      || url.searchParams.get('as_of') !== pin.as_of
      || ['dataset','floor'].some(key => url.searchParams.get(key) !== selection.get(key))) return failed();
    reader.read(url, data => {
      content.replaceChildren();
      if (id) {
        if (data.id !== id) throw Error();
        record(content,data);
      } else {
        if (data.epoch !== pin.epoch || data.as_of !== pin.as_of) throw Error();
        evidence(content,data,link,{inline:true});
        if (data.next_href) content.append(link('Next page',data.next_href));
      }
    });
  }
  return link;
}

export function reviewGroup(target, data, group, current, expired) {
  const members = el('div','members');
  const link = drill(members,data,current,expired);
  const save = el('div','save-incident');
  const size = String(group.record_count) === '1' ? '1 record' : 'all ' + group.record_count + ' records';
  const bounds = new URL(data.href,location.origin).searchParams;
  const undated = hasCount(group.metrics.undated) && bounds.has('since') && bounds.get('clock') === 'source';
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
  function expired() {
    reader.cancel();
    body.textContent = 'This snapshot expired. Go live and select a new observation.';
  }
  const reader = frozenReader(signal, expired, () => {
    body.textContent = 'Reliability unavailable. Reopen to retry.';
  });
  function load() {
    body.textContent = 'Reading frozen counts…';
    const q = query(frame,row,note,mark,by.value,range.value);
    reader.read('/api/activity/reliability?' + q, (data,current) => {
      if (data.epoch !== row.revision || data.as_of !== row.generation) throw Error();
      const call = note.investigation;
      const late = call?.kind === 'tool' && q.has('since') && call.first_ms < Number(q.get('since'))
        && call.result_ms >= Number(q.get('since')) && call.result_ms < Number(q.get('until'));
      const timing = late ? 'The result arrived in this interval. Its first receipt was earlier, so these counts exclude this call. ' : '';
      const [group] = data.rows;
      if (!group) {
        body.textContent = (timing || 'No matching first receipt in this range. ') + 'Choose a wider range or go live to check the source.';
        return;
      }
      const d = group.dimensions;
      const client = frame.demo ? 'Demo' : clientNames[d.client] || d.client;
      const title = [d.provider,d.tool,d.server,d.scope && 'Run containing #' + note.id,client].filter(Boolean).join(' · ');
      body.replaceChildren(el('strong','',title),
        el('p','context',timing + 'First receipt · snapshot ' + data.as_of + '. Select a count for records.'));
      reviewGroup(body,data,group,current,expired).id = 'members';
    });
  }
  by.onchange = range.onchange = load;
  load();
}
