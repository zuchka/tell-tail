// Tell-Tail v2 — Single vanilla ES-module SPA.
// Zero external dependencies, zero innerHTML with dynamic data, true push SSE.

const state = {
  events: [],
  sources: [],
  selectedSeq: null,
  selectedDetail: null,
  sourceFilter: null,
  failedOnly: false,
  allProjects: false,
  serverScoped: true,
  otherProjectEvents: 0,
  searchText: "",
  frozen: false,
  sseConnected: false,
};

const els = {
  livePill: document.getElementById("live-pill"),
  searchInput: document.getElementById("search-input"),
  allProjectsBtn: document.getElementById("all-projects-btn"),
  failedBtn: document.getElementById("failed-btn"),
  freezeBtn: document.getElementById("freeze-btn"),
  themeBtn: document.getElementById("theme-btn"),
  sourceList: document.getElementById("source-list"),
  eventList: document.getElementById("event-list"),
  streamCount: document.getElementById("stream-count"),
  inspectTitle: document.getElementById("inspect-title"),
  inspectBody: document.getElementById("inspect-body"),
  copyBtn: document.getElementById("copy-btn"),
};

function srcKindClass(kind) {
  switch (kind) {
    case "agent": return "src-agent";
    case "mcp": return "src-mcp";
    case "log": return "src-log";
    case "process": return "src-process";
    default: return "";
  }
}

function initTheme() {
  let saved = null;
  try {
    saved = localStorage.getItem("tt-theme");
  } catch {}
  if (saved === "light" || saved === "dark") {
    document.documentElement.dataset.theme = saved;
    return true;
  }
  const prefersLight = Boolean(window.matchMedia?.("(prefers-color-scheme: light)")?.matches);
  document.documentElement.dataset.theme = prefersLight ? "light" : "dark";
  return false;
}

function hms(tsMs) {
  const d = new Date(tsMs);
  return d.toTimeString().slice(0, 8);
}

function badgeFor(v) {
  switch (v) {
    case "ok": return "✓";
    case "failed": return "✗";
    case "denied": return "⊘";
    case "cancelled": return "◌";
    case "running": return "●";
    case "warn": return "!";
    default: return "·";
  }
}

async function fetchJson(url) {
  const res = await fetch(url, { credentials: "same-origin" });
  if (!res.ok) throw new Error(`HTTP ${res.status}`);
  return res.json();
}

let loadGen = 0;

async function loadAll() {
  const gen = ++loadGen;
  const params = new URLSearchParams({ limit: "300" });
  if (state.sourceFilter) params.set("source", state.sourceFilter);
  if (state.failedOnly) params.set("failed", "true");
  if (state.allProjects) params.set("all_projects", "true");
  if (state.searchText.trim()) params.set("text", state.searchText.trim());

  const srcUrl = state.allProjects ? "/api/sources?all_projects=true" : "/api/sources";
  const [queryRes, sources] = await Promise.all([
    fetchJson(`/api/query?${params}`),
    fetchJson(srcUrl),
  ]);
  if (gen !== loadGen) return;

  state.events = queryRes.events || [];
  state.sources = sources || [];
  state.otherProjectEvents = 0;
  if (state.events.length === 0 && !state.allProjects && state.serverScoped) {
    try {
      const h = await fetchJson("/api/health");
      if (gen !== loadGen) return;
      state.otherProjectEvents = h.total_events || 0;
    } catch {}
  }
  renderSources();
  renderEvents();

  if (state.selectedSeq == null && state.events.length > 0) {
    await selectEvent(state.events[0].seq);
  }
}

function updateLivePill() {
  if (state.frozen) {
    els.livePill.textContent = "⏸ FROZEN";
    els.livePill.className = "pill frozen";
  } else if (state.sseConnected) {
    els.livePill.textContent = "● LIVE";
    els.livePill.className = "pill live";
  } else {
    els.livePill.textContent = "⚠ RECONNECTING";
    els.livePill.className = "pill reconnecting";
  }
}

function selectRelative(delta) {
  if (state.events.length === 0) return;
  const idx = state.events.findIndex((e) => e.seq === state.selectedSeq);
  const nextIdx = idx < 0
    ? 0
    : Math.max(0, Math.min(state.events.length - 1, idx + delta));
  const nextEv = state.events[nextIdx];
  if (nextEv) {
    selectEvent(nextEv.seq, true);
  }
}

