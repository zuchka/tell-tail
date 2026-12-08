//! Pi discovers a single user extension on startup and reload.
use super::{clients::Client, *};
use crate::{project::agents::pi_home, tool_trace::agent::Agent};
pub fn read(root: &Path, home: &Path) -> io::Result<Client> {
    Client::read(
        Agent::Pi,
        pi_home(home).join("extensions/tell-tail.ts"),
        root,
    )
}
pub fn settings(client: &Client, _inspect: bool) -> io::Result<String> {
    if client.original().is_some() {
        return Err(io::Error::other("Existing Pi extension left unchanged"));
    }
    Ok(include_str!("pi.ts").replace(
        "__GRANT_PATH__",
        &serde_json::to_string(client.grant_path())?,
    ))
}
// Forward only new, validated results, and only to an already opted-in
// live observer. Both deliveries then share the receiver's private call key.
pub(crate) fn reconcile(events: &[crate::tool_trace::bridge::Event]) -> bool {
    let Ok(paths) = Paths::discover() else {
        return false;
    };
    let Ok(grant) =
        crate::tool_trace::bridge::Grant::read(&paths.root.join("trace.agents"), Agent::Pi)
    else {
        return false;
    };
    let client: ureq::Agent = ureq::Agent::config_builder()
        .proxy(None)
        .max_redirects(0)
        .timeout_global(Some(Duration::from_millis(150)))
        .build()
        .into();
    let until = Instant::now() + Duration::from_millis(250);
    for event in events {
        let Ok(body) = serde_json::to_vec(event) else {
            return true;
        };
        if Instant::now() > until
            || client
                .post(format!(
                    "http://127.0.0.1:{}/v1/agents/pi/session",
                    grant.port
                ))
                .content_type("application/json")
                .header("x-tell-tail-probe-key", &grant.token)
                .send(&body)
                .is_err()
        {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tool_trace::service::clients::transaction;
    #[test]
    fn install_toggle_remove_and_preserve_other_extensions() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let file = root.join("pi home/extensions/tell-tail.ts");
        let read = || Client::at(root, Agent::Pi, file.clone(), 1234).unwrap();
        let c = read();
        let source = settings(&c, false).unwrap();
        assert!(!source.contains(&c.grant.token));
        for inspect in [false, true, true, false] {
            transaction(&read().plan(Some(source.clone()), inspect).unwrap(), || {
                Ok(())
            })
            .unwrap();
            assert_eq!(read().grant.inspect, inspect);
        }
        let other = file.with_file_name("other.ts");
        fs::write(&other, "existing").unwrap();
        transaction(&read().plan(None, false).unwrap(), || Ok(())).unwrap();
        assert!(!file.exists());
        assert_eq!(fs::read_to_string(&other).unwrap(), "existing");
        fs::write(file.clone(), "user owned").unwrap();
        assert!(settings(&read(), false).is_err());
    }
}
