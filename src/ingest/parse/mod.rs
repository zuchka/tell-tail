//! Zero-allocation severity classification across text, JSON, logfmt, and syslog
//! plus multiline stack-trace grouping. Core classifier salvaged from Tell-Tail v0.7 (MIT).

mod logfmt;
pub mod multiline;
mod syslog;
mod text;

use crate::event::Severity;
use serde::de::{self, DeserializeSeed, IgnoredAny, MapAccess, Visitor};
use serde_json::value::RawValue;
use std::{borrow::Cow, fmt};

pub fn severity_from_bytes(bytes: &[u8]) -> Severity {
    if bytes.eq_ignore_ascii_case(b"trace") {
        Severity::Trace
    } else if bytes.eq_ignore_ascii_case(b"debug") {
        Severity::Debug
    } else if bytes.eq_ignore_ascii_case(b"info")
        || bytes.eq_ignore_ascii_case(b"information")
        || bytes.eq_ignore_ascii_case(b"informational")
    {
        Severity::Info
    } else if bytes.eq_ignore_ascii_case(b"warn") || bytes.eq_ignore_ascii_case(b"warning") {
        Severity::Warn
    } else if bytes.eq_ignore_ascii_case(b"error") || bytes.eq_ignore_ascii_case(b"err") {
        Severity::Error
    } else if bytes.eq_ignore_ascii_case(b"fatal")
        || bytes.eq_ignore_ascii_case(b"critical")
        || bytes.eq_ignore_ascii_case(b"panic")
    {
        Severity::Fatal
    } else {
        Severity::Unknown
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Classification {
    pub level: Severity,
    pub parse_failure: bool,
}

#[derive(Clone, Copy, Default)]
pub(super) struct Selection {
    pub level: Option<Severity>,
}

impl Selection {
    pub fn classification(self) -> Classification {
        Classification {
            level: self.level.unwrap_or(Severity::Unknown),
            parse_failure: false,
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Classifier;

impl Classifier {
    pub fn classify(&self, line: &[u8]) -> Classification {
        let line = line.trim_ascii_start();
        if syslog::looks_like(line) {
            return syslog::classify(line);
        }
        if line.first() == Some(&b'{') {
            let selection = if std::str::from_utf8(line).is_ok() && valid_unicode_escapes(line) {
                json_selected(line).ok()
            } else {
                None
            };
            return match selection {
                Some(selected) => selected.classification(),
                None => Classification {
                    level: Severity::Unknown,
                    parse_failure: true,
                },
            };
        }
        if logfmt::looks_like(line) {
            return logfmt::classify(line);
        }
        Classification {
            level: text::text_level(line),
            parse_failure: false,
        }
    }
}

pub(super) fn valid_unicode_escapes(mut bytes: &[u8]) -> bool {
    fn hex(bytes: &[u8]) -> Option<u16> {
        bytes.get(..4)?.iter().try_fold(0, |value, &digit| {
            let digit = (digit as char).to_digit(16)? as u16;
            Some(value * 16 + digit)
        })
    }
    while let Some(index) = memchr::memchr(b'\\', bytes) {
        bytes = &bytes[index + 1..];
        if bytes.first() != Some(&b'u') {
            bytes = bytes.get(1..).unwrap_or_default();
            continue;
        }
        let Some(code) = hex(&bytes[1..]) else {
            return false;
        };
        bytes = &bytes[5..];
        if (0xD800..=0xDBFF).contains(&code) {
            let Some(low) = bytes.strip_prefix(b"\\u").and_then(hex) else {
                return false;
            };
            if !(0xDC00..=0xDFFF).contains(&low) {
                return false;
            }
            bytes = &bytes[6..];
        } else if (0xDC00..=0xDFFF).contains(&code) {
            return false;
        }
    }
    true
}

const LEVEL_FIELDS: &[&str] = &[
    "level",
    "severity",
    "levelname",
    "Level",
    "log.level",
    "severityText",
    "SeverityText",
    "levelno",
    "severityNumber",
];

pub(super) fn field_index(key: &str) -> Option<usize> {
    LEVEL_FIELDS.iter().position(|candidate| key == *candidate)
}

struct LevelSeed;

impl<'de> DeserializeSeed<'de> for LevelSeed {
    type Value = Selection;
    fn deserialize<D: de::Deserializer<'de>>(
        self,
        deserializer: D,
    ) -> Result<Self::Value, D::Error> {
        deserializer.deserialize_map(self)
    }
}

impl<'de> Visitor<'de> for LevelSeed {
    type Value = Selection;
    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a JSON log object")
    }
    fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Self::Value, M::Error> {
        let mut found = None;
        let mut seen = 0u16;
        while let Some(key) = map.next_key::<Cow<'de, str>>()? {
            if let Some(index) = field_index(&key) {
                if seen & (1 << index) != 0 {
                    return Err(de::Error::custom("duplicate severity field"));
                }
                seen |= 1 << index;
                let raw: &RawValue = map.next_value()?;
                let value = if let Ok(s) = serde_json::from_str::<&str>(raw.get()) {
                    severity_from_bytes(s.as_bytes())
                } else if let Ok(s) = serde_json::from_str::<String>(raw.get()) {
                    severity_from_bytes(s.as_bytes())
                } else {
                    Severity::Unknown
                };
                found = Some(match found {
                    Some(previous) if previous != value => Severity::Unknown,
                    _ => value,
                });
            } else {
                map.next_value::<IgnoredAny>()?;
            }
        }
        Ok(Selection { level: found })
    }
}

fn json_selected(line: &[u8]) -> Result<Selection, serde_json::Error> {
    let mut de = serde_json::Deserializer::from_slice(line);
    let level = LevelSeed.deserialize(&mut de)?;
    de.end()?;
    Ok(level)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_classifies_text_json_logfmt_and_syslog() {
        let c = Classifier;
        assert_eq!(
            c.classify(b"2026-12-08T10:00:00Z ERROR timeout").level,
            Severity::Error
        );
        assert_eq!(
            c.classify(br#"{"level":"warn","msg":"slow"}"#).level,
            Severity::Warn
        );
        assert_eq!(c.classify(b"level=fatal msg=crash").level, Severity::Fatal);
        assert_eq!(
            c.classify(b"<11>1 2026-12-08T10:00:00Z host app - - - fail")
                .level,
            Severity::Error
        );
        assert!(
            c.classify(br#"{"level":"INFO","bad":"\uD800"}"#)
                .parse_failure
        );
    }
}
