// One outstanding read per mounted selection. The URL already contains the
// caller's filters and snapshot. Only unfinished reads resume on tab reveal.
export function frozenReader(lifetime, expired, failed) {
  let active, pending;
  function cancel() {
    pending = null;
    active?.abort();
  }
  async function read(href, render) {
    if (lifetime.aborted) return;
    cancel();
    pending = () => read(href, render);
    if (document.hidden) return;
    const request = active = new AbortController();
    const {signal} = request;
    try {
      const response = await fetch(href, {cache:'no-store', signal});
      if (signal.aborted) return;
      if (response.status === 410) return expired(href);
      if (!response.ok) throw new Error('Could not read snapshot (HTTP ' + response.status + ').');
      const data = await response.json();
      if (signal.aborted) return;
      pending = null;
      // Children such as record lists and export previews live only until
      // the selection changes, even after this request has completed.
      render(data, signal);
    } catch (error) {
      if (!signal.aborted) failed(error);
    } finally {
      if (active === request && !signal.aborted) pending = null;
    }
  }
  lifetime.addEventListener('abort', cancel, {once:true});
  document.addEventListener('visibilitychange', () => {
    if (document.hidden) {
      if (pending) active?.abort();
    } else pending?.();
  }, {signal:lifetime});
  return {read, cancel};
}
