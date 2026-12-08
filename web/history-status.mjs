// Poll metadata only. A new commit must never replace a frozen selection.
export function watchHistory(pin, signal, report, expired) {
  let timer, active;
  function stop() {
    clearTimeout(timer);
    active?.abort();
  }
  async function poll() {
    stop();
    if (document.hidden || signal.aborted) return;
    const request = active = new AbortController();
    try {
      const r = await fetch('/api/activity/history',{cache:'no-store',signal:request.signal});
      if (!r.ok) throw Error();
      const s = await r.json();
      if (request.signal.aborted) return;
      if (s.generation !== pin.get('epoch') || s.floor !== pin.get('floor')) return expired();
      const capture = s.enabled ? 'Capture enabled' : 'Capture disabled';
      const newer = BigInt(s.watermark) > BigInt(pin.get('as_of'));
      report(capture + ' · ' + s.days + (s.days === 1 ? ' day' : ' days') + ' · ' + s.mib + ' MiB · ' +
        (newer ? 'New committed evidence available.' : 'Showing committed evidence.'));
    } catch {
      if (request.signal.aborted) return;
      report('Saved history status temporarily unavailable.');
    }
    timer = setTimeout(poll,1800);
  }
  signal.addEventListener('abort',stop,{once:true});
  document.addEventListener('visibilitychange',poll,{signal});
  window.addEventListener('pagehide',stop,{signal});
  window.addEventListener('pageshow',e => { if (e.persisted) poll(); },{signal});
  poll();
}
