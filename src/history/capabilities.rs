//! Product capabilities, independent of whether this machine has collected a record.
use serde::Serialize;
#[derive(Serialize)]
pub struct HostCapability {
    pub host: &'static str,
    pub adapter: &'static str,
    pub mode: &'static str,
    pub evidence: &'static str,
    pub limitations: &'static str,
}
pub const HOSTS: &[HostCapability] = &[
    HostCapability {
        host: "Codex Desktop and CLI tool exporter",
        adapter: "codex-otlp-tool-result-v1",
        mode: "Opt-in live or OTLP import",
        evidence: "Tool identity, reported host verdict and duration",
        limitations: "Result-only coverage. Numeric process exit requires available inspection evidence.",
    },
    HostCapability {
        host: "Claude Code",
        adapter: "claude-code-otlp-v1",
        mode: "Opt-in local exporter",
        evidence: "Tool results, decisions and reported timing",
        limitations: "Code tab delivery is unverified. A shared exporter cannot prove a surface.",
    },
    HostCapability {
        host: "Pi",
        adapter: "pi-extension-v1",
        mode: "Opt-in local extension",
        evidence: "Tool lifecycle, error flag and reported execution time",
        limitations: "A finalized tool may never have executed. Saved tails alone are local to Watch.",
    },
    HostCapability {
        host: "Cursor",
        adapter: "cursor-editor-hook-v1",
        mode: "Opt-in local result hooks",
        evidence: "Tool results, failure types and durations",
        limitations: "Fixture only. No permission interception or cloud delivery.",
    },
    HostCapability {
        host: "Grok Build",
        adapter: "cursor-terminal-hook-v1",
        mode: "Opt-in local result hooks",
        evidence: "Terminal result and permission-denied notifications",
        limitations: "Fixture only. Missing tool IDs stay uncorrelated.",
    },
    HostCapability {
        host: "OpenCode",
        adapter: "opencode-service-v1",
        mode: "Selected local v2 service",
        evidence: "Tool state from project-matched assistant messages",
        limitations: "Local to project Watch. No shared archive or v1 server fallback.",
    },
    HostCapability {
        host: "Codex Desktop MCP",
        adapter: "mcp-log-v1",
        mode: "Passive desktop logs",
        evidence: "Server lifecycle, failure phase and scoped ready witnesses",
        limitations: "Tool execution outcomes are unavailable from this source.",
    },
    HostCapability {
        host: "Claude Desktop MCP",
        adapter: "mcp-log-v1",
        mode: "Passive desktop logs",
        evidence: "Server lifecycle and mirrored file references",
        limitations: "Recovery requires a verified server execution and source time.",
    },
    HostCapability {
        host: "Codex CLI",
        adapter: "codex-rollout-v1",
        mode: "Selected rollout file import",
        evidence: "Call and turn identity, request and output records, structured shell status, exit, duration and registered workspace",
        limitations: "Verified with codex exec 0.171.0-alpha.13.2. Coverage depends on recorded fields. Live results use the separate Codex exporter. Token totals are unavailable.",
    },
];
