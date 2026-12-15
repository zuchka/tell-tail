// Tell-Tail 0.8.0 — Interactive Flight Recorder Workbench, Scrubber Proof Lab, and CLI Playbook.
// Zero external dependencies, safe DOM construction only (zero innerHTML on dynamic data).

const rootEl = document.documentElement;
const themeBtn = document.getElementById("theme-toggle");

function currentTheme() {
  if (rootEl.dataset.theme === "light" || rootEl.dataset.theme === "dark") return rootEl.dataset.theme;
  return matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light";
}
function syncThemeLabel() {
  if (!themeBtn) return;
  const dark = currentTheme() === "dark";
  themeBtn.textContent = dark ? "☀ Light" : "☾ Dark";
  themeBtn.setAttribute("aria-pressed", String(dark));
}
try {
  const saved = localStorage.getItem("tt-theme");
  if (saved === "light" || saved === "dark") rootEl.dataset.theme = saved;
} catch {}
syncThemeLabel();
if (themeBtn) {
  themeBtn.hidden = false;
  themeBtn.addEventListener("click", () => {
    const next = currentTheme() === "dark" ? "light" : "dark";
    rootEl.dataset.theme = next;
    try { localStorage.setItem("tt-theme", next); } catch {}
    syncThemeLabel();
  });
}

// Clipboard helper with fallback selection
async function copyText(text, sourceEl, btn, idleLabel, statusEl, successMsg) {
  try {
    await navigator.clipboard.writeText(text);
    btn.textContent = "Copied";
    if (statusEl && successMsg) statusEl.textContent = successMsg;
  } catch {
    if (sourceEl) {
      const range = document.createRange();
      range.selectNodeContents(sourceEl);
      const sel = window.getSelection();
      sel.removeAllRanges();
      sel.addRange(range);
    }
    btn.textContent = "Selected";
    if (statusEl) statusEl.textContent = "Text selected. Use your device’s Copy command.";
  }
  setTimeout(() => { btn.textContent = idleLabel; }, 2600);
}

// 1. Hero Multi-Method Install Bar
const installCard = document.getElementById("install");
const installUrl = installCard?.dataset.installer || "https://tell-tail.dev/install.sh";
const installMethods = {
  curl: {
    cmd: `curl -fsSL ${installUrl} | bash\n~/.local/bin/tt .`,
    note: "macOS 14+ (Apple Silicon) · Linux x86_64/ARM64 · SHA-256 verified",
  },
  brew: {
    cmd: "brew install zuchka/tell-tail/tell-tail\ntt .",
    note: "Installs the single tt binary via zuchka/homebrew-tell-tail",
  },
  cargo: {
    cmd: "cargo install tell-tail --locked\ntt .",
    note: "Rust 1.89+ · add --no-default-features for headless TUI/CLI only",
  },
  demo: {
    cmd: "tt demo --web --open",
    note: "Zero disk writes (:memory:) · synthetic Codex, Claude, Antigravity, Cursor & MCP",
  },
};

const heroCmdEl = document.getElementById("install-code");
const heroNoteEl = document.getElementById("install-status");
const heroCopyBtn = document.getElementById("hero-copy-btn");
const installPanel = document.getElementById("install-panel");
const installTabs = [...document.querySelectorAll("[data-install]")];
let curInstall = "curl";

installTabs.forEach((tab, idx) => {
  tab.addEventListener("click", () => {
    curInstall = tab.dataset.install;
    installTabs.forEach((t) => t.setAttribute("aria-selected", String(t === tab)));
    if (installPanel && tab.id) installPanel.setAttribute("aria-labelledby", tab.id);
    heroCmdEl.textContent = installMethods[curInstall].cmd;
    heroNoteEl.textContent = installMethods[curInstall].note;
  });
  tab.addEventListener("keydown", (e) => {
    const map = { ArrowLeft: idx - 1, ArrowRight: idx + 1, Home: 0, End: installTabs.length - 1 };
    if (map[e.key] === undefined) return;
    e.preventDefault();
    const target = installTabs[(map[e.key] + installTabs.length) % installTabs.length];
    target.focus();
    target.click();
  });
});

