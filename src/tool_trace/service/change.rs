//! Read-only setup plans. Retain the exact bytes seen during review so that
//! a later edit or a new policy lock invalidates that review.
use super::{read_optional, write_atomic};
use serde::Deserialize;
use serde_json::{Value, value::RawValue};
use std::{
    collections::BTreeMap,
    fs, io,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

#[derive(Clone)]
pub struct Change {
    pub path: PathBuf,
    pub before: Option<String>,
    pub after: Option<String>,
    mode: Option<u32>,
}

impl Change {
    pub fn read(path: PathBuf) -> io::Result<Self> {
        let before = read_optional(&path)?;
        let mode = before
            .as_ref()
            .map(|_| fs::symlink_metadata(&path).map(|m| m.permissions().mode() & 0o777))
            .transpose()?;
        Ok(Self {
            path,
            after: before.clone(),
            before,
            mode,
        })
    }

    pub fn check(&self) -> io::Result<()> {
        let current = Self::read(self.path.clone())?;
        if current.before != self.before || current.mode != self.mode {
            return Err(io::Error::other(
                "Settings changed. Reopen and review again",
            ));
        }
        Ok(())
    }

    pub fn write(&self) -> io::Result<()> {
        self.check()?;
        if self.before == self.after {
            return Ok(());
        }
        if let Some(after) = &self.after {
            let dir = self
                .path
                .parent()
                .ok_or_else(|| io::Error::other("Invalid settings location"))?;
            fs::create_dir_all(dir)?;
            write_atomic(&self.path, after.as_bytes(), self.before.as_deref())?;
            if let Some(mode) = self.mode {
                fs::set_permissions(&self.path, fs::Permissions::from_mode(mode))?;
            }
        } else {
            fs::remove_file(&self.path)?;
        }
        if read_optional(&self.path)? != self.after {
            return Err(io::Error::other("Could not verify the client change"));
        }
        Ok(())
    }

    pub fn restore(&self) -> io::Result<()> {
        let mut undo = Self::read(self.path.clone())?;
        if undo.before != self.after {
            return Err(io::Error::other("Newer edit preserved during recovery"));
        }
        undo.after = self.before.clone();
        undo.write()?;
        if let Some(mode) = self.mode {
            fs::set_permissions(&self.path, fs::Permissions::from_mode(mode))?;
        }
        Ok(())
    }
}

// Insert into an existing JSON object without reformatting any surrounding
// bytes. Ambiguous keys and incompatible values are never overwritten.
pub fn insert_json(
    raw: &str,
    path: &[&str],
    entries: &BTreeMap<String, Value>,
) -> io::Result<String> {
    let blocked = || io::Error::other("Existing or managed destination left unchanged");
    let json = raw.trim();
    let pairs = Unique::deserialize(&mut serde_json::Deserializer::from_str(json))
        .map_err(|_| blocked())?
        .0;
    let _: Value = serde_json::from_str(json).map_err(|_| blocked())?;
    if let Some((key, rest)) = path.split_first() {
        if let Some(value) = pairs.get(*key) {
            let inner = value.get();
            let at = inner.as_ptr() as usize - raw.as_ptr() as usize;
            let replacement = insert_json(inner, rest, entries)?;
            return Ok(format!(
                "{}{}{}",
                &raw[..at],
                replacement,
                &raw[at + inner.len()..]
            ));
        }
        let nested = insert_json("{}", rest, entries)?;
        return insert_json(
            raw,
            &[],
            &BTreeMap::from([(key.to_string(), serde_json::from_str(&nested)?)]),
        );
    }
    let mut additions = vec![];
    for (key, value) in entries {
        if let Some(old) = pairs.get(key) {
            if serde_json::from_str::<Value>(old.get())? != *value {
                return Err(blocked());
            }
        } else {
            additions.push(format!("{}:{}", serde_json::to_string(key)?, value))
        }
    }
    if additions.is_empty() {
        return Ok(raw.to_owned());
    }
    let end = raw.trim_end().len() - 1;
    Ok(format!(
        "{}{}{}{}",
        &raw[..end],
        if pairs.is_empty() { "" } else { "," },
        additions.join(","),
        &raw[end..]
    ))
}

// Preserve the exact bytes around an existing user hook array.
pub(super) fn append_hook(raw: &str, name: &str, entry: Value) -> io::Result<String> {
    let parse = |_| io::Error::other("Invalid hook file");
    let root = Unique::deserialize(&mut serde_json::Deserializer::from_str(raw)).map_err(parse)?;
    if let Some(hooks) = root.0.get("hooks") {
        let values = Unique::deserialize(&mut serde_json::Deserializer::from_str(hooks.get()))
            .map_err(parse)?;
        if let Some(old) = values.0.get(name) {
            let array = old.get();
            let current: Vec<&RawValue> = serde_json::from_str(array)?;
            let at = array.as_ptr() as usize - raw.as_ptr() as usize + array.len() - 1;
            return Ok(format!(
                "{}{}{}{}",
                &raw[..at],
                if current.is_empty() { "" } else { "," },
                entry,
                &raw[at..]
            ));
        }
    }
    insert_json(
        raw,
        &["hooks"],
        &BTreeMap::from([(name.into(), Value::Array(vec![entry]))]),
    )
}

struct Unique<'a>(BTreeMap<String, &'a RawValue>);
impl<'de> Deserialize<'de> for Unique<'de> {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Object;
        impl<'de> serde::de::Visitor<'de> for Object {
            type Value = Unique<'de>;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("an object")
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> Result<Self::Value, A::Error> {
                let mut pairs = BTreeMap::new();
                while let Some((k, v)) = map.next_entry::<String, &'de RawValue>()? {
                    if pairs.insert(k, v).is_some() {
                        return Err(serde::de::Error::custom("duplicate setting"));
                    }
                }
                Ok(Unique(pairs))
            }
        }
        d.deserialize_map(Object)
    }
}

