//! Deterministic linear-time secret scrubber run at ingest and copy/export
//! boundaries. Preserves command/diff/error readability while stripping
//! credentials before anything hits SQLite, FTS5, or clipboard output.

use crate::event::{Blob, MAX_BLOB_BYTES, RawBlob, sanitize_multiline};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ScrubStats {
    pub redactions: usize,
}

/// Known high-confidence secret token prefixes.
const TOKEN_PREFIXES: &[(&str, &str)] = &[
    ("sk-ant-", "anthropic_key"),
    ("sk-proj-", "openai_key"),
    ("sk-live-", "api_key"),
    ("sk-test-", "api_key"),
    ("sk-or-v1-", "openrouter_key"),
    ("sk-", "api_key"),
    ("sk_live_", "stripe_key"),
    ("sk_test_", "stripe_key"),
    ("rk_live_", "stripe_key"),
    ("whsec_", "stripe_webhook"),
    ("sbp_", "supabase_token"),
    ("sb_secret_", "supabase_secret"),
    ("SG.", "sendgrid_key"),
    ("sq0atp-", "square_token"),
    ("sq0csp-", "square_secret"),
    ("shpat_", "shopify_token"),
    ("shpss_", "shopify_secret"),
    ("ghp_", "github_token"),
    ("gho_", "github_token"),
    ("ghu_", "github_token"),
    ("ghs_", "github_token"),
    ("ghr_", "github_token"),
    ("github_pat_", "github_token"),
    ("glpat-", "gitlab_token"),
    ("xoxb-", "slack_token"),
    ("xoxp-", "slack_token"),
    ("xoxa-", "slack_token"),
    ("xoxr-", "slack_token"),
    ("xoxs-", "slack_token"),
    ("AKIA", "aws_access_key"),
    ("ASIA", "aws_access_key"),
    ("AIza", "google_api_key"),
    ("npm_", "npm_token"),
    ("pypi-", "pypi_token"),
    ("hf_", "hf_token"),
    ("r8_", "replicate_token"),
    ("dapi", "databricks_token"),
    ("eyJ", "jwt"),
];

/// Assignment / flag keys whose values must be redacted.
/// Note: deliberately excludes `pwd` (Unix working directory path!) to avoid
/// nuking real file paths during debugging.
const SENSITIVE_KEYS: &[&str] = &[
    "api_key",
    "apikey",
    "secret",
    "secret_key",
    "access_token",
    "refresh_token",
    "auth_token",
    "bearer_token",
    "private_key",
    "client_secret",
    "password",
    "passwd",
    "token",
    "database_url",
    "db_password",
    "aws_secret_access_key",
    "openai_api_key",
    "anthropic_api_key",
    "x-api-key",
    "x-auth-token",
    "x-tell-tail-probe-key",
    "authorization",
    "cookie",
    "set-cookie",
    "tt_session",
    "session_token",
    "api_secret",
    "secret_access_key",
];

pub fn scrub_text(input: &str) -> (String, ScrubStats) {
    let mut stats = ScrubStats::default();
    let step1 = redact_pem_blocks(input, &mut stats);
    let step2 = redact_url_credentials(&step1, &mut stats);
    let step3 = redact_auth_headers(&step2, &mut stats);
    let step4 = redact_key_value_secrets(&step3, &mut stats);
    let step5 = redact_token_prefixes(&step4, &mut stats);
    let step6 = redact_high_entropy_values(&step5, &mut stats);
    (step6, stats)
}

pub fn scrub_and_hash_blob(raw: &RawBlob) -> (Blob, ScrubStats) {
    let bytes_original = raw.content.len();
    let (sanitized, truncated) = sanitize_multiline(&raw.content, MAX_BLOB_BYTES);
    let (scrubbed, stats) = scrub_text(&sanitized);
    let mut hasher = blake3::Hasher::new();
    hasher.update(raw.kind.as_str().as_bytes());
    hasher.update(&[0]);
    hasher.update(scrubbed.as_bytes());
    let id = hasher.finalize().to_hex()[..32].to_string();
    (
        Blob {
            id,
            kind: raw.kind,
            content: scrubbed,
            truncated,
            bytes_original,
        },
        stats,
    )
}

fn is_token_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b'+' | b'/' | b'=')
}