let detailGen = 0;
async function selectEvent(seq, focusRow = false) {
  state.selectedSeq = seq;
  const gen = ++detailGen;
  renderEvents(focusRow);
  try {
    const detail = await fetchJson(`/api/event/${encodeURIComponent(seq)}`);
    if (gen !== detailGen) return;
    state.selectedDetail = detail;
    renderInspector();
  } catch (err) {
    if (gen !== detailGen) return;
    els.inspectBody.replaceChildren(el("p", "muted", `Could not load #${seq}: ${err.message}`));
  }
}

function el(tag, className, text) {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text != null) node.textContent = text;
  return node;
}

function makeInteractiveRow(node, pressed, onActivate) {
  node.tabIndex = 0;
  node.setAttribute("role", "button");
  node.setAttribute("aria-pressed", String(Boolean(pressed)));
  node.addEventListener("click", onActivate);
  node.addEventListener("keydown", (e) => {
    if (e.key === "Enter" || e.key === " ") {
      e.preventDefault();
      onActivate();
    }
  });
}

function renderSources() {
  const nodes = [];
  const totalAcrossSources = state.sources.reduce((acc, s) => acc + (s.total_events || 0), 0);
  const allActive = state.sourceFilter == null;
  const allItem = el("li", `source-item${allActive ? " active" : ""}`);
  allItem.append(el("span", "", "All sources"), el("span", "muted", String(totalAcrossSources)));
  makeInteractiveRow(allItem, allActive, () => {
    state.sourceFilter = null;
    loadAll();
  });
  nodes.push(allItem);

  for (const s of state.sources) {
    const active = state.sourceFilter === s.source_name;
    const item = el("li", `source-item${active ? " active" : ""}`);
    const label = el("span", "source-label");
    const kindCls = srcKindClass(s.source_kind);
    if (kindCls) {
      label.append(el("span", `src-dot ${kindCls}`));
    }
    label.append(el("span", "", s.source_name));
    const count = s.failed_events > 0
      ? el("span", "count-err", `${s.failed_events}! / ${s.total_events}`)
      : el("span", "muted", String(s.total_events));
    item.append(label, count);
    makeInteractiveRow(item, active, () => {
      state.sourceFilter = state.sourceFilter === s.source_name ? null : s.source_name;
      loadAll();
    });
    nodes.push(item);
  }
  els.sourceList.replaceChildren(...nodes);
}

function renderEvents(focusSelected = false) {
  const keepRowFocus = focusSelected || els.eventList.contains(document.activeElement);
  els.streamCount.textContent = `${state.events.length} events`;
  if (state.events.length === 0) {
    const empty = el("li", "event-row");
    const msg = !state.allProjects && state.serverScoped && state.otherProjectEvents > 0
      ? `0 events in this directory — ${state.otherProjectEvents} recent event(s) in other directories. Click "All projects" above.`
      : "Waiting for events…";
    empty.append(el("span", "muted", "·"), el("span", "muted", ""), el("span", "muted", ""), el("span", "muted", msg), el("span", "muted", ""));
    els.eventList.replaceChildren(empty);
    return;
  }
  let selectedEl = null;
  const rows = state.events.map((ev) => {
    const selected = ev.seq === state.selectedSeq;
    const li = el("li", `event-row${selected ? " selected" : ""}`);
    li.dataset.seq = String(ev.seq);
    const dur = ev.duration_ms != null ? `${ev.duration_ms}ms` : "";
    const exit = ev.exit_code != null && ev.exit_code !== 0 ? `exit=${ev.exit_code}` : dur;
    const srcCls = srcKindClass(ev.source_kind);
    li.append(
      el("span", `v-${ev.verdict}`, badgeFor(ev.verdict)),
      el("span", "muted", hms(ev.ts_ms)),
      el("span", srcCls ? `src-tag ${srcCls}` : "src-tag", ev.source_name),
      el("span", "summary", ev.summary),
      el("span", ev.exit_code ? "v-failed" : "muted", exit),
    );
    makeInteractiveRow(li, selected, () => selectEvent(ev.seq));
    if (selected) selectedEl = li;
    return li;
  });
  els.eventList.replaceChildren(...rows);
  if (keepRowFocus && selectedEl) {
    selectedEl.focus({ preventScroll: !focusSelected });
  }
}

let renderQueued = false;
function scheduleRender() {
  if (renderQueued) return;
  renderQueued = true;
  requestAnimationFrame(() => {
    renderQueued = false;
    renderEvents();
  });
}