pub fn private_target(home: &Path, target: &Path, checkout: &Path) -> io::Result<()> {
    let invalid = || io::Error::other("Unsafe client location left unchanged");
    if !target.is_absolute()
        || !home.is_absolute()
        || target
            .components()
            .any(|c| c == std::path::Component::ParentDir)
    {
        return Err(invalid());
    }
    for p in target.ancestors() {
        if p == home {
            break;
        }
        if p.starts_with(checkout) || fs::symlink_metadata(p).is_ok_and(|m| m.is_symlink()) {
            return Err(invalid());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn edits_preserve_format_and_refuse_conflicts_and_stale_review() {
        let raw = " { \"hooks\" : [1], \"env\" : { \"keep\": 42 } }\n";
        let entries = BTreeMap::from([("signal".into(), Value::from("local"))]);
        let changed = insert_json(raw, &["env"], &entries).unwrap();
        assert_eq!(changed.replace(",\"signal\":\"local\"", ""), raw);
        assert_eq!(insert_json(&changed, &["env"], &entries).unwrap(), changed);
        for bad in [
            r#"{"env":{"signal":"other"}}"#,
            r#"{"env":{},"env":{}}"#,
            r#"{"env":[]}"#,
        ] {
            assert!(insert_json(bad, &["env"], &entries).is_err());
        }
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("settings with spaces");
        fs::write(&file, raw).unwrap();
        let mut plan = Change::read(file.clone()).unwrap();
        plan.after = Some(changed);
        assert_eq!(fs::read_to_string(&file).unwrap(), raw);
        plan.write().unwrap();
        plan.restore().unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), raw);
        fs::write(&file, "newer").unwrap();
        assert!(plan.write().is_err() && plan.restore().is_err());
        assert_eq!(fs::read_to_string(&file).unwrap(), "newer");
    }
}
