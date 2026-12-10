use super::{Selection, field_index, severity_from_bytes, severity_from_number};
use crate::event::Severity;
use serde::de::IgnoredAny;

pub(super) fn looks_like(line: &[u8]) -> bool {
    line.iter()
        .position(|b| b.is_ascii_whitespace() || *b == b'=')
        .is_some_and(|end| end > 0 && line[end] == b'=' && valid_key(&line[..end]))
}

fn valid_key(key: &[u8]) -> bool {
    !key.is_empty()
        && key
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || b"_.-/@".contains(b))
}

pub(super) fn classify(line: &[u8]) -> Severity {
    match parse(line) {
        Ok(selected) => selected.severity(),
        Err(()) => Severity::Unknown,
    }
}

fn parse(mut line: &[u8]) -> Result<Selection, ()> {
    std::str::from_utf8(line).map_err(|_| ())?;
    let mut found = None;
    let mut seen = 0u16;
    while !line.is_empty() {
        let end = line
            .iter()
            .position(|b| b.is_ascii_whitespace() || *b == b'=')
            .ok_or(())?;
        if line[end] != b'=' || !valid_key(&line[..end]) {
            return Err(());
        }
        let key = std::str::from_utf8(&line[..end]).map_err(|_| ())?;
        line = &line[end + 1..];
        let quoted = line.first() == Some(&b'"');
        let end = if quoted {
            let mut at = 1;
            loop {
                match line.get(at) {
                    Some(b'"') => break at + 1,
                    Some(b'\\') => at += 2,
                    Some(_) => at += 1,
                    None => return Err(()),
                }
            }
        } else {
            line.iter()
                .position(u8::is_ascii_whitespace)
                .unwrap_or(line.len())
        };
        let raw = &line[..end];
        if quoted {
            serde_json::from_slice::<IgnoredAny>(raw).map_err(|_| ())?;
            if !super::valid_unicode_escapes(raw) {
                return Err(());
            }
        } else if raw.contains(&b'"') || raw.contains(&b'=') {
            return Err(());
        }
        if let Some(index) = field_index(key) {
            if seen & (1 << index) != 0 {
                return Err(());
            }
            seen |= 1 << index;
            let level = if quoted {
                if let Ok(value) = serde_json::from_slice::<&str>(raw) {
                    severity_from_bytes(value.as_bytes())
                } else {
                    severity_from_bytes(
                        serde_json::from_slice::<String>(raw)
                            .map_err(|_| ())?
                            .as_bytes(),
                    )
                }
            } else if let Ok(n) = std::str::from_utf8(raw).unwrap_or("").parse::<i64>() {
                severity_from_number(key, n)
            } else {
                severity_from_bytes(raw)
            };
            found = Some(match found {
                Some(previous) if previous != level => Severity::Unknown,
                _ => level,
            });
        }
        line = &line[end..];
        if !line.is_empty() && !line[0].is_ascii_whitespace() {
            return Err(());
        }
        line = line.trim_ascii_start();
    }
    Ok(Selection { level: found })
}
