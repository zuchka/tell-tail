//! Bounded reads from a configured local dashboard.
use std::time::Duration;
pub(crate) fn response_json(port: u16, path: &str) -> Option<serde_json::Value> {
    collector_json(port, path, None)
}
pub(crate) fn collector_json(
    port: u16,
    path: &str,
    chat: Option<&str>,
) -> Option<serde_json::Value> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(1)))
        .proxy(None)
        .max_redirects(0)
        .max_response_header_size(8192)
        .build()
        .into();
    let mut request = agent.get(format!("http://127.0.0.1:{port}{path}"));
    if let Some(chat) = chat {
        request = request.header("x-tell-tail-thread", chat);
    }
    let mut response = request.call().ok()?;
    if !response.status().is_success() {
        return None;
    }
    let body = response
        .body_mut()
        .with_config()
        .limit(64 * 1024)
        .read_to_string()
        .ok()?;
    serde_json::from_str(&body).ok()
}
