import {el} from './activity-format.mjs';
import {watchHistory} from './history-status.mjs';
import {readerLink, reviewGroup} from './monitor-reliability.mjs';
import {coverageText, savedGroups, stamp} from './reliability-render.mjs';

export function readHistory(dataset, lifetime) {
  const status = document.getElementById('history-status');
  const target = document.getElementById('history-results');
  const filters = document.getElementById('history-filters');
  const [by,range,clock] = filters.children;
  for (const option of by.options) option.hidden = dataset === 'unmatched' && option.value.startsWith('mcp');
  const previous = [];
  const end = Date.now() + 1;
  let pending, snapshot;

  function filter() {
    previous.length = 0;
    const q = new URLSearchParams({dataset,by:by.value,clock:clock.value});
    if (snapshot) for (const key of ['epoch','as_of','floor']) q.set(key,snapshot.get(key));
    if (range.value === 'all') q.set('range','all');
    else {
      q.set('since', end - 3_600_000);
      q.set('until', end);
    }
    load('/api/activity/reliability?'+q);
  }

  async function load(href) {
    pending?.abort();
    pending = new AbortController();
    const signal = AbortSignal.any([lifetime,pending.signal]);
    function expired() {
      if (signal.aborted) return;
      pending.abort();
      filters.hidden = true;
      target.replaceChildren();
      status.textContent = 'This snapshot expired. Refresh to read the remaining history.';
    }
    status.textContent = 'Reading local history…';
    target.replaceChildren();
    try {
      const r = await fetch(href,{cache:'no-store',signal});
      if (signal.aborted) return;
      if (r.status === 410) {
        if (new URL(href,location.origin).searchParams.has('epoch')) return expired();
        status.textContent = 'History is off. Run tell-tail history preview to review fields and limits before enabling capture.';
        return;
      }
      if (!r.ok) throw Error();
      const data = await r.json();
      if (signal.aborted) return;
      const pin = new URL(data.href, location.origin).searchParams;
      if (pin.get('dataset') !== dataset || !pin.has('floor')
        || pin.get('epoch') !== data.epoch || pin.get('as_of') !== data.as_of
        || snapshot && ['epoch','as_of','floor'].some(k => pin.get(k) !== snapshot.get(k))) throw Error();
      snapshot = pin;
      filters.hidden = false;
      watchHistory(pin,signal,message => {status.textContent = message;},expired);
      const bounds = pin.has('until') ? stamp(+pin.get('since'))+' to '+stamp(+pin.get('until'))+' (exclusive) · ' : '';
      const meta = el('p','context',bounds+'Snapshot ' + data.as_of + ' · ');
      meta.append(readerLink('Source and workspace filters (new tab)',data.href));
      target.append(meta);
      if (!data.rows.length) {
        target.append(el('p','','No retained observations match this selection.'),el('p','context',coverageText(data.coverage)));
        return;
      }
      if (previous.length || data.next_href) {
        const pages = el('div','nearby-filters');
        const prev = el('button','','Previous groups'), next = el('button','','Next groups');
        prev.disabled = !previous.length;
        next.disabled = !data.next_href;
        prev.onclick = () => load(previous.pop());
        next.onclick = () => { previous.push(data.href); load(data.next_href); };
        pages.append(prev, 'Groups ' + (data.offset+1) + '–' + (data.offset+data.rows.length) + ' of ' + data.total, next);
        target.append(pages);
      }
      let group;
      savedGroups(target,data,(focus,row) => {
        group?.abort();
        group = new AbortController();
        reviewGroup(focus,data,row,AbortSignal.any([signal,group.signal]),expired);
      });
    } catch {
      if (signal.aborted) return;
      pending.abort();
      target.replaceChildren();
      status.textContent = 'History unavailable. Refresh to retry.';
    }
  }
  filters.addEventListener('change',filter,{signal:lifetime});
  filter();
}
