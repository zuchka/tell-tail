//! Read-only OpenCode v2 discovery. Never start, change or stop a service.
pub(crate) mod reader;
use super::{agents::opencode_service, scope::Project};
use base64::prelude::{BASE64_STANDARD, Engine as _};
use serde_json::Value;
use std::{
    io::{self, BufRead, Read},
    os::unix::fs::MetadataExt,
    path::Path,
    sync::mpsc::{self, Receiver},
    time::Duration,
};

#[derive(serde::Deserialize)]
struct Registration {
    url: String,
    pid: u32,
    password: String,
    version: String,
}

pub(crate) struct Service {
    client: ureq::Agent,
    base: String,
    auth: String,
    pub project: String,
}
fn invalid() -> io::Error {
    io::Error::other("OpenCode service unavailable or incompatible")
}
fn client(seconds: u64) -> ureq::Agent {
    ureq::Agent::config_builder()
        .proxy(None)
        .max_redirects(0)
        .max_response_header_size(8192)
        .timeout_connect(Some(Duration::from_secs(1)))
        .timeout_recv_response(Some(Duration::from_secs(2)))
        .timeout_global(Some(Duration::from_secs(seconds)))
        .build()
        .into()
}
impl Service {
    pub fn open(home: &Path, root: &Path) -> io::Result<Self> {
        let path = opencode_service(home);
        let meta = path.symlink_metadata()?;
        if !meta.is_file()
            || meta.mode() & 0o077 != 0
            || meta.len() > 4096
            || meta.uid() != home.metadata()?.uid()
        {
            return Err(invalid());
        }
        let mut bytes = vec![];
        let file = crate::platform::open_regular(&path)?;
        if file.metadata()?.ino() != meta.ino() || file.metadata()?.dev() != meta.dev() {
            return Err(invalid());
        }
        file.take(4097).read_to_end(&mut bytes)?;
        let r: Registration = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
        let port = r
            .url
            .trim_end_matches('/')
            .strip_prefix("http://127.0.0.1:")
            .and_then(|s| s.parse::<u16>().ok())
            .filter(|n| *n != 0)
            .ok_or_else(invalid)?;
        if !r.version.starts_with("2.") || r.password.is_empty() || r.pid == 0 {
            return Err(invalid());
        }
        let mut service = Self {
            client: client(1),
            base: format!("http://127.0.0.1:{port}"),
            auth: format!(
                "Basic {}",
                BASE64_STANDARD.encode(format!("opencode:{}", r.password))
            ),
            project: String::new(),
        };
        let info = service.get("/api/info", &[])?;
        if info["pid"] != r.pid || info["version"] != r.version {
            return Err(invalid());
        }
        let location = service.get(
            "/api/location",
            &[("location[directory]", root.to_str().ok_or_else(invalid)?)],
        )?;
        let reported = Path::new(location["directory"].as_str().ok_or_else(invalid)?);
        if Project::at(root).is_none() || Project::at(root) != Project::at(reported) {
            return Err(invalid());
        }
        service.project = location["project"]["id"]
            .as_str()
            .filter(|s| !s.is_empty() && s.len() <= 256)
            .ok_or_else(invalid)?
            .into();
        Ok(service)
    }
    pub fn get(&self, path: &str, params: &[(&str, &str)]) -> io::Result<Value> {
        let mut req = self
            .client
            .get(format!("{}{path}", self.base))
            .header("authorization", &self.auth);
        for (k, v) in params {
            req = req.query(*k, *v)
        }
        let mut response = req.call().map_err(|_| invalid())?;
        if !response.status().is_success() {
            return Err(invalid());
        }
        let body = response
            .body_mut()
            .with_config()
            .limit(512 * 1024)
            .read_to_vec()
            .map_err(|_| invalid())?;
        serde_json::from_slice(&body).map_err(|_| invalid())
    }
    // Treat the cross-project stream as invalidation only. No raw frame or
    // session ID can leave this worker. Re-read scoped state after each wake.
    pub fn subscribe(&self) -> io::Result<Receiver<()>> {
        let mut req = client(3600)
            .get(format!("{}/api/event", self.base))
            .header("authorization", &self.auth)
            .header("accept", "text/event-stream");
        for name in [
            "session.tool.called",
            "session.tool.progress",
            "session.tool.success",
            "session.tool.failed",
            "session.execution.interrupted",
            "session.forked",
            "session.retry.scheduled",
        ] {
            req = req.query("types", name)
        }
        let (tx, rx) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("opencode-events".into())
            .spawn(move || {
                let Ok(mut response) = req.call() else { return };
                if response.status() != 200
                    || !response
                        .headers()
                        .get("content-type")
                        .and_then(|h| h.to_str().ok())
                        .is_some_and(|s| s.starts_with("text/event-stream"))
                {
                    return;
                }
                let mut stream = io::BufReader::new(response.body_mut().as_reader());
                let mut bytes = vec![];
                let mut connected = false;
                loop {
                    bytes.clear();
                    if !matches!(
                        stream
                            .by_ref()
                            .take(512 * 1024)
                            .read_until(b'\n', &mut bytes),
                        Ok(1..)
                    ) || !bytes.ends_with(b"\n")
                    {
                        break;
                    }
                    if let Some(data) = bytes.strip_prefix(b"data:") {
                        let Ok(event) = serde_json::from_slice::<Value>(data) else {
                            break;
                        };
                        if !connected && event["type"] != "server.connected" {
                            break;
                        }
                        connected = true;
                    } else if !bytes.starts_with(b":") {
                        continue;
                    }
                    if matches!(tx.try_send(()), Err(mpsc::TrySendError::Disconnected(_))) {
                        break;
                    }
                }
            })?;
        Ok(rx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "requires a disposable OpenCode 2 service"]
    fn registered_service_proves_location_and_authenticated_stream() {
        let home = std::path::PathBuf::from(std::env::var_os("TELL_TAIL_TEST_OC_HOME").unwrap());
        let root = home.join("project").canonicalize().unwrap();
        let service = Service::open(&home, &root).unwrap();
        let rx = service.subscribe().unwrap();
        rx.recv_timeout(Duration::from_secs(3)).unwrap();
    }
}
