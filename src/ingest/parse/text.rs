use super::severity_from_bytes;
use crate::event::Severity;

const HEADER_BYTES: usize = 512;

pub(super) fn text_level(line: &[u8]) -> Severity {
    let header = &line[..line.len().min(HEADER_BYTES)];
    if !header.contains(&0x1b) {
        return plain_level(line);
    }
    let mut clean = [0u8; HEADER_BYTES + 1];
    let mut output = 0;
    let mut input = 0;
    while input < header.len() {
        if header[input] == 0x1b {
            if header.get(input + 1) != Some(&b'[') {
                return Severity::Unknown;
            }
            let start = input + 2;
            let Some(end) = header[start..].iter().take(32).position(|&b| b == b'm') else {
                return Severity::Unknown;
            };
            if !header[start..start + end]
                .iter()
                .all(|b| b.is_ascii_digit() || matches!(b, b';' | b':'))
            {
                return Severity::Unknown;
            }
            input = start + end + 1;
        } else {
            clean[output] = header[input];
            output += 1;
            input += 1;
        }
    }
    if line.len() > header.len() {
        clean[output] = b'!';
        output += 1;
    }
    plain_level(&clean[..output])
}

fn plain_level(line: &[u8]) -> Severity {
    let mut line = line.trim_ascii_start();
    let mut timestamp_end = line
        .iter()
        .position(u8::is_ascii_whitespace)
        .unwrap_or(line.len());
    if line.starts_with(b"[") {
        if let Some(end) = line.iter().take(44).position(|&b| b == b']') {
            if iso_timestamp(&line[1..end])
                && line.get(end + 1).is_some_and(u8::is_ascii_whitespace)
            {
                line = line[end + 1..].trim_ascii_start();
            }
        }
    } else {
        if timestamp_end == 10 && line.get(10) == Some(&b' ') {
            timestamp_end = line[11..]
                .iter()
                .position(u8::is_ascii_whitespace)
                .map_or(line.len(), |i| i + 11);
        }
        if iso_timestamp(&line[..timestamp_end]) {
            line = line[timestamp_end..].trim_ascii_start();
        }
    }
    if let Some(bracketed) = line.strip_prefix(b"[") {
        let Some(end) = bracketed.iter().take(16).position(|&b| b == b']') else {
            return Severity::Unknown;
        };
        let after = &bracketed[end + 1..];
        if !after.is_empty() && !after[0].is_ascii_whitespace() {
            return Severity::Unknown;
        }
        severity_from_bytes(&bracketed[..end])
    } else {
        let end = line
            .iter()
            .position(|b| b.is_ascii_whitespace() || *b == b':')
            .unwrap_or(line.len());
        severity_from_bytes(&line[..end])
    }
}

pub(super) fn iso_timestamp(bytes: &[u8]) -> bool {
    let b = bytes
        .strip_prefix(b"[")
        .and_then(|s| s.strip_suffix(b"]"))
        .unwrap_or(bytes);
    b.len() >= 19
        && b.len() <= 40
        && b[4] == b'-'
        && b[7] == b'-'
        && matches!(b[10], b'T' | b't' | b' ')
        && b[13] == b':'
        && b[16] == b':'
        && [0, 1, 2, 3, 5, 6, 8, 9, 11, 12, 14, 15, 17, 18]
            .iter()
            .all(|&i| b[i].is_ascii_digit())
        && b[19..]
            .iter()
            .all(|b| b.is_ascii_digit() || b".,Zz+-:".contains(b))
}
