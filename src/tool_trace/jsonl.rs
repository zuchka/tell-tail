//! Shared framing only. Each reader chooses its own deserialization allowlist.
use serde::de::DeserializeOwned;
pub const MAX_LINE: usize = 1024 * 1024;
pub fn lines(data: &[u8]) -> impl Iterator<Item = (u64, &[u8])> {
    data.split_inclusive(|&b| b == b'\n')
        .scan(0, |offset, line| {
            let start = *offset;
            *offset += line.len() as u64;
            Some((start, line.strip_suffix(b"\n").unwrap_or(line)))
        })
}
pub fn decode<T: DeserializeOwned>(line: &[u8]) -> Option<T> {
    if line.is_empty() || line.len() > MAX_LINE {
        return None;
    }
    serde_json::from_slice(line).ok()
}