function upsertEventSorted(ev) {
  const idx = state.events.findIndex((x) => x.seq === ev.seq);
  if (idx >= 0) {
    // Re-insert in sorted order because completed tool calls update `ts_ms`.
    state.events.splice(idx, 1);
  }
  // Keep ordering identical to `/api/query` (`ts_ms DESC, seq DESC`).
  let pos = 0;
  while (
    pos < state.events.length &&
    (state.events[pos].ts_ms > ev.ts_ms ||
      (state.events[pos].ts_ms === ev.ts_ms && state.events[pos].seq > ev.seq))
  ) {
    pos++;
  }
  state.events.splice(pos, 0, ev);
  if (state.events.length > 500) state.events.pop();
}

function renderCodeBlock(blob) {
  const pre = el("pre", "code-block");
  const lines = blob.content.split("\n");
  for (let i = 0; i < lines.length; i++) {
    const line = lines[i];
    let cls = "";
    if (blob.kind === "diff") {
      if (line.startsWith("+") && !line.startsWith("+++")) cls = "diff-add";
      else if (line.startsWith("-") && !line.startsWith("---")) cls = "diff-del";
      else if (line.startsWith("@@") || line.startsWith("***") || line.startsWith("---") || line.startsWith("+++")) cls = "diff-hunk";
    } else if (blob.kind === "stacktrace" || blob.kind === "output") {
      const t = line.trimStart();
      if (t.startsWith("Caused by:") || t.startsWith("FAILED") || t.startsWith("Error:") || t.includes("panicked at")) {
        cls = "err-line";
      }
    }
    if (cls) {
      pre.append(el("span", cls, line));
    } else {
      pre.append(el("span", "code-line", line));
    }
  }
  return pre;
}

function renderInspector() {
  const d = state.selectedDetail;
  if (!d) {
    els.copyBtn.hidden = true;
    return;
  }
  const ev = d.event;
  els.copyBtn.hidden = false;
  els.inspectTitle.textContent = `#${ev.seq} · ${ev.source_name}${ev.tool_name ? ` · ${ev.tool_name}` : ""}`;

  const frag = document.createDocumentFragment();
  const title = el("div", "");
  title.append(
    el("strong", `v-${ev.verdict}`, `[${ev.verdict.toUpperCase()}] `),
    el("strong", "", ev.summary),
  );
  frag.append(title);

  const meta = el("div", "meta-grid");
  meta.append(el("span", "", `time: ${hms(ev.ts_ms)}`));
  if (ev.host_status) meta.append(el("span", "", `host: ${ev.host_status}`));
  if (ev.exit_code != null) meta.append(el("span", ev.exit_code !== 0 ? "v-failed" : "", `exit: ${ev.exit_code}`));
  if (ev.duration_ms != null) meta.append(el("span", "", `duration: ${ev.duration_ms} ms`));
  if (ev.call_id) meta.append(el("span", "", `call: ${ev.call_id}`));
  frag.append(meta);

  if (d.input) {
    frag.append(el("div", "section-label", `Input (${d.input.kind}${d.input.truncated ? ", truncated" : ""})`));
    frag.append(renderCodeBlock(d.input));
  }
  if (d.output) {
    frag.append(el("div", "section-label", `Output (${d.output.kind}${d.output.truncated ? ", truncated" : ""})`));
    frag.append(renderCodeBlock(d.output));
  }
  els.inspectBody.replaceChildren(frag);
}

let sourcesTimer = null;
function scheduleSourcesRefresh() {
  if (sourcesTimer) return;
  sourcesTimer = setTimeout(() => {
    sourcesTimer = null;
    const srcUrl = state.allProjects ? "/api/sources?all_projects=true" : "/api/sources";
    fetchJson(srcUrl).then((s) => {
      state.sources = s;
      renderSources();
    }).catch(() => {});
  }, 500);
}

let searchReloadTimer = null;
function scheduleSearchReload() {
  if (searchReloadTimer) return;
  searchReloadTimer = setTimeout(() => {
    searchReloadTimer = null;
    loadAll().catch(() => {});
  }, 400);
}

let detailRefreshTimer = null;
function scheduleSelectedDetailRefresh(seq) {
  if (detailRefreshTimer) return;
  detailRefreshTimer = setTimeout(() => {
    detailRefreshTimer = null;
    if (state.selectedSeq === seq) {
      selectEvent(seq);
    }
  }, 250);
}