if (heroCopyBtn && heroCmdEl) {
  heroCopyBtn.hidden = false;
  heroCopyBtn.addEventListener("click", () =>
    copyText(
      heroCmdEl.textContent,
      heroCmdEl,
      heroCopyBtn,
      "Copy",
      heroNoteEl,
      "Copied. Paste in a terminal in your project directory.",
    ),
  );
}

const closingCopy = document.getElementById("closing-copy-cta");
if (closingCopy) {
  closingCopy.addEventListener("click", (e) => {
    e.preventDefault();
    copyText(installMethods.curl.cmd, heroCmdEl, closingCopy, "Copy install command");
  });
}

// 2. Interactive Flight Recorder Workbench (real tt demo dataset)
const initialEvents = [
  {
    seq: 9, time: "10:42:43", source: "cursor", kind: "agent", tool: "edit_file",
    verdict: "denied", host: "denied", exit: null, dur: null, call: "tool_cur_1",
    summary: "edit_file: .env (denied)",
    input: { kind: "diff", content: "--- a/.env\n+++ b/.env\n@@ -1,1 +1,1 @@\n-DEBUG=false\n+DEBUG=true" },
    output: { kind: "output", content: "Editing this file is blocked by globalIgnore" },
  },
  {
    seq: 8, time: "10:42:40", source: "antigravity", kind: "agent", tool: "edit_file",
    verdict: "ok", host: "completed", exit: null, dur: 140, call: "ag:1:0",
    summary: "edit_file: checkout.rs",
    input: { kind: "diff", content: "--- a/src/checkout.rs\n+++ b/src/checkout.rs\n@@ edit @@\n-max_retries: 1,\n+max_retries: 3," },
    output: { kind: "output", content: "Made 1 replacement in src/checkout.rs." },
  },
  {
    seq: 7, time: "10:42:37", source: "claude-desktop", kind: "agent", tool: "Bash",
    verdict: "ok", host: "completed", exit: 0, dur: 412, call: "toolu_desk_1",
    summary: "Bash: cargo test --lib",
    input: { kind: "command", content: "cargo test --lib" },
    output: { kind: "output", content: "test result: ok. 63 passed; 0 failed" },
  },
  {
    seq: 6, time: "10:42:34", source: "claude-code", kind: "agent", tool: "Edit",
    verdict: "ok", host: "completed", exit: 0, dur: 22, call: "toolu_99",
    summary: "Edit: payments.ts (subagent)",
    input: { kind: "diff", content: "--- a/srv/payments.ts\n+++ b/srv/payments.ts\n@@ edit @@\n-retryCount: 0,\n+retryCount: 2," },
    output: { kind: "output", content: "File updated successfully." },
  },
  {
    seq: 5, time: "10:42:25", source: "github", kind: "mcp", tool: "github.create_pull_request",
    verdict: "failed", host: "completed", exit: null, dur: 318, call: "rpc:n:4",
    summary: "github.create_pull_request — tool error (318ms)",
    input: { kind: "json", content: '{\n  "repo": "zuchka/tell-tail",\n  "branch": "fix/checkout-timeout",\n  "token": "[REDACTED:github_token]"\n}' },
    output: { kind: "output", content: "Error: 403 Resource not accessible by integration (missing pull_requests:write scope)" },
  },
  {
    seq: 4, time: "10:42:17", source: "api.log", kind: "log", tool: null,
    verdict: "failed", host: null, exit: null, dur: null, call: null,
    summary: "ERROR POST /checkout HTTP 504 upstream timeout",
    input: null,
    output: { kind: "stacktrace", content: "ERROR POST /checkout HTTP 504 upstream timeout\n    at PaymentClient.charge (/srv/payments.ts:112:15)\n    at handleCheckout (/srv/routes.ts:44:21)\nCaused by: ETIMEDOUT 10.0.4.12:443" },
  },
  {
    seq: 3, time: "10:42:16", source: "codex", kind: "agent", tool: "exec_command",
    verdict: "failed", host: "completed", exit: 101, dur: 1420, call: "call_test_2",
    summary: "exec_command: cargo test checkout_timeout (exit 101)",
    input: { kind: "command", content: "RUST_LOG=debug\nOPENAI_API_KEY=[REDACTED:openai_key]\ncargo test checkout_timeout -- --nocapture" },
    output: { kind: "output", content: "running 1 test\ntest checkout_timeout ... FAILED\n\nthread 'checkout_timeout' panicked at src/checkout.rs:88:9:\nassertion `left == right` failed\n  left: 504\n right: 200" },
  },
  {
    seq: 2, time: "10:42:08", source: "codex", kind: "agent", tool: "apply_patch",
    verdict: "ok", host: "completed", exit: 0, dur: 38, call: "call_apply_1",
    summary: "apply_patch: src/checkout.rs",
    input: { kind: "diff", content: "*** Begin Patch\n*** Update File: src/checkout.rs\n@@ -41,3 +41,3 @@\n-let timeout = Duration::from_secs(1);\n+let timeout = Duration::from_secs(5);\n*** End Patch" },
    output: { kind: "output", content: "Success. Updated 1 file." },
  },
  {
    seq: 1, time: "10:42:00", source: "api.log", kind: "log", tool: null,
    verdict: "ok", host: null, exit: null, dur: null, call: null,
    summary: "INFO listening on 127.0.0.1:8080",
    input: null,
    output: null,
  },
];

