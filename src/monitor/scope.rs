//! An explicit subset of desktop activity. Project sessions own their files.
use super::frame::{Frame, Measure};
use crate::mcp::model::Host;

#[derive(Clone, Copy)]
pub(crate) struct AgentScope {
    pub codex_mcp: bool,
    pub claude_mcp: bool,
}

impl AgentScope {
    pub fn header(self) -> &'static str {
        match (self.codex_mcp, self.claude_mcp) {
            (false, false) => "tools",
            (true, false) => "tools,codex",
            (false, true) => "tools,claude",
            (true, true) => "tools,codex,claude",
        }
    }

    #[cfg(feature = "web")]
    pub fn parse(value: &str) -> Option<Self> {
        let scope = Self {
            codex_mcp: value.contains(",codex"),
            claude_mcp: value.contains(",claude"),
        };
        (scope.header() == value).then_some(scope)
    }

    pub fn retain(self, frame: &mut Frame) {
        let codex = format!("mcp:{}:", Host::CodexDesktop.client_id());
        let claude = format!("mcp:{}:", Host::ClaudeDesktop.client_id());
        frame.rows.retain(|r| match r.measure {
            Measure::Calls { .. } => r.key == "tools:codex",
            Measure::Server { .. } => {
                (self.codex_mcp && r.key.starts_with(&codex))
                    || (self.claude_mcp && r.key.starts_with(&claude))
            }
            _ => false,
        });
        // Omitted rows belong to the original scope, not to this subset.
        if frame.omitted > 0 {
            frame.omitted = 0;
            for row in &mut frame.rows {
                row.partial = true;
            }
        }
    }
}

#[cfg(all(test, feature = "web"))]
mod tests {
    use super::*;
    #[test]
    fn narrow_scope_excludes_other_hosts_and_managed_files() {
        let mut f = crate::monitor::fixture::four();
        let mut claude = f.rows[3].clone();
        claude.key = "mcp:claude_desktop:mcp-log-v1:other".into();
        f.push(claude);
        assert!(AgentScope::parse("tools,files").is_none());
        for (header, labels) in [
            ("tools", vec!["Codex"]),
            ("tools,codex", vec!["Codex", "docs MCP"]),
        ] {
            let mut copy = f.clone();
            AgentScope::parse(header).unwrap().retain(&mut copy);
            assert_eq!(
                copy.rows
                    .iter()
                    .map(|r| r.label.as_str())
                    .collect::<Vec<_>>(),
                labels
            );
        }
        AgentScope::parse("tools,claude").unwrap().retain(&mut f);
        assert_eq!(f.rows.len(), 2);
        assert!(f.rows[1].key.starts_with("mcp:claude_desktop:"));
    }
}