fn redact_pem_blocks(input: &str, stats: &mut ScrubStats) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find("-----BEGIN ") {
        out.push_str(&rest[..start]);
        let after = &rest[start..];
        // Bound header inspection to the closing `-----` of THIS `-----BEGIN ...-----` marker
        // (and disallow newlines or JSON-escaped `\n`) so a public `-----BEGIN CERTIFICATE-----`
        // inside either raw text or JSON strings never swallows text up to a later private key!
        let header_end = after[11..].find("-----").map(|k| 11 + k + 5);
        let header_slice = header_end.map(|e| &after[..e]).filter(|h| {
            !h.contains('\n') && !h.contains('\r') && !h.contains("\\n") && !h.contains("\\r")
        });
        if let Some(hdr) = header_slice
            && hdr.ends_with("PRIVATE KEY-----")
        {
            let body = &after[hdr.len()..];
            if let Some(end_pos) = body.find("-----END ") {
                let tail = &body[end_pos..];
                let end_line = tail[9..].find("-----").map(|k| 9 + k + 5);
                let advance = hdr.len() + end_pos + end_line.unwrap_or(tail.len());
                out.push_str("[REDACTED:pem_private_key]");
                stats.redactions += 1;
                rest = &after[advance..];
                continue;
            } else {
                // Truncated PEM private key still gets wiped to EOF.
                out.push_str("[REDACTED:pem_private_key]");
                stats.redactions += 1;
                return out;
            }
        }
        out.push_str("-----BEGIN ");
        rest = &after["-----BEGIN ".len()..];
    }
    out.push_str(rest);
    out
}

fn redact_url_credentials(input: &str, stats: &mut ScrubStats) -> String {
    let mut out = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if let Some(rel) = input[i..].find("://") {
            let scheme_end = i + rel + 3;
            out.push_str(&input[i..scheme_end]);
            i = scheme_end;
            // Scan authority up to whitespace, '/', '?', '#', quote, or end.
            let mut auth_end = i;
            while auth_end < bytes.len()
                && !matches!(
                    bytes[auth_end],
                    b' ' | b'\t' | b'\n' | b'\r' | b'/' | b'?' | b'#' | b'"' | b'\'' | b')' | b'>'
                )
            {
                auth_end += 1;
            }
            let authority = &input[i..auth_end];
            if let Some(at) = authority.rfind('@') {
                let userinfo = &authority[..at];
                if let Some(colon) = userinfo.find(':') {
                    out.push_str(&userinfo[..=colon]);
                    out.push_str("[REDACTED:url_password]@");
                    out.push_str(&authority[at + 1..]);
                    stats.redactions += 1;
                    i = auth_end;
                    continue;
                }
            }
            out.push_str(authority);
            i = auth_end;
        } else {
            out.push_str(&input[i..]);
            break;
        }
    }
    out
}