const simulatedPool = [
  {
    source: "codex", kind: "agent", tool: "exec_command", verdict: "ok", host: "completed", exit: 0, dur: 890,
    summary: "exec_command: cargo test checkout_timeout (recovered)",
    input: { kind: "command", content: "cargo test checkout_timeout -- --nocapture" },
    output: { kind: "output", content: "running 1 test\ntest checkout_timeout ... ok\n\ntest result: ok. 1 passed; 0 failed" },
  },
  {
    source: "github", kind: "mcp", tool: "github.get_pull_request", verdict: "failed", host: "completed", exit: null, dur: 512,
    summary: "github.get_pull_request — rate limited (512ms)",
    input: { kind: "json", content: '{\n  "repo": "zuchka/tell-tail",\n  "pull_number": 42,\n  "authorization": "Bearer [REDACTED:auth_header]"\n}' },
    output: { kind: "output", content: "Error: HTTP 429 Secondary rate limit exceeded" },
  },
  {
    source: "antigravity", kind: "agent", tool: "run_command", verdict: "failed", host: "completed", exit: 2, dur: 640,
    summary: "run_command: npm run check:links (exit 2)",
    input: { kind: "command", content: "DATABASE_URL=postgres://dev:[REDACTED:url_password]@127.0.0.1:5432/app\nnpm run check:links" },
    output: { kind: "output", content: "FAILED: broken anchor /docs/sources/#old-picker (HTTP 404)" },
  },
];

const wb = {
  events: [...initialEvents],
  queued: [],
  selectedSeq: 3,
  sourceFilter: null,
  failedOnly: false,
  search: "",
  frozen: false,
  surface: "web",
  nextSeq: 10,
  simIdx: 0,
};

function mk(tag, cls, text) {
  const n = document.createElement(tag);
  if (cls) n.className = cls;
  if (text != null) n.textContent = text;
  return n;
}
function badgeFor(v) {
  return ({ ok: "✓", failed: "✗", denied: "⊘", warn: "!", running: "●" })[v] || "·";
}
function appendHighlightedText(parent, text) {
  const parts = text.split(/(\[REDACTED:[^\]]+\])/g);
  parts.forEach((p) => {
    if (p.startsWith("[REDACTED:") && p.endsWith("]")) {
      parent.appendChild(mk("span", "redact-tag", p));
    } else if (p) {
      parent.appendChild(document.createTextNode(p));
    }
  });
}
function renderBlob(blob) {
  const pre = mk("pre", "wb-code");
  blob.content.split("\n").forEach((line) => {
    let cls = "d-line";
    if (blob.kind === "diff") {
      if (line.startsWith("+") && !line.startsWith("+++")) cls = "d-add";
      else if (line.startsWith("-") && !line.startsWith("---")) cls = "d-del";
      else if (line.startsWith("@@") || line.startsWith("***") || line.startsWith("---") || line.startsWith("+++")) cls = "d-hunk";
    } else if (blob.kind === "stacktrace" || blob.kind === "output") {
      const t = line.trimStart();
      if (t.startsWith("Caused by:") || t.startsWith("FAILED") || t.startsWith("Error:") || t.includes("panicked at") || t.includes("FAILED")) {
        cls = "d-err";
      }
    }
    const span = mk("span", cls);
    appendHighlightedText(span, line);
    pre.appendChild(span);
  });
  return pre;
}

