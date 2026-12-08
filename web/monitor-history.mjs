import {el} from './activity-format.mjs';
import {watchHistory} from './history-status.mjs';
import {readerLink, reviewGroup} from './monitor-reliability.mjs';
import {coverageText, savedGroups} from './reliability-render.mjs';

export function readHistory(dataset, lifetime) {
  const status = document.getElementById('history-status');
  const target = document.getElementById('history-results');
  const previous = [];
  let pending;

  async function load(href) {
    pending?.abort();
    pending = new AbortController();
    const signal = AbortSignal.any([lifetime,pending.signal]);
    function expired() {
      if (signal.aborted) return;
      pending.abort();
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
        || pin.get('epoch') !== data.epoch || pin.get('as_of') !== data.as_of) throw Error();
      watchHistory(pin,signal,message => {status.textContent = message;},expired);
      const meta = el('p','context','All retained · Source time · Snapshot ' + data.as_of + ' · ');
      meta.append(readerLink('Filters and bookmark (new tab)',data.href));
      target.append(meta);
      if (!data.rows.length) {
        target.append(el('p','','No retained tool groups in this selection.'),el('p','context',coverageText(data.coverage)));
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
  load('/api/activity/reliability?dataset='+dataset+'&range=all');
}
