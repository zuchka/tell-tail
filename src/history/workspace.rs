//! Only explicitly registered event paths become workspace evidence.
use super::{Db, Error, Keys, Result, fact::label};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::{Component, Path},
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Workspace {
    pub id: String,
    pub alias: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checkout_ms: Option<i64>,
}
/// Event-supplied context. This type cannot be serialized or persisted.
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReportedWorkspace {
    pub cwd: String,
    pub branch: Option<String>,
    pub revision: Option<String>,
}
pub(crate) type Registry = BTreeMap<String, (String, String)>;
pub fn matches(project: Option<&str>, w: Option<&Workspace>) -> bool {
    project.is_none_or(|p| p == w.map_or("unknown", |w| w.id.as_str()))
}
pub fn valid_id(id: &str) -> bool {
    id.len() == 64
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
pub fn valid_alias(s: &str) -> bool {
    s.len() <= 64 && label(s).is_some()
}
pub fn valid_branch(s: &str) -> bool {
    s != "HEAD"
        && s.len() <= 128
        && s.split('/')
            .all(|p| label(p).is_some() && !p.contains(".."))
}
pub fn valid_revision(s: &str) -> bool {
    matches!(s.len(), 40 | 64) && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn path_key(keys: &Keys, path: &Path) -> Option<String> {
    if !path.is_absolute()
        || path.as_os_str().len() > 4096
        || path.components().any(|c| c == Component::ParentDir)
    {
        return None;
    }
    // Lexical normalization alone: a checkout observed today cannot identify a historical event.
    let path = path.components().collect::<std::path::PathBuf>();
    Some(keys.digest("workspace-path-v1", &[path.as_os_str().as_encoded_bytes()]))
}
impl Keys {
    pub fn workspace(
        &self,
        path: &Path,
        branch: Option<&str>,
        revision: Option<&str>,
    ) -> Option<Workspace> {
        if self.workspaces.is_empty() {
            return None;
        }
        let (id, alias) = self.workspaces.get(&path_key(self, path)?)?;
        Some(Workspace {
            checkout_ms: None,
            id: id.clone(),
            alias: alias.clone(),
            branch: branch.filter(|s| valid_branch(s)).map(str::to_owned),
            revision: revision.filter(|s| valid_revision(s)).map(str::to_owned),
        })
    }
}
pub(super) fn registry(conn: &rusqlite::Connection) -> Result<Registry> {
    Ok(conn
        .prepare("SELECT path,project,alias FROM workspaces")?
        .query_map([], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?))))?
        .collect::<rusqlite::Result<_>>()?)
}
impl Db {
    pub(super) fn registry(&self) -> Result<Registry> {
        registry(&self.conn)
    }
    pub(super) fn forget_workspace(&mut self, path: &Path) -> Result<()> {
        let keys = self.keys()?;
        let path = path_key(&keys, path).ok_or(Error::Invalid)?;
        let tx = self
            .conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        if tx.execute("DELETE FROM workspaces WHERE path=?", [path])? > 0
            && tx.execute(
                "UPDATE state SET active=NULL,session=session+1 WHERE enabled AND generation=? AND session=?",
                params![keys.generation, keys.session],
            )? != 1
        {
            return Err(Error::Disabled);
        }
        tx.commit()?;
        Ok(())
    }
    pub(super) fn register(
        &mut self,
        path: &Path,
        alias: &str,
        same_as: Option<&str>,
    ) -> Result<String> {
        if !valid_alias(alias) {
            return Err(Error::Invalid);
        }
        let keys = self.keys()?;
        let path = path_key(&keys, path).ok_or(Error::Invalid)?;
        let tx = self
            .conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let registration: Option<(String, String)> = tx
            .query_row(
                "SELECT project,alias FROM workspaces WHERE path=?",
                [&path],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let prior = registration.as_ref().map(|(id, _)| id.clone());
        if same_as.is_some_and(|id| !valid_id(id) || prior.as_deref().is_some_and(|p| p != id)) {
            return Err(Error::Invalid);
        }
        if let Some((id, current)) = registration
            && current == alias
        {
            return Ok(id);
        }
        let id = if let Some(id) = same_as {
            if !tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM workspaces WHERE project=?)",
                [id],
                |r| r.get::<_, bool>(0),
            )? {
                return Err(Error::Invalid);
            }
            id.to_owned()
        } else {
            prior
                .clone()
                .unwrap_or_else(|| keys.digest("workspace-v1", &[path.as_bytes()]))
        };
        if prior.is_none()
            && tx.query_row("SELECT COUNT(*) FROM workspaces", [], |r| {
                r.get::<_, u32>(0)
            })? >= 128
        {
            return Err(Error::Full);
        }
        let ok = tx.execute(
            "UPDATE state SET active=NULL,session=session+1 WHERE enabled AND generation=? AND session=?",
            params![keys.generation, keys.session],
        )?;
        if ok != 1 {
            return Err(Error::Disabled);
        }
        tx.execute("INSERT INTO workspaces VALUES(?,?,?) ON CONFLICT(path) DO UPDATE SET alias=excluded.alias",params![path,id,alias])?;
        tx.execute(
            "UPDATE workspaces SET alias=? WHERE project=?",
            params![alias, id],
        )?;
        tx.commit()?;
        Ok(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_registered_event_roots_resolve_and_renames_are_explicit() {
        let tmp = tempfile::tempdir().unwrap();
        let mut db = Db::open(&tmp.path().join("store"), true).unwrap();
        db.enable(7, 100).unwrap();
        let old = Path::new("/PRIVATE_A/project");
        let other = Path::new("/PRIVATE_B/project");
        let renamed = Path::new("/PRIVATE_C/worktree");
        assert!(db.keys().unwrap().workspace(old, None, None).is_none());
        let a = db.register(old, "backend", None).unwrap();
        let session = db.keys().unwrap().session;
        assert_eq!(db.register(old, "backend", None).unwrap(), a);
        assert_eq!(db.keys().unwrap().session, session);
        let b = db.register(other, "backend", None).unwrap();
        assert_ne!(a, b);
        assert!(db.keys().unwrap().workspace(renamed, None, None).is_none());
        db.register(renamed, "backend", Some(&a)).unwrap();
        let k = db.keys().unwrap();
        let w = k
            .workspace(renamed, Some("HEAD"), Some(&"a".repeat(40)))
            .unwrap();
        assert_eq!(w.id, a);
        assert_eq!(w.branch, None);
        assert!(w.revision.is_some());
        assert_eq!(
            k.workspace(old, Some("topic/fix"), None)
                .unwrap()
                .branch
                .as_deref(),
            Some("topic/fix")
        );
        assert!(
            !std::fs::read(tmp.path().join("store/history.sqlite3"))
                .unwrap()
                .windows(7)
                .any(|w| w == b"PRIVATE")
        );
        db.forget_workspace(renamed).unwrap();
        assert!(db.keys().unwrap().workspace(renamed, None, None).is_none());
        assert_eq!(db.keys().unwrap().workspace(old, None, None).unwrap().id, a);
        db.purge().unwrap();
        assert!(db.registry().unwrap().is_empty());
    }
}