const wbGrid = document.getElementById("wb-grid");
const wbRailList = document.getElementById("wb-rail-list");
const wbTuiSources = document.getElementById("wb-tui-sources");
const wbStreamList = document.getElementById("wb-stream-list");
const wbStreamCount = document.getElementById("wb-stream-count");
const wbInspectTitle = document.getElementById("wb-inspect-title");
const wbInspectBody = document.getElementById("wb-inspect-body");
const wbLivePill = document.getElementById("wb-live-pill");
const wbQueuedBadge = document.getElementById("wb-queued-badge");
const wbTuiFooter = document.getElementById("wb-tui-footer");

function filteredEvents() {
  const q = wb.search.trim().toLowerCase();
  return wb.events.filter((ev) => {
    if (wb.sourceFilter && ev.source !== wb.sourceFilter) return false;
    if (wb.failedOnly && ev.verdict !== "failed" && ev.verdict !== "denied") return false;
    if (q) {
      const hay = [
        ev.source, ev.tool || "", ev.summary,
        ev.input ? ev.input.content : "",
        ev.output ? ev.output.content : "",
      ].join("\n").toLowerCase();
      if (!hay.includes(q)) return false;
    }
    return true;
  });
}

function renderWorkbench() {
  if (!wbGrid) return;
  const isTui = wb.surface === "tui";
  wbGrid.classList.toggle("tui-mode", isTui);
  wbTuiSources.classList.toggle("show", isTui);
  wbTuiFooter.classList.toggle("show", isTui);

  const map = new Map();
  wb.events.forEach((e) => {
    const cur = map.get(e.source) || { total: 0, failed: 0, kind: e.kind };
    cur.total += 1;
    if (e.verdict === "failed" || e.verdict === "denied") cur.failed += 1;
    map.set(e.source, cur);
  });

  const railNodes = [];
  const allLi = mk("li");
  const allBtn = mk("button", `wb-rail-item${wb.sourceFilter == null ? " active" : ""}`);
  allBtn.type = "button";
  allBtn.append(mk("span", "", "All sources"), mk("span", "tnum", String(wb.events.length)));
  allBtn.addEventListener("click", () => { wb.sourceFilter = null; renderWorkbench(); });
  allLi.appendChild(allBtn);
  railNodes.push(allLi);

  const tuiNodes = [mk("span", "", "Sources:")];
  const allChip = mk("button", `wb-tui-src-chip${wb.sourceFilter == null ? " active" : ""}`, `all(${wb.events.length})`);
  allChip.type = "button";
  allChip.addEventListener("click", () => { wb.sourceFilter = null; renderWorkbench(); });
  tuiNodes.push(allChip);

  map.forEach((stats, name) => {
    const li = mk("li");
    const b = mk("button", `wb-rail-item${wb.sourceFilter === name ? " active" : ""}`);
    b.type = "button";
    const count = stats.failed > 0
      ? mk("span", "v-failed tnum", `${stats.failed}! / ${stats.total}`)
      : mk("span", "tnum", String(stats.total));
    b.append(mk("span", "", name), count);
    b.addEventListener("click", () => {
      wb.sourceFilter = wb.sourceFilter === name ? null : name;
      renderWorkbench();
    });
    li.appendChild(b);
    railNodes.push(li);

    const icon = stats.kind === "mcp" ? "🔌" : stats.kind === "log" ? "📄" : "⚡";
    const chip = mk("button", `wb-tui-src-chip${wb.sourceFilter === name ? " active" : ""}`, `${icon}${name}(${stats.failed ? stats.failed + "!" : stats.total})`);
    chip.type = "button";
    chip.addEventListener("click", () => {
      wb.sourceFilter = wb.sourceFilter === name ? null : name;
      renderWorkbench();
    });
    tuiNodes.push(chip);
  });
  wbRailList.replaceChildren(...railNodes);
  wbTuiSources.replaceChildren(...tuiNodes);

  const list = filteredEvents();
  wbStreamCount.textContent = `${list.length} events`;
  if (!list.some((e) => e.seq === wb.selectedSeq) && list.length > 0) {
    wb.selectedSeq = list[0].seq;
  }

  if (list.length === 0) {
    const empty = mk("li", "wb-empty", "No matching events in FTS5 filter.");
    wbStreamList.replaceChildren(empty);
  } else {
    const rows = list.map((ev) => {
      const li = mk("li");
      const btn = mk("button", `wb-row${ev.seq === wb.selectedSeq ? " selected" : ""}`);
      btn.type = "button";
      const right = ev.exit != null && ev.exit !== 0 ? `exit=${ev.exit}` : (ev.dur != null ? `${ev.dur}ms` : "");
      btn.append(
        mk("span", `v-${ev.verdict}`, badgeFor(ev.verdict)),
        mk("span", "tnum", ev.time),
        mk("span", "src", ev.source),
        mk("span", "sum", ev.summary),
        mk("span", `dur tnum ${ev.exit ? "v-failed" : ""}`, right),
      );
      btn.addEventListener("click", () => { wb.selectedSeq = ev.seq; renderWorkbench(); });
      li.appendChild(btn);
      return li;
    });
    wbStreamList.replaceChildren(...rows);
  }

  const sel = wb.events.find((e) => e.seq === wb.selectedSeq);
  if (!sel) {
    wbInspectTitle.textContent = "Inspector";
    wbInspectBody.replaceChildren(mk("p", "", "Select an event to inspect."));
    return;
  }
  wbInspectTitle.textContent = `#${sel.seq} · ${sel.source}${sel.tool ? " · " + sel.tool : ""}`;
  const frag = document.createDocumentFragment();
  const head = mk("div");
  head.append(mk("strong", `v-${sel.verdict}`, `[${sel.verdict.toUpperCase()}] `), mk("strong", "", sel.summary));
  frag.appendChild(head);

  const meta = mk("div", "wb-meta tnum");
  meta.appendChild(mk("span", "", `time: ${sel.time}`));
  if (sel.host) meta.appendChild(mk("span", "", `host: ${sel.host}`));
  if (sel.exit != null) meta.appendChild(mk("span", sel.exit !== 0 ? "v-failed" : "v-ok", `exit: ${sel.exit}`));
  if (sel.dur != null) meta.appendChild(mk("span", "", `duration: ${sel.dur} ms`));
  if (sel.call) meta.appendChild(mk("span", "", `call: ${sel.call}`));
  frag.appendChild(meta);

  if (sel.input) {
    frag.appendChild(mk("div", "wb-sec-lbl", `Input (${sel.input.kind} · scrubbed)`));
    frag.appendChild(renderBlob(sel.input));
  }
  if (sel.output) {
    frag.appendChild(mk("div", "wb-sec-lbl", `Output (${sel.output.kind})`));
    frag.appendChild(renderBlob(sel.output));
  }
  if (!sel.input && !sel.output) {
    frag.appendChild(mk("p", "", "Single-line informational log record (no attached input/output blob)."));
  }
  wbInspectBody.replaceChildren(frag);
}