let activeEventSource = null;
function connectSse() {
  if (activeEventSource) {
    activeEventSource.close();
  }
  const url = state.allProjects ? "/api/events?all_projects=true" : "/api/events";
  state.sseConnected = false;
  updateLivePill();
  const es = new EventSource(url);
  activeEventSource = es;
  es.onopen = () => {
    if (activeEventSource !== es) return;
    state.sseConnected = true;
    updateLivePill();
  };
  es.onerror = () => {
    if (activeEventSource !== es) return;
    state.sseConnected = false;
    updateLivePill();
  };
  es.addEventListener("event", (msg) => {
    if (activeEventSource === es && !state.sseConnected) {
      state.sseConnected = true;
      updateLivePill();
    }
    if (state.frozen) return;
    const ev = JSON.parse(msg.data);
    if (state.sourceFilter && ev.source_name !== state.sourceFilter) return;
    if (state.failedOnly && ev.verdict !== "failed" && ev.verdict !== "denied") return;
    if (state.searchText.trim()) {
      scheduleSearchReload();
      return;
    }
    upsertEventSorted(ev);
    scheduleRender();
    if (ev.seq === state.selectedSeq) {
      scheduleSelectedDetailRefresh(ev.seq);
    }
    scheduleSourcesRefresh();
  });
  es.addEventListener("resync", () => {
    if (!state.frozen) loadAll();
  });
}

// Controls
let searchTimer;
els.searchInput.addEventListener("input", () => {
  clearTimeout(searchTimer);
  searchTimer = setTimeout(() => {
    state.searchText = els.searchInput.value;
    loadAll();
  }, 150);
});

els.allProjectsBtn.addEventListener("click", () => {
  if (!state.serverScoped) return;
  state.allProjects = !state.allProjects;
  els.allProjectsBtn.classList.toggle("active", state.allProjects);
  loadAll();
  connectSse();
});

els.failedBtn.addEventListener("click", () => {
  state.failedOnly = !state.failedOnly;
  els.failedBtn.classList.toggle("active", state.failedOnly);
  loadAll();
});

els.freezeBtn.addEventListener("click", () => {
  state.frozen = !state.frozen;
  els.freezeBtn.textContent = state.frozen ? "Go live" : "Freeze";
  els.freezeBtn.classList.toggle("active", state.frozen);
  updateLivePill();
  if (!state.frozen) loadAll();
});

els.themeBtn.addEventListener("click", () => {
  const cur = document.documentElement.dataset.theme;
  const next = cur === "light" ? "dark" : "light";
  document.documentElement.dataset.theme = next;
  try {
    localStorage.setItem("tt-theme", next);
  } catch {}
});

els.copyBtn.addEventListener("click", async () => {
  const d = state.selectedDetail;
  if (!d) return;
  const ev = d.event;
  let md = `### [${ev.verdict.toUpperCase()}] ${ev.source_name} — ${ev.tool_name || ev.event_kind}\n`;
  md += `- Summary: ${ev.summary}\n`;
  if (ev.exit_code != null) md += `- Exit code: ${ev.exit_code}\n`;
  if (ev.duration_ms != null) md += `- Duration: ${ev.duration_ms} ms\n`;
  if (d.input) md += `\n\`\`\`\n${d.input.content}\n\`\`\`\n`;
  if (d.output) md += `\n\`\`\`\n${d.output.content}\n\`\`\`\n`;
  try {
    await navigator.clipboard.writeText(md);
    els.copyBtn.textContent = "Copied!";
    setTimeout(() => { els.copyBtn.textContent = "Copy scrubbed report"; }, 1800);
  } catch {
    els.copyBtn.textContent = "Copy failed";
    setTimeout(() => { els.copyBtn.textContent = "Copy scrubbed report"; }, 1800);
  }
});

document.addEventListener("keydown", (e) => {
  if (e.metaKey || e.ctrlKey || e.altKey) return;
  const tag = document.activeElement?.tagName;
  if (tag === "INPUT" || tag === "TEXTAREA") {
    if (e.key === "Escape") {
      document.activeElement.blur();
    }
    return;
  }
  if (e.key === "/") {
    e.preventDefault();
    els.searchInput.focus();
  } else if (e.key === "j" || e.key === "ArrowDown") {
    e.preventDefault();
    selectRelative(1);
  } else if (e.key === "k" || e.key === "ArrowUp") {
    e.preventDefault();
    selectRelative(-1);
  } else if (e.key === "f") {
    e.preventDefault();
    els.failedBtn.click();
  }
});

async function init() {
  const hasSavedTheme = initTheme();
  try {
    const h = await fetchJson("/api/health");
    if (!hasSavedTheme && (h.default_theme === "light" || h.default_theme === "dark")) {
      document.documentElement.dataset.theme = h.default_theme;
    }
    if (h.scoped === false) {
      state.serverScoped = false;
      state.allProjects = true;
      els.allProjectsBtn.hidden = true;
    }
  } catch {}
  connectSse();
  await loadAll();
}

init();