fn redact_auth_headers(input: &str, stats: &mut ScrubStats) -> String {
    let mut out = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let rem = &input[i..];
        let matched = ["Bearer ", "bearer ", "Basic ", "basic ", "Token ", "token "]
            .iter()
            .find(|p| rem.starts_with(**p));
        if let Some(prefix) = matched {
            let boundary_ok = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
            let after_start = i + prefix.len();
            if boundary_ok && after_start < bytes.len() && is_token_char(bytes[after_start]) {
                let mut end = after_start;
                while end < bytes.len() && is_token_char(bytes[end]) {
                    end += 1;
                }
                if end - after_start >= 8 && !input[after_start..end].starts_with("[REDACTED") {
                    out.push_str(prefix);
                    out.push_str("[REDACTED:auth_header]");
                    stats.redactions += 1;
                    i = end;
                    continue;
                }
            }
        }
        let ch = rem.chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn redact_key_value_secrets(input: &str, stats: &mut ScrubStats) -> String {
    let mut out = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        // Detect `curl -u user:pass` / `--user user:pass` basic-auth CLI flags.
        if let Some(flag_len) = match_basic_user_flag(bytes, i) {
            let mut val_start = i + flag_len;
            while val_start < bytes.len() && bytes[val_start] == b' ' {
                val_start += 1;
            }
            if val_start < bytes.len() {
                let quote = matches!(bytes[val_start], b'"' | b'\'').then_some(bytes[val_start]);
                let inner_start = if quote.is_some() {
                    val_start + 1
                } else {
                    val_start
                };
                let mut inner_end = inner_start;
                if let Some(q) = quote {
                    while inner_end < bytes.len() && bytes[inner_end] != q {
                        inner_end += 1;
                    }
                } else {
                    while inner_end < bytes.len()
                        && !matches!(bytes[inner_end], b' ' | b'\t' | b'\n' | b'\r' | b';')
                    {
                        inner_end += 1;
                    }
                }
                let cred = &input[inner_start..inner_end];
                if let Some(colon) = cred.find(':') {
                    let pass = &cred[colon + 1..];
                    if pass.len() >= 4 && !pass.starts_with('$') && !pass.starts_with("[REDACTED") {
                        out.push_str(&input[i..inner_start + colon + 1]);
                        out.push_str("[REDACTED:secret]");
                        if let Some(q) = quote
                            && inner_end < bytes.len()
                            && bytes[inner_end] == q
                        {
                            out.push(q as char);
                            i = inner_end + 1;
                        } else {
                            i = inner_end;
                        }
                        stats.redactions += 1;
                        continue;
                    }
                }
            }
        }

        // Detect key=value, "key": "value", key: value, or `--key value` CLI flags.
        if bytes[i].is_ascii_alphabetic() || bytes[i] == b'_' {
            let key_start = i;
            let mut key_end = i;
            while key_end < bytes.len()
                && (bytes[key_end].is_ascii_alphanumeric() || matches!(bytes[key_end], b'_' | b'-'))
            {
                key_end += 1;
            }
            let key = &input[key_start..key_end];
            if is_sensitive_key(key) {
                let mut pos = key_end;
                let quote_before = if key_start > 0 && matches!(bytes[key_start - 1], b'"' | b'\'')
                {
                    Some(bytes[key_start - 1])
                } else {
                    None
                };
                let is_long_cli_flag = key_start >= 2
                    && bytes[key_start - 1] == b'-'
                    && bytes[key_start - 2] == b'-'
                    && (key_start == 2
                        || bytes[key_start - 3].is_ascii_whitespace()
                        || matches!(bytes[key_start - 3], b'"' | b'\'' | b'(' | b';'));
                let escaped_json_key =
                    key_start >= 2 && bytes[key_start - 1] == b'"' && bytes[key_start - 2] == b'\\';
                if escaped_json_key
                    && pos + 1 < bytes.len()
                    && bytes[pos] == b'\\'
                    && bytes[pos + 1] == b'"'
                {
                    pos += 2;
                } else if let Some(q) = quote_before
                    && pos < bytes.len()
                    && bytes[pos] == q
                {
                    pos += 1;
                }
                let space_start = pos;
                while pos < bytes.len() && bytes[pos] == b' ' {
                    pos += 1;
                }

                // Space-separated sensitive CLI flag: `--password MySecret`, `--api-key ...`.
                let is_space_flag_sep = is_long_cli_flag
                    && pos > space_start
                    && pos < bytes.len()
                    && !matches!(bytes[pos], b'=' | b':' | b'-');

                if (pos < bytes.len() && matches!(bytes[pos], b'=' | b':')) || is_space_flag_sep {
                    let sep = if is_space_flag_sep { b' ' } else { bytes[pos] };
                    let lower_key = key.to_ascii_lowercase();
                    let full_header_key = matches!(
                        lower_key.as_str(),
                        "authorization" | "cookie" | "set-cookie"
                    );
                    let header_key = full_header_key
                        || matches!(
                            lower_key.as_str(),
                            "x-api-key" | "x-auth-token" | "x-tell-tail-probe-key"
                        );
                    // Preserve English prose like `INFO auth token: invalid_signature_check`
                    // (bare `token:` mid-line), while redacting YAML/structured keys such as
                    // `aws_secret_access_key:`, `prod_password:`, `access_token:`, and indented
                    // YAML `  token: ...`.
                    if sep == b':' && quote_before.is_none() && !header_key {
                        let line_start = input[..key_start].rfind('\n').map_or(0, |n| n + 1);
                        let only_indent_before = input[line_start..key_start]
                            .bytes()
                            .all(|b| matches!(b, b' ' | b'\t' | b'-'));
                        if lower_key == "token" && !only_indent_before {
                            out.push_str(key);
                            i = key_end;
                            continue;
                        }
                    }
                    let mut val_start = if is_space_flag_sep { pos } else { pos + 1 };
                    while val_start < bytes.len() && bytes[val_start] == b' ' {
                        val_start += 1;
                    }
                    if val_start < bytes.len() {
                        let escaped_val = val_start + 1 < bytes.len()
                            && bytes[val_start] == b'\\'
                            && bytes[val_start + 1] == b'"';
                        let quote = if escaped_val {
                            None
                        } else {
                            matches!(bytes[val_start], b'"' | b'\'').then_some(bytes[val_start])
                        };
                        let inner_start = if escaped_val {
                            val_start + 2
                        } else if quote.is_some() {
                            val_start + 1
                        } else {
                            val_start
                        };
                        let mut inner_end = inner_start;
                        if escaped_val {
                            while inner_end + 1 < bytes.len()
                                && !(bytes[inner_end] == b'\\' && bytes[inner_end + 1] == b'"')
                            {
                                inner_end += 1;
                            }
                        } else if let Some(q) = quote {
                            while inner_end < bytes.len() && bytes[inner_end] != q {
                                if bytes[inner_end] == b'\\' && inner_end + 1 < bytes.len() {
                                    inner_end += 2;
                                } else {
                                    inner_end += 1;
                                }
                            }
                        } else if full_header_key && sep == b':' {
                            // Redact full Authorization / Cookie / Set-Cookie header values
                            // (including `ApiKey <secret>`, `Bot <secret>`, `tt_session=<hex>`).
                            while inner_end < bytes.len()
                                && !matches!(bytes[inner_end], b'\n' | b'\r' | b'"' | b'\'' | b'}')
                            {
                                inner_end += 1;
                            }
                        } else {
                            while inner_end < bytes.len()
                                && !matches!(
                                    bytes[inner_end],
                                    b' ' | b'\t'
                                        | b'\n'
                                        | b'\r'
                                        | b','
                                        | b';'
                                        | b'&'
                                        | b')'
                                        | b'}'
                                        | b'"'
                                        | b'\''
                                )
                            {
                                inner_end += 1;
                            }
                        }
                        let val = &input[inner_start..inner_end];
                        let is_env_placeholder = val.starts_with('$')
                            || (full_header_key
                                && val
                                    .split_whitespace()
                                    .nth(1)
                                    .is_some_and(|tok| tok.starts_with('$')));
                        let is_prose_cookie = lower_key == "cookie"
                            && sep == b':'
                            && quote_before.is_none()
                            && !val.contains('=')
                            && !input
                                [input[..key_start].rfind('\n').map_or(0, |n| n + 1)..key_start]
                                .bytes()
                                .all(|b| matches!(b, b' ' | b'\t'));
                        let skip = val.len() < 4
                            || val.starts_with("[REDACTED")
                            || is_env_placeholder
                            || is_prose_cookie
                            || looks_like_unix_path(val)
                            || matches!(
                                val.to_ascii_lowercase().as_str(),
                                "true" | "false" | "null" | "none" | "empty" | "redacted"
                            );
                        if !skip {
                            out.push_str(&input[key_start..inner_start]);
                            out.push_str("[REDACTED:secret]");
                            if escaped_val {
                                if inner_end + 1 < bytes.len()
                                    && bytes[inner_end] == b'\\'
                                    && bytes[inner_end + 1] == b'"'
                                {
                                    out.push_str("\\\"");
                                    i = inner_end + 2;
                                } else {
                                    i = inner_end;
                                }
                            } else if let Some(q) = quote {
                                if inner_end < bytes.len() && bytes[inner_end] == q {
                                    out.push(q as char);
                                    i = inner_end + 1;
                                } else {
                                    i = inner_end;
                                }
                            } else {
                                i = inner_end;
                            }
                            stats.redactions += 1;
                            continue;
                        }
                    }
                }
            }
            out.push_str(key);
            i = key_end;
        } else {
            let ch = input[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

fn match_basic_user_flag(bytes: &[u8], i: usize) -> Option<usize> {
    let boundary_ok = i == 0
        || bytes[i - 1].is_ascii_whitespace()
        || matches!(bytes[i - 1], b';' | b'(' | b'&' | b'|');
    if !boundary_ok {
        return None;
    }
    let rem = &bytes[i..];
    if rem.starts_with(b"-u ") {
        Some(3)
    } else if rem.starts_with(b"-u")
        && rem.len() > 2
        && !rem[2].is_ascii_whitespace()
        && rem[2] != b'-'
    {
        Some(2)
    } else if rem.starts_with(b"--user ") || rem.starts_with(b"--user=") {
        Some(7)
    } else {
        None
    }
}

/// Distinguish real Unix filesystem paths (`/Users/dev/app`, `./src/lib.rs`) from
/// Base64 credentials that happen to start with `/` (e.g. `AWS_SECRET_ACCESS_KEY=/abcDEF...==`).
fn looks_like_unix_path(s: &str) -> bool {
    if s.starts_with("./") || s.starts_with("../") {
        return true;
    }
    let Some(rest) = s.strip_prefix('/') else {
        return false;
    };
    const KNOWN_ROOTS: &[&str] = &[
        "Users/",
        "home/",
        "etc/",
        "var/",
        "tmp/",
        "opt/",
        "usr/",
        "srv/",
        "bin/",
        "sbin/",
        "lib/",
        "dev/",
        "proc/",
        "sys/",
        "private/",
        "Volumes/",
        "Applications/",
        "root/",
        "mnt/",
        "run/",
    ];
    if KNOWN_ROOTS.iter().any(|p| rest.starts_with(p)) {
        return true;
    }
    if s.contains('=') || s.contains('+') {
        return false;
    }
    // Reject high-entropy mixed-case Base64 secrets that happen to contain 2+ `/`
    // characters (e.g. `AWS_SECRET_ACCESS_KEY=/abcDEF123/xyz987/QWErtyUIOP0123456789ab`).
    let has_mixed_alnum_seg = rest.split('/').any(|seg| {
        seg.len() >= 8
            && seg.bytes().any(|b| b.is_ascii_uppercase())
            && seg.bytes().any(|b| b.is_ascii_lowercase())
            && seg.bytes().any(|b| b.is_ascii_digit())
    });
    if s.len() >= 20 && has_mixed_alnum_seg && shannon_entropy(s) >= 3.8 {
        return false;
    }
    rest.matches('/').count() >= 2
        && rest.split('/').all(|seg| {
            !seg.is_empty()
                && seg
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
        })
}

fn is_sensitive_key(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    let norm = lower.replace('-', "_");
    SENSITIVE_KEYS.iter().any(|&s| {
        let sn = s.replace('-', "_");
        norm == sn || norm.ends_with(&format!("_{sn}"))
    })
}

fn redact_token_prefixes(input: &str, stats: &mut ScrubStats) -> String {
    let mut out = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let boundary_ok = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
        if boundary_ok {
            let rem = &input[i..];
            let mut replaced = false;
            for &(prefix, label) in TOKEN_PREFIXES {
                if rem.starts_with(prefix) {
                    let mut end = i + prefix.len();
                    while end < bytes.len() && is_token_char(bytes[end]) {
                        end += 1;
                    }
                    let token = &input[i..end];
                    let valid = match label {
                        "jwt" => token.len() >= 30 && token.matches('.').count() >= 2,
                        "sendgrid_key" => token.len() >= 24 && token.matches('.').count() >= 2,
                        "aws_access_key" => {
                            token.len() == 20
                                && token[4..]
                                    .bytes()
                                    .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
                        }
                        _ => token.len() >= prefix.len() + 12,
                    };
                    if valid {
                        out.push_str("[REDACTED:");
                        out.push_str(label);
                        out.push(']');
                        stats.redactions += 1;
                        i = end;
                        replaced = true;
                        break;
                    }
                }
            }
            if replaced {
                continue;
            }
        }
        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// Redact unprefixed high-entropy secret values (e.g. `CUSTOM_KEY=<32+ random base64/alnum>`).
/// Avoids false positives on git SHA hex strings, UUIDs, file paths, and URLs.
fn redact_high_entropy_values(input: &str, stats: &mut ScrubStats) -> String {
    let mut out = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'=' || bytes[i] == b':' {
            out.push(bytes[i] as char);
            i += 1;
            while i < bytes.len() && bytes[i] == b' ' {
                out.push(' ');
                i += 1;
            }
            let quote = (i < bytes.len() && matches!(bytes[i], b'"' | b'\'')).then(|| {
                let q = bytes[i];
                out.push(q as char);
                i += 1;
                q
            });
            let start = i;
            while i < bytes.len() && is_token_char(bytes[i]) {
                i += 1;
            }
            let cand = &input[start..i];
            if looks_like_high_entropy_secret(cand) {
                out.push_str("[REDACTED:high_entropy]");
                stats.redactions += 1;
            } else {
                out.push_str(cand);
            }
            if let Some(q) = quote
                && i < bytes.len()
                && bytes[i] == q
            {
                out.push(q as char);
                i += 1;
            }
        } else {
            let ch = input[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

fn looks_like_high_entropy_secret(s: &str) -> bool {
    if s.len() < 28 || s.len() > 256 {
        return false;
    }
    if s.starts_with("[REDACTED") || looks_like_unix_path(s) || s.contains("://") {
        return false;
    }
    // Skip Unix/Windows filesystem paths (e.g. `Users/dev/Project/src/foo.rs`) while
    // STILL catching Base64 secrets containing `/` (e.g. AWS Secret Access Keys).
    if s.matches('/').count() >= 3
        && s.split('/').all(|seg| {
            !seg.is_empty()
                && seg
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
        })
    {
        return false;
    }
    let mut has_upper = false;
    let mut has_lower = false;
    let mut has_digit = false;
    let mut all_hex_or_dash = true;
    for &b in s.as_bytes() {
        if b >= 128 {
            return false;
        }
        if b.is_ascii_uppercase() {
            has_upper = true;
        } else if b.is_ascii_lowercase() {
            has_lower = true;
        } else if b.is_ascii_digit() {
            has_digit = true;
        }
        if !(b.is_ascii_hexdigit() || b == b'-') {
            all_hex_or_dash = false;
        }
    }
    // Skip git commits, blake3 hashes, and UUIDs.
    if all_hex_or_dash || !(has_upper && has_lower && has_digit) {
        return false;
    }
    shannon_entropy(s) >= 4.0
}

fn shannon_entropy(s: &str) -> f64 {
    if s.is_empty() {
        return 0.0;
    }
    let mut freq = [0u32; 128];
    let mut counted = 0usize;
    for &b in s.as_bytes() {
        if b < 128 {
            freq[b as usize] += 1;
            counted += 1;
        }
    }
    if counted == 0 {
        return 0.0;
    }
    let len = counted as f64;
    let mut entropy = 0.0f64;
    for &c in &freq {
        if c > 0 {
            let p = (c as f64) / len;
            entropy -= p * p.log2();
        }
    }
    entropy
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::BlobKind;

    #[test]
    fn redacts_real_world_secret_canaries_while_keeping_commands_readable() {
        let cases = [
            (
                "curl -H 'Authorization: Bearer super_secret_token_987654321' https://api.example.com/v1/items",
                "super_secret_token_987654321",
                "https://api.example.com/v1/items",
            ),
            (
                "OPENAI_API_KEY=sk-proj-abcdefghijklmnopqrstuvwxyz123456 cargo test --lib",
                "sk-proj-abcdefghijklmnopqrstuvwxyz123456",
                "cargo test --lib",
            ),
            (
                "ANTHROPIC_API_KEY=sk-ant-api03-1234567890abcdef1234567890 pytest tests/",
                "1234567890abcdef",
                "pytest tests/",
            ),
            (
                "psql postgres://admin:MySuperSecretPass!@db.internal:5432/prod -c 'SELECT 1'",
                "MySuperSecretPass!",
                "db.internal:5432/prod",
            ),
            (
                r#"{"token":"ghp_1234567890abcdef1234567890abcdef1234","repo":"zuchka/tell-tail"}"#,
                "ghp_1234567890abcdef",
                "zuchka/tell-tail",
            ),
            (
                "AWS_KEY=AKIAIOSFODNN7EXAMPLE aws s3 ls",
                "AKIAIOSFODNN7EXAMPLE",
                "aws s3 ls",
            ),
            (
                "jwt=eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.dozjgNryP4J3jVmNHl0w5N_XgL0n3I9PlFUP0THsR8U ok",
                "eyJhbGciOiJIUzI1NiIs",
                "ok",
            ),
            (
                "-----BEGIN RSA PRIVATE KEY-----\nMIIEowIBAAKCAQEAt\n-----END RSA PRIVATE KEY-----\ndone",
                "MIIEowIBAAKCAQEAt",
                "done",
            ),
            (
                "STRIPE_WH=whsec_abcdef1234567890abcdef1234567890 stripe listen",
                "whsec_abcdef1234567890",
                "stripe listen",
            ),
            (
                concat!(
                    "SUPABASE_ACCESS_TOKEN=",
                    "sbp",
                    "_0123456789abcdef0123456789abcdef01234567 supabase db push"
                ),
                concat!("sbp", "_0123456789abcdef"),
                "supabase db push",
            ),
            (
                "SB_KEY=sb_secret_abcdefghijklmnop1234567890 curl localhost",
                "sb_secret_abcdefghijklmnop",
                "curl localhost",
            ),
            (
                concat!(
                    "SENDGRID=",
                    "SG",
                    ".abcdefghijklmnopqrstuv.0123456789abcdefghijklmnopqrstuvwxyzABCDEFG mail"
                ),
                concat!("SG", ".abcdefghijklmnopqrstuv"),
                "mail",
            ),
            (
                concat!(
                    "SQUARE=",
                    "sq0atp",
                    "-abcdef1234567890abcdef SHOPIFY=",
                    "shpat",
                    "_0123456789abcdef0123456789abcdef ok"
                ),
                concat!("shpat", "_0123456789abcdef"),
                "ok",
            ),
            (
                "curl -H 'Authorization: ApiKey my_super_secret_key_9988' https://api.example.com/v2",
                "my_super_secret_key_9988",
                "https://api.example.com/v2",
            ),
            (
                "CUSTOM_BASE64=wJalrXUtnFEMI/K7MDENG/bPxRfiCY99EXAMPLEKEY run",
                "wJalrXUtnFEMI/K7MDENG",
                "run",
            ),
            (
                "yaml:\n  password: MyYamlPassword123\n  keep: yes",
                "MyYamlPassword123",
                "keep: yes",
            ),
        ];

        // Public CERTIFICATE header followed by a later PRIVATE KEY must NOT wipe text in between!
        let cert_and_key = "-----BEGIN CERTIFICATE-----\nPUBLIC_CERT_OK\n-----END CERTIFICATE-----\nMIDDLE_KEEP\n-----BEGIN PRIVATE KEY-----\nSECRET_KEY_BODY\n-----END PRIVATE KEY-----\n";
        let (scrubbed_ck, _) = scrub_text(cert_and_key);
        assert!(scrubbed_ck.contains("PUBLIC_CERT_OK"));
        assert!(scrubbed_ck.contains("MIDDLE_KEEP"));
        assert!(!scrubbed_ck.contains("SECRET_KEY_BODY"));

        for (raw, canary, must_keep) in cases {
            let (scrubbed, stats) = scrub_text(raw);
            assert!(stats.redactions >= 1, "expected redaction for: {raw}");
            assert!(!scrubbed.contains(canary), "canary leaked in: {scrubbed}");
            assert!(
                scrubbed.contains(must_keep),
                "lost debugging context '{must_keep}' in: {scrubbed}"
            );
        }
    }

    #[test]
    fn preserves_env_variable_references_and_normal_flags() {
        let cmd = "OPENAI_API_KEY=$OPENAI_API_KEY cargo test --filter token_parser";
        let (scrubbed, stats) = scrub_text(cmd);
        assert_eq!(stats.redactions, 0);
        assert_eq!(scrubbed, cmd);

        // Regression tests: working directories (`pwd=...`), prose error messages
        // (`auth token: invalid_signature_check`), and short `SG.` tokens MUST NOT be corrupted!
        let prose = "INFO auth token: invalid_signature_check failed in pwd=/Users/zuchka/code/app SG.short_ref";
        let (scrubbed_prose, stats_prose) = scrub_text(prose);
        assert_eq!(stats_prose.redactions, 0);
        assert_eq!(scrubbed_prose, prose);

        // Unprefixed high-entropy secret values ARE redacted, while git SHAs are kept.
        let unprefixed = "CUSTOM_SIGNING_VAL=k9Xm2Qp7vR4nL8wZ1cB6tY3hJ5fD0sA9 commit=deadbeef1234567890abcdef1234567890abcdef";
        let (scrubbed_he, stats_he) = scrub_text(unprefixed);
        assert_eq!(stats_he.redactions, 1);
        assert!(!scrubbed_he.contains("k9Xm2Qp7vR4nL8wZ1cB6tY3hJ5fD0sA9"));
        assert!(scrubbed_he.contains("deadbeef1234567890abcdef1234567890abcdef"));
    }

    #[test]
    fn blob_hashing_is_content_addressed_and_bounded() {
        let big = format!("ERROR {}\n{}", "a".repeat(MAX_BLOB_BYTES + 100), "tail");
        let (blob, _) = scrub_and_hash_blob(&RawBlob::new(BlobKind::Output, big));
        assert!(blob.truncated);
        assert!(blob.content.len() <= MAX_BLOB_BYTES);
        assert_eq!(blob.id.len(), 32);
    }

    #[test]
    fn closes_yaml_cli_cookie_curl_base64_and_json_pem_recall_gaps() {
        assert_eq!(TOKEN_PREFIXES.len(), 38);

        let leak_cases = [
            (
                "ERROR config: aws_secret_access_key: MySuperSecretAwsVal12",
                "MySuperSecretAwsVal12",
                "aws_secret_access_key:",
            ),
            (
                "ERROR config: prod_password: MyProdPassword99",
                "MyProdPassword99",
                "prod_password:",
            ),
            (
                "ERROR config: access_token: tok_secret_value_1234",
                "tok_secret_value_1234",
                "access_token:",
            ),
            (
                "yaml:\n  token: MyIndentedYamlTok123\n  keep: yes",
                "MyIndentedYamlTok123",
                "keep: yes",
            ),
            (
                "mysql -u root --password MyCliSecretPass99 prod_db",
                "MyCliSecretPass99",
                "prod_db",
            ),
            (
                "stripe --api-key live_secret_val_998811 charges list",
                "live_secret_val_998811",
                "charges list",
            ),
            (
                "Cookie: tt_session=0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
                "0123456789abcdef0123456789abcdef",
                "Cookie:",
            ),
            (
                "curl -u admin:MyBasicPass123! https://api.example.com/v1",
                "MyBasicPass123!",
                "https://api.example.com/v1",
            ),
            (
                "export AWS_SECRET_ACCESS_KEY=/abcDEF1234567890xyzABC1234567890== && aws sts get-caller-identity",
                "/abcDEF1234567890xyzABC1234567890==",
                "aws sts get-caller-identity",
            ),
        ];

        for (raw, canary, must_keep) in leak_cases {
            let (scrubbed, stats) = scrub_text(raw);
            assert!(stats.redactions >= 1, "expected redaction for: {raw}");
            assert!(
                !scrubbed.contains(canary),
                "canary '{canary}' leaked in: {scrubbed}"
            );
            assert!(
                scrubbed.contains(must_keep),
                "lost context '{must_keep}' in: {scrubbed}"
            );
        }

        // JSON-escaped `\n` public certificate followed by a private key must NOT swallow MIDDLE_KEEP!
        let json_pem = r#"{"cert":"-----BEGIN CERTIFICATE-----\nPUBLIC_CERT_OK\n-----END CERTIFICATE-----\nMIDDLE_KEEP\n-----BEGIN PRIVATE KEY-----\nSECRET_KEY_BODY\n-----END PRIVATE KEY-----"}"#;
        let (scrubbed_pem, stats_pem) = scrub_text(json_pem);
        assert_eq!(stats_pem.redactions, 1);
        assert!(scrubbed_pem.contains("PUBLIC_CERT_OK"));
        assert!(scrubbed_pem.contains("MIDDLE_KEEP"));
        assert!(!scrubbed_pem.contains("SECRET_KEY_BODY"));

        // Real Unix paths assigned to sensitive keys must still stay readable!
        let path_case = "private_key=/Users/dev/.ssh/id_ed25519";
        let (scrubbed_path, stats_path) = scrub_text(path_case);
        assert_eq!(stats_path.redactions, 0);
        assert_eq!(scrubbed_path, path_case);

        // Round 2 edge cases: multi-slash Base64 AWS secret, attached curl `-u`/`--user=`,
        // URL query `&` preservation, `Bearer $VAR` placeholder preservation, and benign cookie prose.
        let r2_input = concat!(
            "export AWS_SECRET_ACCESS_KEY=/abcDEF123/xyz987/QWErtyUIOP0123456789ab\n",
            "curl -uadmin:SuperSecretPass99 --user=ops:AnotherSecret88 https://api.example.com\n",
            "GET https://api.example.com/v1?api_key=query_secret_112233&token=query_tok_445566&page=2\n",
            "curl -H 'Authorization: Bearer $API_TOKEN' https://api.example.com\n",
            "INFO docs: The cookie: chocolate chip recipe failed to load\n",
        );
        let (r2_out, _) = scrub_text(r2_input);
        for leaked in [
            "QWErtyUIOP0123456789ab",
            "SuperSecretPass99",
            "AnotherSecret88",
            "query_secret_112233",
            "query_tok_445566",
        ] {
            assert!(
                !r2_out.contains(leaked),
                "secret leaked: {leaked}\n{r2_out}"
            );
        }
        assert!(
            r2_out.contains("&page=2"),
            "benign trailing query param must be preserved: {r2_out}"
        );
        assert!(
            r2_out.contains("Authorization: Bearer $API_TOKEN"),
            "env var placeholder inside Authorization header must be preserved: {r2_out}"
        );
        assert!(
            r2_out.contains("The cookie: chocolate chip recipe failed to load"),
            "benign prose containing `cookie:` must not be over-redacted: {r2_out}"
        );
    }
}