const surfaceButtons = [...document.querySelectorAll("[data-surface]")];
surfaceButtons.forEach((btn, idx) => {
  btn.addEventListener("click", () => {
    wb.surface = btn.dataset.surface;
    surfaceButtons.forEach((b) => b.setAttribute("aria-pressed", String(b === btn)));
    renderWorkbench();
  });
  btn.addEventListener("keydown", (e) => {
    const map = { ArrowLeft: idx - 1, ArrowRight: idx + 1, Home: 0, End: surfaceButtons.length - 1 };
    if (map[e.key] === undefined) return;
    e.preventDefault();
    const target = surfaceButtons[(map[e.key] + surfaceButtons.length) % surfaceButtons.length];
    target.focus();
    target.click();
  });
});

document.getElementById("wb-search")?.addEventListener("input", (e) => {
  wb.search = e.target.value;
  renderWorkbench();
});
document.getElementById("wb-failed-btn")?.addEventListener("click", (e) => {
  wb.failedOnly = !wb.failedOnly;
  e.currentTarget.classList.toggle("active", wb.failedOnly);
  renderWorkbench();
});
const freezeBtn = document.getElementById("wb-freeze-btn");
freezeBtn?.addEventListener("click", () => {
  wb.frozen = !wb.frozen;
  freezeBtn.textContent = wb.frozen ? "Go live" : "Freeze";
  freezeBtn.classList.toggle("warn-active", wb.frozen);
  wbLivePill.textContent = wb.frozen ? "⏸ FROZEN" : "● LIVE";
  wbLivePill.className = `wb-pill ${wb.frozen ? "frozen" : "live"}`;
  if (!wb.frozen && wb.queued.length > 0) {
    wb.events = [...wb.queued, ...wb.events];
    wb.queued = [];
    wbQueuedBadge.hidden = true;
    renderWorkbench();
  }
});
document.getElementById("sim-event-btn")?.addEventListener("click", () => {
  const tpl = simulatedPool[wb.simIdx % simulatedPool.length];
  wb.simIdx += 1;
  const time = new Date().toTimeString().slice(0, 8);
  const ev = { ...tpl, seq: wb.nextSeq++, time, call: `live_${wb.nextSeq}` };
  if (wb.frozen) {
    wb.queued.unshift(ev);
    wbQueuedBadge.textContent = `+${wb.queued.length} queued while frozen`;
    wbQueuedBadge.hidden = false;
  } else {
    wb.events.unshift(ev);
    wb.selectedSeq = ev.seq;
    renderWorkbench();
  }
});
document.getElementById("wb-copy-md")?.addEventListener("click", (e) => {
  const sel = wb.events.find((ev) => ev.seq === wb.selectedSeq);
  if (!sel) return;
  let md = `### [${sel.verdict.toUpperCase()}] ${sel.source} — ${sel.tool || sel.kind}\n`;
  md += `- **Summary:** ${sel.summary}\n- **Seq:** #${sel.seq}\n`;
  if (sel.exit != null) md += `- **Exit code:** ${sel.exit}\n`;
  if (sel.dur != null) md += `- **Duration:** ${sel.dur} ms\n`;
  if (sel.input) md += `\n#### Input (${sel.input.kind})\n\`\`\`\n${sel.input.content}\n\`\`\`\n`;
  if (sel.output) md += `\n#### Output (${sel.output.kind})\n\`\`\`\n${sel.output.content}\n\`\`\`\n`;
  copyText(md, null, e.currentTarget, "Copy scrubbed report (y)");
});

