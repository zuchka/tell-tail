//! An owned observer consists of one user file edit, a private grant and
//! a private receipt. Exact before/after bytes keep rollback conservative.
use super::{change::Change, *};
use crate::tool_trace::{agent::Agent, bridge::Grant};
use ring::rand::{SecureRandom, SystemRandom};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    version: u8,
    target: PathBuf,
    original: Option<String>,
    installed: String,
}
pub struct Client {
    file: Change,
    receipt: Change,
    permission: Change,
    base: Option<String>,
    pub grant: Grant,
    pub enabled: bool,
}
fn conflict() -> io::Error {
    io::Error::other("Edited or managed client · left unchanged")
}

impl Client {
    pub fn read(agent: Agent, target: PathBuf, checkout: &Path) -> io::Result<Self> {
        let paths = Paths::discover()?;
        let home = PathBuf::from(std::env::var_os("HOME").ok_or_else(conflict)?);
        change::private_target(&home, &target, checkout)?;
        let port = if paths.root.join("install.json").try_exists()? {
            paths.install()?.trace_port
        } else {
            63701
        };
        Self::at(&paths.root, agent, target, port)
    }

    pub(super) fn at(root: &Path, agent: Agent, target: PathBuf, port: u16) -> io::Result<Self> {
        let dir = root.join("trace.agents");
        let file = Change::read(target)?;
        let receipt = Change::read(dir.join(format!("{}.receipt", agent.client())))?;
        let permission = Change::read(Grant::path(&dir, agent))?;
        let enabled = receipt.before.is_some();
        let (base, grant) = if let Some(raw) = &receipt.before {
            let old: Receipt = serde_json::from_str(raw).map_err(|_| conflict())?;
            if old.version != 1
                || old.target != file.path
                || Some(&old.installed) != file.before.as_ref()
            {
                return Err(conflict());
            }
            let grant = Grant::read(&dir, agent)?;
            if grant.port != port {
                return Err(conflict());
            }
            (old.original, grant)
        } else {
            if permission.before.is_some() {
                return Err(conflict());
            }
            let mut bytes = [0; 32];
            SystemRandom::new()
                .fill(&mut bytes)
                .map_err(|_| io::Error::other("No secure randomness"))?;
            let token = bytes.iter().map(|b| format!("{b:02x}")).collect();
            (
                file.before.clone(),
                Grant {
                    projects: None,
                    agent,
                    port,
                    token,
                    inspect: false,
                },
            )
        };
        Ok(Self {
            file,
            receipt,
            permission,
            base,
            grant,
            enabled,
        })
    }

    pub fn original(&self) -> Option<&str> {
        self.base.as_deref()
    }
    pub fn grant_path(&self) -> &Path {
        &self.permission.path
    }
    pub fn binary(&self) -> PathBuf {
        self.permission
            .path
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .join("tell-tail")
    }

    pub fn plan(&self, installed: Option<String>, inspect: bool) -> io::Result<Vec<Change>> {
        let mut file = self.file.clone();
        let mut receipt = self.receipt.clone();
        let mut permission = self.permission.clone();
        if let Some(installed) = installed {
            let mut grant = self.grant.clone();
            grant.inspect = inspect;
            grant.projects = if inspect && grant.agent == Agent::ClaudeCode {
                file.path.parent().map(|dir| dir.join("projects"))
            } else {
                None
            };
            permission.after = Some(serde_json::to_string(&grant)?);
            receipt.after = Some(serde_json::to_string(&Receipt {
                version: 1,
                target: file.path.clone(),
                original: self.base.clone(),
                installed: installed.clone(),
            })?);
            file.after = Some(installed);
        } else {
            permission.after = None;
            receipt.after = None;
            file.after = self.base.clone();
        }
        if [&receipt, &file].into_iter().any(|c| {
            c.after
                .as_ref()
                .is_some_and(|s| s.len() as u64 > MAX_CONFIG)
        }) {
            return Err(conflict());
        }
        Ok(vec![receipt, permission, file])
    }
}

pub(super) fn active(root: &Path) -> bool {
    Agent::ALL
        .into_iter()
        .any(|a| Grant::path(&root.join("trace.agents"), a).exists())
}

pub fn transaction(changes: &[Change], verify: impl FnOnce() -> io::Result<()>) -> io::Result<()> {
    for c in changes {
        c.check()?
    }
    let mut written: Vec<&Change> = vec![];
    let result = (|| {
        for c in changes.iter().filter(|c| c.before != c.after) {
            c.write()?;
            written.push(c);
        }
        verify()
    })();
    if result.is_err() {
        let mut failed = false;
        for c in written.into_iter().rev() {
            failed |= c.restore().is_err()
        }
        if failed {
            return Err(io::Error::other(
                "Partial recovery · newer changes preserved",
            ));
        }
    }
    result
}

pub(super) fn removal(root: &Path, agent: Agent, port: u16) -> io::Result<Vec<Change>> {
    let path = root
        .join("trace.agents")
        .join(format!("{}.receipt", agent.client()));
    let old: Receipt = serde_json::from_str(&read(&path)?).map_err(|_| conflict())?;
    Client::at(root, agent, old.target, port)?.plan(None, false)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn owned_observer_retries_reuses_keys_and_restores_only_unchanged_bytes() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let target = root.join("client settings.json");
        fs::write(&target, "original").unwrap();
        let read = || Client::at(root, Agent::Pi, target.clone(), 1234);
        let initial = read().unwrap();
        let changes = initial.plan(Some("owned".into()), false).unwrap();
        assert!(transaction(&changes, || Err(io::Error::other("failed activation"))).is_err());
        assert_eq!(fs::read_to_string(&target).unwrap(), "original");
        assert!(!active(root));
        transaction(&changes, || Ok(())).unwrap();
        let current = read().unwrap();
        assert!(current.enabled && active(root));
        assert_eq!(current.grant.token, initial.grant.token);
        transaction(
            &current.plan(Some("owned".into()), true).unwrap(),
            || Ok(()),
        )
        .unwrap();
        assert!(read().unwrap().grant.inspect);
        let off = read().unwrap().plan(None, false).unwrap();
        fs::write(&target, "newer").unwrap();
        assert!(read().is_err() && transaction(&off, || Ok(())).is_err());
        assert_eq!(fs::read_to_string(&target).unwrap(), "newer");
        fs::write(&target, "owned").unwrap();
        transaction(&off, || Ok(())).unwrap();
        assert_eq!(fs::read_to_string(&target).unwrap(), "original");
        assert!(!active(root));
    }
}
