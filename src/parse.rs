mod diagnostics;
mod envelope;
mod syslog;
use diagnostics::Selection;
pub use diagnostics::{Assessment, ParseIssue, ParserKind, ParsingDiagnostics};
mod logfmt;
mod profiles;
mod text;
use crate::cli::{Args, Format, Profile};
use serde::de::{self, DeserializeSeed, IgnoredAny, MapAccess, Visitor};
use serde_json::value::RawValue;
use std::{borrow::Cow, fmt};
use text::text_level;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub enum Level {
    Trace,
    Debug,
    Info,
    Warn,
    Error,
    Fatal,
    Unknown,
}
impl Level {
    pub const ALL: [Self; 7] = [
        Self::Trace,
        Self::Debug,
        Self::Info,
        Self::Warn,
        Self::Error,
        Self::Fatal,
        Self::Unknown,
    ];
    pub fn name(self) -> &'static str {
        [
            "trace", "debug", "info", "warn", "error", "fatal", "unknown",
        ][self as usize]
    }
    pub fn from_bytes(bytes: &[u8]) -> Self {
        for level in Self::ALL {
            if bytes.eq_ignore_ascii_case(level.name().as_bytes()) {
                return level;
            }
        }
        if bytes.eq_ignore_ascii_case(b"warning") {
            Self::Warn
        } else if bytes.eq_ignore_ascii_case(b"information")
            || bytes.eq_ignore_ascii_case(b"informational")
        {
            Self::Info
        } else if bytes.eq_ignore_ascii_case(b"critical") || bytes.eq_ignore_ascii_case(b"panic") {
            Self::Fatal
        } else {
            Self::Unknown
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Classification {
    pub level: Level,
    pub parse_failure: bool,
}
impl Classification {
    pub fn unknown() -> Self {
        Self {
            level: Level::Unknown,
            parse_failure: false,
        }
    }
}
pub struct Classifier {
    format: Format,
    field: Option<String>,
    path: Option<Vec<String>>,
    profile: Option<Profile>,
    envelope: Option<envelope::Decoder>,
}
impl Classifier {
    pub fn new(format: Format, field: String) -> Self {
        Self {
            format,
            field: Some(field),
            path: None,
            profile: None,
            envelope: None,
        }
    }
    pub fn from_args(args: &Args) -> Self {
        Self {
            format: args.input_format(),
            profile: args.profile,
            envelope: args.envelope.map(envelope::Decoder::new),
            field: args.level_field.clone(),
            path: args
                .level_path
                .as_deref()
                .map(|path| pointer_tokens(path).unwrap_or_default()),
        }
    }
    /// Compatibility API: skipped source metadata is represented as unknown.
    pub fn classify(&self, line: &[u8]) -> Classification {
        self.classify_record(line)
            .unwrap_or_else(Classification::unknown)
    }
    pub fn classify_record(&self, line: &[u8]) -> Option<Classification> {
        self.assess_record(line).map(|a| a.classification)
    }
    /// Classification plus bounded evidence, without storing raw input.
    pub fn reset_envelope(&self) {
        if let Some(decoder) = &self.envelope {
            decoder.reset();
        }
    }
    pub fn lost_envelope_record(&self) {
        if let Some(decoder) = &self.envelope {
            decoder.lost_record();
        }
    }
    pub fn assess_record(&self, line: &[u8]) -> Option<Assessment> {
        if let Some(decoder) = &self.envelope {
            return match decoder.decode(line) {
                Ok(Some(payload)) => self.assess_inner(&payload),
                Ok(None) => Some(Assessment {
                    classification: Classification::unknown(),
                    parser: ParserKind::Text,
                    issue: ParseIssue::None,
                }),
                Err(()) => Some(Assessment {
                    classification: Classification {
                        level: Level::Unknown,
                        parse_failure: true,
                    },
                    parser: ParserKind::Text,
                    issue: ParseIssue::None,
                }),
            };
        }
        self.assess_inner(line)
    }
    fn assess_inner(&self, line: &[u8]) -> Option<Assessment> {
        let line = trim_start(line);
        let parser = if self.format == Format::AppleUnified {
            ParserKind::Apple
        } else if self.profile.is_some() {
            ParserKind::Profile
        } else if self.path.is_some()
            || matches!(self.format, Format::Json | Format::Journal)
            || (self.format == Format::Auto && line.first() == Some(&b'{'))
        {
            ParserKind::Json
        } else if self.format == Format::Logfmt
            || (self.format == Format::Auto && logfmt::looks_like(line))
        {
            ParserKind::Logfmt
        } else if self.format == Format::Syslog
            || (self.format == Format::Auto && syslog::looks_like(line))
        {
            ParserKind::Syslog
        } else {
            ParserKind::Text
        };
        if matches!(parser, ParserKind::Syslog) {
            return Some(Assessment {
                classification: syslog::classify(line),
                parser,
                issue: ParseIssue::None,
            });
        }
        if matches!(parser, ParserKind::Text) {
            return Some(Assessment {
                classification: Classification {
                    level: text_level(line),
                    parse_failure: false,
                },
                parser,
                issue: ParseIssue::None,
            });
        }
        if matches!(parser, ParserKind::Logfmt) {
            let (classification, issue) = logfmt::classify(line, self.field.as_deref());
            return Some(Assessment {
                classification,
                parser,
                issue,
            });
        }
        let apple = matches!(parser, ParserKind::Apple);
        if apple && line.first() != Some(&b'{') {
            return None;
        }
        let selection = if std::str::from_utf8(line).is_ok() && valid_unicode_escapes(line) {
            json_selected(
                line,
                match self.format {
                    Format::AppleUnified => Some("messageType"),
                    Format::Journal => Some("PRIORITY"),
                    _ => self
                        .field
                        .as_deref()
                        .or_else(|| self.profile.map(Profile::field)),
                },
                self.path.as_deref(),
                self.format,
                self.profile,
                self.profile == Some(Profile::Serilog)
                    && self.field.is_none()
                    && self.path.is_none(),
            )
            .ok()
        } else {
            None
        };
        Some(match selection {
            Some(selected) => {
                if apple && selected.level.is_none() {
                    return None;
                }
                Assessment {
                    classification: selected.classification(),
                    parser,
                    issue: selected.issue,
                }
            }
            None => Assessment {
                classification: Classification {
                    level: Level::Unknown,
                    parse_failure: true,
                },
                parser,
                issue: ParseIssue::None,
            },
        })
    }
}
// serde's IgnoredAny validates JSON syntax but skips surrogate pairing in
// ignored strings. Validate escapes without allocating or parsing numbers into
// floats; large numeric values in ignored fields remain supported.
fn valid_unicode_escapes(mut bytes: &[u8]) -> bool {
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
fn trim_start(bytes: &[u8]) -> &[u8] {
    bytes.trim_ascii_start()
}
pub(crate) fn pointer_tokens(path: &str) -> Option<Vec<String>> {
    if path.len() > 1024 || !path.starts_with('/') {
        return None;
    }
    let parts: Vec<_> = path[1..].split('/').collect();
    if parts.len() > 16 {
        return None;
    }
    let mut result = Vec::with_capacity(parts.len());
    for part in parts {
        let mut decoded = String::new();
        let mut chars = part.chars();
        while let Some(c) = chars.next() {
            decoded.push(if c == '~' {
                match chars.next()? {
                    '0' => '~',
                    '1' => '/',
                    _ => return None,
                }
            } else {
                c
            });
        }
        result.push(decoded);
    }
    Some(result)
}

// A fixed allowlist avoids searching message/context fields for severity words.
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
fn field_index(key: &str, field: Option<&str>) -> Option<usize> {
    match field {
        Some(field) => (key == field).then_some(0),
        None => LEVEL_FIELDS.iter().position(|candidate| key == *candidate),
    }
}
struct LevelSeed<'a> {
    field: Option<&'a str>,
    path: Option<&'a [String]>,
    format: Format,
    profile: Option<Profile>,
    clef_default: bool,
}
impl<'de> DeserializeSeed<'de> for LevelSeed<'_> {
    type Value = Selection;
    fn deserialize<D: de::Deserializer<'de>>(
        self,
        deserializer: D,
    ) -> Result<Self::Value, D::Error> {
        deserializer.deserialize_map(self)
    }
}
impl<'de> Visitor<'de> for LevelSeed<'_> {
    type Value = Selection;
    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a JSON log object")
    }
    fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Self::Value, M::Error> {
        let mut found = None;
        let mut seen = 0u16;
        let mut clef_seen = 0u8;
        let mut clef_valid = 0u8;
        let mut issue = ParseIssue::None;
        while let Some(key) = map.next_key::<Cow<'de, str>>()? {
            let index = match self.path {
                Some(path) => path.first().filter(|field| **field == key).map(|_| 0),
                None => field_index(&key, self.field),
            };
            if let Some(index) = index {
                if seen & (1 << index) != 0 {
                    return Err(de::Error::custom("duplicate severity field"));
                }
                seen |= 1 << index;
                let raw: &RawValue = map.next_value()?;
                let value = if let Some(path) = self.path.filter(|path| path.len() > 1) {
                    Some(if raw.get().starts_with('{') {
                        let nested = json_selected(
                            raw.get().as_bytes(),
                            None,
                            Some(&path[1..]),
                            self.format,
                            self.profile,
                            false,
                        )
                        .map_err(de::Error::custom)?;
                        issue = nested.issue;
                        nested.level.unwrap_or(Level::Unknown)
                    } else {
                        Level::Unknown
                    })
                } else if self.format == Format::AppleUnified && raw.get() == "null" {
                    None
                } else {
                    let decode = |s: &str| match self.format {
                        Format::AppleUnified => apple_level(s.as_bytes()),
                        Format::Journal => match s.as_bytes() {
                            [n @ b'0'..=b'7'] => syslog::severity(n - b'0'),
                            _ => Level::Unknown,
                        },
                        _ => profiles::text(self.profile, s.as_bytes()),
                    };
                    Some(if let Ok(s) = serde_json::from_str::<&str>(raw.get()) {
                        decode(s)
                    } else if let Ok(s) = serde_json::from_str::<String>(raw.get()) {
                        decode(&s)
                    } else {
                        if issue != ParseIssue::Conflicting
                            && raw
                                .get()
                                .as_bytes()
                                .first()
                                .is_some_and(|b| b.is_ascii_digit() || *b == b'-')
                        {
                            issue = ParseIssue::Numeric;
                        }
                        profiles::number(self.profile, raw.get())
                    })
                };
                found = Some(match found {
                    Some(previous) if previous != value => {
                        issue = ParseIssue::Conflicting;
                        Some(Level::Unknown)
                    }
                    _ => value,
                });
            } else if self.clef_default && matches!(key.as_ref(), "@t" | "@m" | "@mt") {
                let bit = match key.as_ref() {
                    "@t" => 1,
                    "@m" => 2,
                    _ => 4,
                };
                if clef_seen & bit != 0 {
                    return Err(de::Error::custom("duplicate compact event field"));
                }
                clef_seen |= bit;
                let raw: &RawValue = map.next_value()?;
                if let Ok(value) = serde_json::from_str::<String>(raw.get()) {
                    if bit != 1 || text::iso_timestamp(value.as_bytes()) {
                        clef_valid |= bit;
                    }
                }
            } else {
                map.next_value::<IgnoredAny>()?;
            }
        }
        if found.is_none() && self.clef_default && clef_valid & 1 != 0 && clef_valid & 6 != 0 {
            return Ok(Selection {
                level: Some(Level::Info),
                issue,
            });
        }
        Ok(Selection {
            level: found.flatten(),
            issue,
        })
    }
}
fn apple_level(value: &[u8]) -> Level {
    for (name, level) in [
        (b"Default".as_slice(), Level::Info),
        (b"Info", Level::Info),
        (b"Debug", Level::Debug),
        (b"Error", Level::Error),
        (b"Fault", Level::Fatal),
    ] {
        if value.eq_ignore_ascii_case(name) {
            return level;
        }
    }
    Level::Unknown
}
fn json_selected(
    line: &[u8],
    field: Option<&str>,
    path: Option<&[String]>,
    format: Format,
    profile: Option<Profile>,
    clef_default: bool,
) -> Result<Selection, serde_json::Error> {
    let mut de = serde_json::Deserializer::from_slice(line);
    let level = LevelSeed {
        field,
        path,
        format,
        profile,
        clef_default,
    }
    .deserialize(&mut de)?;
    de.end()?;
    Ok(level)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn journal_uses_only_the_top_level_native_priority() {
        let classifier = Classifier::new(Format::Journal, String::new());
        for (priority, expected) in [
            ("0", Level::Fatal),
            ("1", Level::Fatal),
            ("2", Level::Fatal),
            ("3", Level::Error),
            ("4", Level::Warn),
            ("5", Level::Info),
            ("6", Level::Info),
            ("7", Level::Debug),
            ("8", Level::Unknown),
            ("03", Level::Unknown),
        ] {
            let record = format!(r#"{{"PRIORITY":"{priority}","MESSAGE":"ERROR","level":"info"}}"#);
            assert_eq!(classifier.classify(record.as_bytes()).level, expected);
        }
        for record in [
            r#"{"PRIORITY":3}"#,
            r#"{"PRIORITY":["3"]}"#,
            r#"{"MESSAGE":"ERROR"}"#,
        ] {
            assert_eq!(
                classifier.classify(record.as_bytes()),
                Classification::unknown()
            );
        }
        assert!(
            classifier
                .classify(br#"{"PRIORITY":"3","PRIORITY":"4"}"#)
                .parse_failure
        );
    }

    #[test]
    fn only_prefixes_set_text_severity() {
        for (line, expected) in [
            ("INFO an error occurred", Level::Info),
            ("[warning] slow", Level::Warn),
            ("2026-10-14T22:01:02.123Z ERROR failed", Level::Error),
            ("[2026-10-14T22:01:02+00:00] [FATAL] failed", Level::Fatal),
            ("ERROR: failed", Level::Error),
            ("message mentions ERROR", Level::Unknown),
            ("ERRORISH hello", Level::Unknown),
            ("[WARN]ish", Level::Unknown),
            ("", Level::Unknown),
        ] {
            assert_eq!(text_level(line.as_bytes()), expected, "{line}");
        }
    }
    #[test]
    fn json_is_validated_and_field_is_top_level() {
        let c = Classifier::new(Format::Json, "level".into());
        for (s, level, bad) in [
            (r#"{"message":"ERROR", "level":"info"}"#, Level::Info, false),
            (r#"{"nested":{"level":"ERROR"}}"#, Level::Unknown, false),
            (
                r#"{"level":"e\u0072ror","other":[1,{},true]}"#,
                Level::Error,
                false,
            ),
            (r#"{"level":50}"#, Level::Unknown, false),
            (r#"{"level":"ERROR","bad":}"#, Level::Unknown, true),
            (r#"{"level":"ERROR"} trailing"#, Level::Unknown, true),
            (r#"{"level":"ERROR","level":"INFO"}"#, Level::Unknown, true),
            (r#"[]"#, Level::Unknown, true),
        ] {
            assert_eq!(
                c.classify(s.as_bytes()),
                Classification {
                    level,
                    parse_failure: bad
                },
                "{s}"
            );
        }
        assert_eq!(
            Classifier::new(Format::Auto, "severity".into())
                .classify(br#" {"severity":"WARN"}"#)
                .level,
            Level::Warn
        );
    }
    #[test]
    fn invalid_json_and_encoding_never_fall_back() {
        let c = Classifier::new(Format::Auto, "level".into());
        assert!(c.classify(b"{ ERROR hello").parse_failure);
        assert!(
            c.classify(b"{\"level\":\"ERROR\",\"msg\":\"\xff\"}")
                .parse_failure
        );
        assert_eq!(c.classify(b"INFO \xff").level, Level::Info);
    }
    #[test]
    fn validates_surrogate_pairs_even_in_ignored_fields() {
        let classifier = Classifier::new(Format::Json, "level".into());
        for escape in [
            r"\uD800",
            r"\uDC00",
            r"\uD800\u0041",
            r"\uD800\uD800",
            r"\uD8",
            r"\uD800x",
        ] {
            let line = format!(r#"{{"level":"INFO","nested":[{{"message":"{escape}"}}]}}"#);
            let result = classifier.classify(line.as_bytes());
            assert_eq!(result.level, Level::Unknown, "{line}");
            assert!(result.parse_failure, "{line}");
        }
        for escape in [
            r"\uD83D\uDE00",
            r"\\uD800",
            r#"\"quoted\""#,
            r"\u0041",
            r"\\\uD83D\uDE00",
        ] {
            let line = format!(r#"{{"level":"INFO","message":"{escape}","large":1e400}}"#);
            let result = classifier.classify(line.as_bytes());
            assert_eq!(result.level, Level::Info, "{line}");
            assert!(!result.parse_failure, "{line}");
        }
    }
}