// 3. Interactive 6-Stage Secret Scrubber Proof Lab (mirrors src/scrub.rs)
const scrubPresets = {
  openai: "RUST_LOG=debug\nOPENAI_API_KEY=sk-proj-abcdefghijklmnopqrstuvwxyz123456\nANTHROPIC_API_KEY=$ANTHROPIC_API_KEY\ncargo test checkout_timeout -- --nocapture",
  postgres: "psql postgres://admin:MySuperSecretPass99!@db.internal:5432/prod -c 'SELECT count(*) FROM orders'\n# Hostname and SQL query remain fully readable",
  github: '{\n  "repo": "zuchka/tell-tail",\n  "branch": "fix/checkout-timeout",\n  "token": "ghp_1234567890abcdef1234567890abcdef1234",\n  "authorization": "Bearer eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiIxMjMifQ.dozjgNryP4J3jVmNHl0w5N_XgL"\n}',
  pem: "-----BEGIN CERTIFICATE-----\nPUBLIC_CERT_STAYS_READABLE\n-----END CERTIFICATE-----\n-----BEGIN RSA PRIVATE KEY-----\nMIIEowIBAAKCAQEA7secretKeyBody998877\n-----END RSA PRIVATE KEY-----\nexit=0",
  entropy: "CUSTOM_SIGNING_VAL=k9Xm2Qp7vR4nL8wZ1cB6tY3hJ5fD0sA9\ncommit=deadbeef1234567890abcdef1234567890abcdef\npwd=/Users/dev/code/tell-tail",
};

