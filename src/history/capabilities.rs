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
        host: "Codex Desktop tool exporter",
        adapter: "codex-otlp-tool-result-v1",
        mode: "Opt-in live or OTLP import",
        evidence: "Tool identity, reported host verdict and duration",
        limitations: "Result-only coverage. Numeric process exit requires available inspection evidence.",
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
        limitations: "Verified with codex exec 0.171.0-alpha.13.2. Coverage depends on recorded fields. Live CLI capture and token totals are unavailable.",
    },
];
