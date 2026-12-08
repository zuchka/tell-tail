//! Explicit agent subsets. Legacy "tools" always means Codex alone.
use super::frame::{Frame, Measure};
use crate::{
    mcp::model::Host,
    project::{
        scope::Project,
        settings::{Scope, Source},
    },
    tool_trace::agent::Agent,
};

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(crate) struct AgentScope {
    pub codex_mcp: bool,
    pub claude_mcp: bool,
    agents: u8,
    local: u8,
    project: Option<Project>,
}

impl AgentScope {
    pub fn selected(sources: &[Source], root: Project) -> Self {
        let mut scope = Self::default();
        for s in sources {
            match s {
                Source::CodexTools => scope.agents |= 1,
                Source::Agent {
                    agent,
                    scope: selection,
                    ..
                } => {
                    let bit = 1 << (*agent as u8);
                    scope.agents |= bit;
                    if *selection == Scope::Project {
                        scope.local |= bit;
                        scope.project = Some(root)
                    }
                }
                Source::Desktop(Host::CodexDesktop) => scope.codex_mcp = true,
                _ => (),
            }
        }
        scope
    }
    pub fn includes(self, agent: Agent) -> bool {
        self.agents & (1 << (agent as u8)) != 0
    }
    pub fn legacy(self) -> Self {
        Self {
            agents: self.agents & 1,
            project: None,
            local: 0,
            ..self
        }
    }
    pub fn header(self) -> String {
        let mut value = if self.agents == 1 && self.local == 0 {
            "tools".into()
        } else {
            let key = self.project.map_or_else(String::new, |p| {
                format!("{:032x}", u128::from_be_bytes(p.0))
            });
            format!("v2-{:x}-{:x}-{key}", self.agents, self.local)
        };
        if self.codex_mcp {
            value.push_str(",codex")
        }
        if self.claude_mcp {
            value.push_str(",claude")
        }
        value
    }

    #[cfg(feature = "web")]
    pub fn parse(value: &str) -> Option<Self> {
        let mut scope = Self {
            codex_mcp: value.contains(",codex"),
            claude_mcp: value.contains(",claude"),
            agents: 1,
            ..Default::default()
        };
        if value.starts_with("v2-") {
            let mut parts = value.split(',').next()?.split('-').skip(1);
            scope.agents = u8::from_str_radix(parts.next()?, 16).ok()?;
            scope.local = u8::from_str_radix(parts.next()?, 16).ok()?;
            if scope.agents == 0
                || scope.agents >= 1 << Agent::ALL.len()
                || scope.local & !scope.agents != 0
            {
                return None;
            }
            if scope.local != 0 {
                scope.project = Some(Project(
                    u128::from_str_radix(parts.next()?, 16).ok()?.to_be_bytes(),
                ))
            }
        }
        (scope.header() == value).then_some(scope)
    }

    pub fn allows(self, i: &crate::activity::model::Item) -> bool {
        if let Some(origin) = i.origin {
            return self.includes(origin.agent)
                && (self.local & (1 << (origin.agent as u8)) == 0
                    || self.project.is_some_and(|p| i.project.matches(p)));
        }
        (self.codex_mcp && i.client == Host::CodexDesktop.client_id())
            || (self.claude_mcp && i.client == Host::ClaudeDesktop.client_id())
    }
    pub fn retain(self, frame: &mut Frame) {
        let codex = format!("mcp:{}:", Host::CodexDesktop.client_id());
        let claude = format!("mcp:{}:", Host::ClaudeDesktop.client_id());
        frame.rows.retain(|r| match r.measure {
            Measure::Calls { .. } => Agent::ALL
                .into_iter()
                .any(|a| self.includes(a) && r.key == a.key()),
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
    fn explicit_agents_round_trip_without_widening_legacy_tools() {
        let dir = tempfile::tempdir().unwrap();
        let scope = AgentScope::selected(
            &[Source::Agent {
                agent: Agent::Pi,
                inspect: false,
                scope: Scope::Project,
            }],
            Project::at(dir.path()).unwrap(),
        );
        assert_eq!(AgentScope::parse(&scope.header()), Some(scope));
        assert!(!AgentScope::parse("tools").unwrap().includes(Agent::Pi));
        assert!(AgentScope::parse("v2-4-4-").is_none());
        let mut item = crate::activity::model::Item::observation(
            crate::activity::model::Category::Tools,
            "read",
            "read",
        );
        item.origin = Some(crate::tool_trace::agent::Origin {
            agent: Agent::Pi,
            ..Default::default()
        });
        assert!(!scope.allows(&item));
        item.project = crate::project::scope::Evidence::local(dir.path());
        assert!(scope.allows(&item));
        assert!(!scope.legacy().allows(&item));
    }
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