function shannonEntropy(str) {
  const freq = {};
  for (const c of str) freq[c] = (freq[c] || 0) + 1;
  let h = 0;
  for (const k in freq) {
    const p = freq[k] / str.length;
    h -= p * Math.log2(p);
  }
  return h;
}
function runScrubber(raw) {
  let count = 0;
  let s = raw;
  s = s.replace(/-----BEGIN [^\n]*PRIVATE KEY-----[\s\S]*?(?:-----END [^\n]*PRIVATE KEY-----|$)/g, () => {
    count++;
    return "[REDACTED:pem_private_key]";
  });
  s = s.replace(/([a-zA-Z][a-zA-Z0-9+.-]*:\/\/[^:\s/@]+:)([^@\s/]+)@/g, (_, p1) => {
    count++;
    return `${p1}[REDACTED:url_password]@`;
  });
  s = s.replace(/\b(Bearer|Basic|Token)\s+([A-Za-z0-9_.\-+/=]{8,})/gi, (m, scheme, tok) => {
    if (tok.startsWith("[REDACTED")) return m;
    count++;
    return `${scheme} [REDACTED:auth_header]`;
  });
  const prefixes = [
    [/\bsk-ant-[A-Za-z0-9_.\-+/=]{12,}/g, "anthropic_key"],
    [/\bsk-proj-[A-Za-z0-9_.\-+/=]{12,}/g, "openai_key"],
    [/\bgh[pousr]_[A-Za-z0-9_]{12,}/g, "github_token"],
    [/\bgithub_pat_[A-Za-z0-9_]{12,}/g, "github_token"],
    [/\bwhsec_[A-Za-z0-9_]{12,}/g, "stripe_webhook"],
    [/\b(AKIA|ASIA)[A-Z0-9]{16}\b/g, "aws_access_key"],
    [/\beyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{5,}\.[A-Za-z0-9_-]{5,}/g, "jwt"],
  ];
  prefixes.forEach(([re, label]) => {
    s = s.replace(re, () => { count++; return `[REDACTED:${label}]`; });
  });
  s = s.replace(/(\b(?:api_key|apikey|secret|secret_key|access_token|password|passwd|token|database_url|authorization)"?\s*[:=]\s*"?)([^"\s,\n}]+)/gi, (m, pre, val, offset, whole) => {
    if (val.length < 4 || val.startsWith("[REDACTED") || val.startsWith("$") || val.startsWith("/")) return m;
    const after = whole.slice(offset + m.length);
    if (/^(?:Bearer|Basic|Token)$/i.test(val) && /^\s+\[REDACTED:auth_header\]/.test(after)) return m;
    count++;
    return `${pre}[REDACTED:secret]`;
  });
  s = s.replace(/([:=]\s*["']?)([A-Za-z0-9_.\-+/=]{28,256})/g, (m, pre, cand) => {
    if (cand.startsWith("[REDACTED") || cand.startsWith("/") || cand.includes("://")) return m;
    if (/^[0-9a-f-]+$/i.test(cand)) return m;
    const hasMix = /[A-Z]/.test(cand) && /[a-z]/.test(cand) && /[0-9]/.test(cand);
    if (hasMix && shannonEntropy(cand) >= 4.0) {
      count++;
      return `${pre}[REDACTED:high_entropy]`;
    }
    return m;
  });
  return { text: s, count };
}

const scrubInput = document.getElementById("scrub-input");
const scrubOutput = document.getElementById("scrub-output");
const scrubStats = document.getElementById("scrub-stats");
const presetBtns = [...document.querySelectorAll("[data-preset]")];

function updateScrub() {
  if (!scrubInput || !scrubOutput) return;
  const { text, count } = runScrubber(scrubInput.value);
  scrubStats.textContent = `${count} redaction${count === 1 ? "" : "s"}`;
  scrubOutput.replaceChildren();
  appendHighlightedText(scrubOutput, text);
}
presetBtns.forEach((btn) => {
  btn.addEventListener("click", () => {
    presetBtns.forEach((b) => b.classList.toggle("active", b === btn));
    scrubInput.value = scrubPresets[btn.dataset.preset];
    updateScrub();
  });
});
if (scrubInput) {
  scrubInput.addEventListener("input", updateScrub);
  scrubInput.value = scrubPresets.openai;
  updateScrub();
}

// 4. Composable CLI Playbook
const cliRecipes = {
  watch: {
    cmd: "tt . --web --open",
    out: "Tell-Tail Web UI (one-time launch URL): http://127.0.0.1:54312/auth?t=••• (0600 launcher cleaned on use)\n\n tt tell-tail  ● LIVE  (9 events)\n Sources: ⚡codex(1!) · 🔌github(1!) · ⚡claude-code(1) · ⚡antigravity(1) · ⚡cursor(1!) · 📄api.log(1!)\n › ✗ 10:42:16 codex  exec_command: cargo test checkout_timeout (exit 101)  1420ms",
  },
  query: {
    cmd: 'tt query --project . --kind log,mcp --failed --since 15m --json',
    out: "✗ #3    10:42:16 codex          exec_command: cargo test checkout_timeout (exit 101) (1420ms)\n✗ #4    10:42:17 api.log        ERROR POST /checkout HTTP 504 upstream timeout\n\n# Correlate logs & MCP calls ±15s around #3, then inspect bounded for context:\n$ tt query --project . --around 3 --window 15s --json\n$ tt inspect 3 --max-bytes 8192 --json",
  },
  tail: {
    cmd: "my-app 2>&1 | tt tail - --failed --json | jq -r '.summary'",
    out: "ERROR POST /checkout HTTP 504 upstream timeout\nFATAL payment worker exited unexpectedly (code 137)",
  },
  mcp: {
    cmd: "tt mcp-wrap --config ~/.codex/config.toml --server github",
    out: "Wrapped MCP server 'github' in ~/.codex/config.toml\n\n# Reverts cleanly without touching other servers:\n$ tt mcp-wrap --config ~/.codex/config.toml --server github --unwrap",
  },
  wrap: {
    cmd: "tt wrap -- cargo test --lib",
    out: "running 63 tests\n...\ntest result: ok. 63 passed; 0 failed; 0 ignored\n\n# Live chunks streamed into Tell-Tail every 250ms with exit code & duration captured.",
  },
  doctor: {
    cmd: "tt doctor",
    out: "Tell-Tail v0.10.0\n  Data dir:       ~/Library/Application Support/tell-tail-v2\n  SQLite WAL:     ok (428,032 bytes, 142 events)\n  UDS socket:     ~/Library/Application Support/tell-tail-v2/tt.sock (active)\n  Codex sessions: ~/.codex/sessions (38 files)\n  Claude Code:    ~/.claude/projects (19 files, live hooks: passive-only)\n  Claude Desktop: ~/Library/Application Support/Claude/claude-code-sessions (4 Code manifests)\n  Antigravity:    desktop=12 · agy-cli=3 · ide=2\n  Cursor IDE:     ~/.cursor/projects (6 transcripts, state.vscdb: 184 MB, read-only)\n  OpenCode:       ~/.local/share/opencode/opencode.db (14 sessions, db: 22 MB, read-only)\n  Hermes:         ~/.hermes/state.db (9 sessions, db: 4.2 MB, read-only)\n  Pi:             ~/.pi/agent/sessions (7 sessions)",
  },
};

const cliCmdTitle = document.getElementById("cli-cmd-title");
const cliStageBody = document.getElementById("cli-stage-body");
const cliCopyBtn = document.getElementById("cli-copy-btn");
const cliPanel = document.getElementById("cli-panel");
const cliTabs = [...document.querySelectorAll("[data-cli]")];
let curCli = "watch";

function renderCli() {
  if (!cliCmdTitle || !cliStageBody) return;
  cliCmdTitle.textContent = "$ " + cliRecipes[curCli].cmd;
  cliStageBody.textContent = cliRecipes[curCli].out;
}
cliTabs.forEach((tab, idx) => {
  tab.addEventListener("click", () => {
    curCli = tab.dataset.cli;
    cliTabs.forEach((t) => t.setAttribute("aria-selected", String(t === tab)));
    if (cliPanel && tab.id) cliPanel.setAttribute("aria-labelledby", tab.id);
    renderCli();
  });
  tab.addEventListener("keydown", (e) => {
    const map = { ArrowUp: idx - 1, ArrowDown: idx + 1, ArrowLeft: idx - 1, ArrowRight: idx + 1, Home: 0, End: cliTabs.length - 1 };
    if (map[e.key] === undefined) return;
    e.preventDefault();
    const target = cliTabs[(map[e.key] + cliTabs.length) % cliTabs.length];
    target.focus();
    target.click();
  });
});
cliCopyBtn?.addEventListener("click", () => copyText(cliRecipes[curCli].cmd, null, cliCopyBtn, "Copy command"));

renderWorkbench();
renderCli();
