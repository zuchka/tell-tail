// Tell-Tail's passive Pi observer. The grant remains outside the extension.
import { readFileSync } from "node:fs";
import { request } from "node:http";

export default function (pi) {
  let grant;
  try {
    grant = JSON.parse(readFileSync(__GRANT_PATH__, "utf8"));
    if (grant.agent !== "pi" || !Number.isInteger(grant.port) ||
        !/^[0-9a-f]{64}$/.test(grant.token)) return;
  } catch { return; }
  const pending = new Set();
  const active = new Set();
  function send(event, ctx, phase) {
    try {
      if (pending.size >= 24) return;
      const ended = phase !== "started";
      const payload = JSON.stringify({
        version: 1, session: ctx.sessionManager.getSessionId(), cwd: ctx.cwd,
        call: event.toolCallId, tool: event.toolName, phase,
        time_ms: Date.now(), duration_ms: ended ? event.durationMs : undefined,
        parent: grant.inspect ? event.parentToolCallId : undefined,
        command: grant.inspect && typeof event.args?.command === "string" ?
          event.args.command.slice(0, 1536) : undefined
      });
      const bytes = Buffer.byteLength(payload);
      if (bytes > 16384) return;
      const req = request({
        hostname: "127.0.0.1", port: grant.port, method: "POST",
        path: "/v1/agents/pi", agent: false,
        headers: { "content-type": "application/json", "content-length": bytes,
                   "x-tell-tail-probe-key": grant.token }
      }, res => res.resume());
      pending.add(req);
      const timer = setTimeout(() => req.destroy(), 250);
      timer.unref();
      req.on("socket", socket => socket.unref());
      req.on("error", () => {});
      req.on("close", () => { clearTimeout(timer); pending.delete(req); });
      req.end(payload);
    } catch { /* Never alter execution or expose a delivery error. */ }
  }
  function start(event, ctx) {
    if (active.has(event.toolCallId) || active.size >= 256) return;
    active.add(event.toolCallId);
    send(event, ctx, "started");
  }
  pi.on("tool_execution_start", start);
  pi.on("tool_execution_update", start);
  pi.on("tool_execution_end", (event, ctx) => {
    active.delete(event.toolCallId);
    send(event, ctx, event.isError ? "failed" : "completed");
  });
  pi.on("session_shutdown", async () => {
    active.clear();
    if (pending.size) await Promise.race([
      Promise.all([...pending].map(req => new Promise(done => req.once("close", done)))),
      new Promise(done => setTimeout(done, 100))
    ]);
    for (const req of pending) req.destroy();
  });
}
