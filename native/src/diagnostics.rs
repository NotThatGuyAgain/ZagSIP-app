use crate::model::{now, SipCapture, SipLog};
use regex::Regex;
use std::{
    collections::HashSet,
    fs::{self, OpenOptions},
    io::Write,
    net::IpAddr,
    ops::Range,
    path::{Path, PathBuf},
    sync::LazyLock,
};
use uuid::Uuid;

// SGR colour sequences, the only terminal sequences the pinned engine writes to its log.
static SGR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\x1b\[[0-9;]*m").unwrap());

fn is_terminal_control(ch: char) -> bool {
    ch == '\x1b' || ('\u{80}'..='\u{9f}').contains(&ch)
}

// One logical auth header: the name, then the value including folded continuation lines.
// `R` also starts a line after a bare CR, so CR-only framing cannot hide a header. Leading
// blanks are accepted (and kept) so an auth header folded into another header is redacted too.
static AUTH: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?imR)^([ \t]*)(authorization|proxy-authorization|www-authenticate|proxy-authenticate|authentication-info|proxy-authentication-info)[ \t]*:([^\n]*(?:\n[ \t]+[^\n]*)*)").unwrap()
});
static URI_PASSWORD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(?:sip|stun|turn)s?:[^\s:<>@]+:([^\s@<>]+)@").unwrap());
static PASSWORD_KEY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?i)(?:auth_pass|(?:stun|turn)_?pass(?:word)?|password|ice-pwd)(?:\\?")?\s*[=:]\s*"#,
    )
    .unwrap()
});
// Credentials may be embedded in another field or extend past their logical SIP header.
static CREDENTIAL_KEY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"(?ix){} | \b(?:
            (?:response|cnonce|rspauth|auts)\s*=
            | (?:proxy-)?authorization[\x20\t]*:\s*(?:basic|bearer)\b
        )[\x20\t]*(?:\r?\n[\x20\t]+)*",
        PASSWORD_KEY.as_str()
    ))
    .unwrap()
});
// Match both "value" and the \"value\" spelling in escaped text. Each may contain
// escaped quotes. Hide unterminated values through any folded continuation lines.
static CREDENTIAL_VALUE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?x)^(?:
            "(?:[^"\\]|\\[\s\S])*"
            | \\"(?:[^"\\]|\\\\\\"|\\[^"])*\\"
            | \\?"[^\r\n]*(?:\r?\n[\x20\t]+[^\r\n]*)*
            | [^\s;]+
        )"#,
    )
    .unwrap()
});

// SDP keying material: SDES `a=crypto` (RFC 4568), `a=key-mgmt` (RFC 4567) and `k=`. The value
// runs through folded lines, which SDP does not allow but a lenient peer might accept.
static SDP_KEY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?imR)(?:a=(crypto|key-mgmt):|(?:^|\\[rn])[ \t]*k=)([^\r\n]*(?:(?:\r\n|\r|\n)[ \t]+[^\r\n]*)*)",
    )
    .unwrap()
});
// A complete crypto attribute whose only secrets are its `inline:` keys. Anything else, such
// as FEC_KEY or an unknown parameter, hides the whole value.
static CRYPTO: LazyLock<Regex> = LazyLock::new(|| {
    const KEY: &str = r"inline:[A-Za-z0-9+/]+={0,2}(?:\|(?:2\^)?[0-9]+)?(?:\|[0-9]+:[0-9]+)?";
    Regex::new(&format!(
        r"(?i)^[0-9]{{1,9}} +[A-Z0-9_]+ +{KEY}(?:;{KEY})*(?: +(?:KDR=[0-9]+|WSH=[0-9]+|UNENCRYPTED_SRTP|UNENCRYPTED_SRTCP|UNAUTHENTICATED_SRTP))*[ \t]*$"
    ))
    .unwrap()
});
static INLINE_KEY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)inline:([A-Za-z0-9+/]+={0,2})").unwrap());

// RFC 3261 auth-param grammar. Only complete lists of token or quoted-string values are parsed;
// anything else makes `auth_value` give up so the whole header value is redacted.
const TOKEN: &str = r"[A-Za-z0-9.!%*_+'`~-]+";
static HEADER_NAME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!(r"^{TOKEN}[ \t]*:")).unwrap());
static SCHEME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!(r"^({TOKEN})[ \t]+")).unwrap());
static PARAM: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r#"^({TOKEN})[ \t]*=[ \t]*({TOKEN}|"(?:[^"\\\x00-\x08\x0a-\x1f\x7f]|\\[\t -~])*")"#
    ))
    .unwrap()
});
static COMMA: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[ \t]*,[ \t]*").unwrap());
static FOLD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\r?\n[ \t]+").unwrap());
static QUOTED_PAIR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\\(.)").unwrap());

const REDACTED: &str = "[REDACTED]";
/// Digest credential parameters that stay visible. Every other value (`response`, `cnonce`,
/// `auts`, unknown extensions) is redacted.
const CREDENTIAL_VISIBLE: &[&str] = &[
    "username",
    "username*",
    "userhash",
    "realm",
    "nonce",
    "uri",
    "algorithm",
    "qop",
    "nc",
    "opaque",
];
/// `Authentication-Info` parameters that stay visible; `rspauth`, `cnonce` and others are not.
const INFO_VISIBLE: &[&str] = &["nextnonce", "qop", "nc"];
/// Challenges are public, but never echo a credential value placed in one.
const CHALLENGE_HIDDEN: &[&str] = &[
    "response",
    "cnonce",
    "rspauth",
    "auts",
    "password",
    "auth_pass",
    "stun_pass",
    "turn_pass",
    "stunpass",
    "turnpass",
];

#[derive(Clone, Copy, PartialEq)]
enum AuthHeader {
    Challenge,
    Credentials,
    Info,
}

fn contains_credential(value: &str) -> bool {
    // Escapes can disguise a password or turn into delimiters when decoded.
    // Check both spellings and keep the original for display if safe.
    let matches = |s: &str| CREDENTIAL_KEY.is_match(s) || URI_PASSWORD.is_match(s) || SDP_KEY.is_match(s);
    matches(value) || (value.contains('\\') && matches(&QUOTED_PAIR.replace_all(value, "$1")))
}

/// Returns the header value with credential values replaced, or `None` when the value is not
/// a well-formed parameter list (the caller then redacts the whole value).
fn auth_value(kind: AuthHeader, value: &str) -> Option<String> {
    let value = FOLD.replace_all(value, " ");
    let mut rest = value.trim_matches([' ', '\t']);
    let mut output = String::new();
    if kind != AuthHeader::Info {
        let scheme = SCHEME.captures(rest)?;
        let all = scheme.get(0)?;
        output.push_str(all.as_str());
        rest = &rest[all.end()..];
        if kind == AuthHeader::Credentials && !scheme[1].eq_ignore_ascii_case("Digest") {
            // Bearer, Basic and other schemes carry the credential itself.
            output.push_str(REDACTED);
            return Some(output);
        }
    }
    let mut seen = HashSet::new();
    loop {
        let param = PARAM.captures(rest)?;
        let key = param[1].to_ascii_lowercase();
        let value = param.get(2)?;
        let field = param.get(0)?.as_str();
        let visible = !contains_credential(field)
            && match kind {
                AuthHeader::Challenge => !CHALLENGE_HIDDEN.contains(&key.as_str()),
                AuthHeader::Credentials => CREDENTIAL_VISIBLE.contains(&key.as_str()),
                AuthHeader::Info => INFO_VISIBLE.contains(&key.as_str()),
            };
        // A repeated parameter is ambiguous: a receiver might use either copy.
        if !seen.insert(key) {
            return None;
        }
        output.push_str(&rest[..value.start()]);
        if visible {
            output.push_str(value.as_str());
        } else if value.as_str().starts_with('"') && !PASSWORD_KEY.is_match(&rest[..value.start()])
        {
            output.push_str("\"[REDACTED]\"");
        } else {
            output.push_str(REDACTED);
        }
        rest = &rest[value.end()..];
        if rest.is_empty() {
            return Some(output);
        }
        let comma = COMMA.find(rest)?;
        output.push_str(comma.as_str());
        rest = &rest[comma.end()..];
    }
}

// Find keys independently so even a malformed value cannot swallow the next key.
// Commas can be password characters. Only split at a comma before another assignment.
fn credential_values(text: &str) -> impl Iterator<Item = Range<usize>> + '_ {
    let mut keys = CREDENTIAL_KEY.find_iter(text).peekable();
    std::iter::from_fn(move || {
        while let Some(key) = keys.next() {
            let mut start = key.end();
            // A missing fold space can put a credential on the next line. Leave
            // the next SIP header alone when the credential is simply absent.
            if let Some(next) = text[start..]
                .strip_prefix("\r\n")
                .or_else(|| text[start..].strip_prefix('\n'))
            {
                if !HEADER_NAME.is_match(next) {
                    start = text.len() - next.len();
                }
            }
            let mut tail = &text[start..];
            if !tail.starts_with('"') && !tail.starts_with(r#"\""#) {
                if let Some(next) = keys.peek() {
                    let before_key = text[start..next.start()].trim_end_matches('"');
                    tail = before_key.strip_suffix(',').unwrap_or(before_key);
                }
            }
            if let Some(value) = CREDENTIAL_VALUE.find(tail) {
                return Some(start..start + value.end());
            }
        }
        None
    })
}

/// Ranges of SDP keying material. A well-formed crypto line keeps its tag, suite, lifetime,
/// MKI and session parameters visible.
fn sdp_keys(text: &str) -> Vec<Range<usize>> {
    let mut keys = Vec::new();
    for line in SDP_KEY.captures_iter(text) {
        let Some(value) = line.get(2).filter(|value| !value.is_empty()) else {
            continue;
        };
        let crypto = line
            .get(1)
            .is_some_and(|name| name.as_str().eq_ignore_ascii_case("crypto"));
        if crypto && CRYPTO.is_match(value.as_str()) {
            keys.extend(
                INLINE_KEY
                    .captures_iter(value.as_str())
                    .filter_map(|key| key.get(1))
                    .map(|key| value.start() + key.start()..value.start() + key.end()),
            );
        } else {
            keys.push(value.range());
        }
    }
    keys
}

fn redact_stripped(text: &str) -> Option<String> {
    redact_packet(text).map(|(raw, _)| raw)
}

/// Redact an SGR-stripped message and retain an opaque native Call-ID if necessary.
/// A leftover ESC or C1 control can obscure a keyword or a delimiter. Hiding just
/// that line could expose a continuation, so `None` hides the entire message.
fn redact_packet(text: &str) -> Option<(String, Option<&str>)> {
    if text.chars().any(is_terminal_control) {
        return None;
    }
    // Locate every replacement in the same original text. Rewriting an inner header
    // first can add or remove a quote that delimits a surrounding password.
    let mut edits: Vec<_> = credential_values(text).map(|span| (span, None)).collect();
    edits.extend(sdp_keys(text).into_iter().map(|span| (span, None)));
    for header in AUTH.captures_iter(text) {
        let name = &header[2];
        let kind = match name.to_ascii_lowercase().as_str() {
            "www-authenticate" | "proxy-authenticate" => AuthHeader::Challenge,
            "authorization" | "proxy-authorization" => AuthHeader::Credentials,
            _ => AuthHeader::Info,
        };
        // The LF ending the header is outside the match; keep the CR of a CRLF ending.
        let value = &header[3];
        let (value, ending) = value.strip_suffix('\r').map_or((value, ""), |v| (v, "\r"));
        let safe = auth_value(kind, value).unwrap_or_else(|| REDACTED.into());
        let replacement = format!("{}{name}: {safe}{ending}", &header[1]);
        edits.push((header.get(0)?.range(), Some(replacement)));
    }

    // Call-IDs are opaque engine keys, even when they resemble a URI. Only keep
    // that exception for an actual header outside any hidden password or auth value.
    let mut uris = URI_PASSWORD.captures_iter(text).peekable();
    let opaque_id = uris
        .peek()
        .and_then(|_| header_range(text, &["Call-ID", "i"]))
        .filter(|id| {
            !edits
                .iter()
                .any(|(span, _)| span.start < id.end && id.start < span.end)
        })
        .map(|range| &text[range])
        .filter(|id| {
            !id.contains(['=', '\r'])
                && !id.contains(char::is_whitespace)
                && URI_PASSWORD.is_match(id)
        });
    for uri in uris {
        edits.push((uri.get(1)?.range(), None));
    }

    // A containing password hides everything inside it. A containing auth header
    // already checks every field for passwords. Crossing boundaries are ambiguous:
    // a quote inside a header might not be the end of the surrounding password.
    edits.sort_unstable_by_key(|(span, _)| (span.start, std::cmp::Reverse(span.end)));
    let mut clean = String::with_capacity(text.len());
    let mut cursor = 0;
    let mut edits = edits.into_iter().peekable();
    while let Some((span, replacement)) = edits.next() {
        while let Some((other, _)) = edits.next_if(|(other, _)| other.start < span.end) {
            if other.end > span.end {
                return None;
            }
        }
        clean.push_str(&text[cursor..span.start]);
        clean.push_str(replacement.as_deref().unwrap_or(REDACTED));
        cursor = span.end;
    }
    clean.push_str(&text[cursor..]);
    Some((clean, opaque_id))
}

/// Strips SGR sequences in one pass and redacts the rest; `None` means hide the whole text.
fn redact_checked(text: &str) -> Option<String> {
    redact_stripped(&SGR.replace_all(text, ""))
}

/// Redacts credentials. Text that holds a terminal control other than SGR becomes `[REDACTED]`.
pub fn redact(text: &str) -> String {
    redact_checked(text).unwrap_or_else(|| REDACTED.into())
}

/// Redacts the text of a log built without redaction. A control left in its raw text or
/// summary hides both, together with the Call-ID and method that may come from that text.
pub(crate) fn redact_log(log: &mut SipLog) {
    if let (Some(raw), Some(summary)) = (redact_checked(&log.raw), redact_checked(&log.summary)) {
        log.raw = raw;
        log.summary = summary;
    } else {
        log.raw = REDACTED.into();
        log.summary = REDACTED.into();
        log.call_id = None;
        log.method = None;
    }
}

pub fn system_log(message: &str, level: &str) -> SipLog {
    system_log_from_redacted(redact(message), level)
}

fn system_log_from_redacted(raw: String, level: &str) -> SipLog {
    SipLog {
        id: Uuid::new_v4().to_string(),
        time: now(),
        direction: "system".into(),
        level: level.into(),
        summary: raw.lines().next().unwrap_or("").chars().take(180).collect(),
        raw,
        call_id: None,
        method: None,
        transport: None,
        capture: SipCapture::default(),
        account: None,
    }
}

fn header<'a>(raw: &'a str, names: &[&str]) -> Option<&'a str> {
    header_range(raw, names).map(|range| &raw[range])
}

fn header_range(raw: &str, names: &[&str]) -> Option<Range<usize>> {
    let mut offset = 0;
    for line in raw.split_inclusive('\n') {
        let trimmed = line.trim_end();
        if trimmed.is_empty() {
            break;
        }
        if let Some((name, value)) = trimmed.split_once(':') {
            if names.iter().any(|key| name.eq_ignore_ascii_case(key)) {
                let end = offset + trimmed.len();
                return Some(end - value.trim_start().len()..end);
            }
        }
        offset += line.len();
    }
    None
}

pub struct TraceParser {
    local_ips: HashSet<IpAddr>,
    local_port: Option<u16>,
    transport: Option<String>,
    direction: String,
    // The SGR-stripped lines of the current packet.
    packet: Option<String>,
    discarding: bool,
}

impl TraceParser {
    pub fn new(local_ips: HashSet<IpAddr>, local_port: Option<u16>) -> Self {
        Self {
            local_ips,
            local_port,
            transport: None,
            direction: "unknown".into(),
            packet: None,
            discarding: false,
        }
    }

    pub fn push(&mut self, input: &str) -> Vec<SipLog> {
        // Framing reads the line with SGR stripped once. A line that still holds a control
        // stays in its packet, and `flush` hides the whole packet.
        let input = input.trim_end_matches(['\r', '\n']);
        let line = SGR.replace_all(input, "");
        let mut result = vec![];
        if self.discarding {
            self.discarding = !line.is_empty();
            return result;
        }
        let control = line.chars().any(is_terminal_control);
        let mut parts = line.split_whitespace();
        let protocol = parts.next().unwrap_or("");
        // Inside a packet even a transport-looking line can be part of a password.
        if self.packet.is_none()
            && !control
            && ["UDP", "TCP", "TLS", "WS", "WSS"].contains(&protocol)
            && line.contains(" -> ")
        {
            self.transport = Some(protocol.into());
            let source = parts
                .next()
                .and_then(|s| s.parse::<std::net::SocketAddr>().ok());
            let _arrow = parts.next();
            let dest = parts
                .next()
                .and_then(|s| s.parse::<std::net::SocketAddr>().ok());
            self.direction = match (source, dest) {
                (Some(src), Some(dst)) => {
                    let local_src = self.local_ips.contains(&src.ip());
                    let local_dst = self.local_ips.contains(&dst.ip());
                    match (local_src, local_dst) {
                        (true, false) => "outbound",
                        (false, true) => "inbound",
                        (true, true) if self.local_port.is_some() => {
                            match (
                                Some(src.port()) == self.local_port,
                                Some(dst.port()) == self.local_port,
                            ) {
                                (true, false) => "outbound",
                                (false, true) => "inbound",
                                _ => "unknown",
                            }
                        }
                        _ => "unknown",
                    }
                }
                _ => "unknown",
            }
            .into();
            return result;
        }
        let is_start = line.starts_with("SIP/2.0 ")
            || line.ends_with(" SIP/2.0")
            || (control && line.contains("SIP/2.0"));
        if is_start && self.packet.is_none() {
            self.packet = Some(format!("{line}\r\n"));
            return result;
        }
        if let Some(packet) = self.packet.as_mut() {
            if packet.len() + line.len() > 128 * 1024 {
                self.packet = None;
                self.discarding = !line.is_empty();
                result.push(system_log(
                    "SIP trace exceeded 128 KiB; message discarded",
                    "warn",
                ));
                return result;
            }
            packet.push_str(&line);
            packet.push_str("\r\n");
            if let Some((headers, body)) = packet.split_once("\r\n\r\n") {
                let size = header(headers, &["Content-Length", "l"])
                    .and_then(|s| s.parse::<usize>().ok())
                    .unwrap_or(0);
                if body.len() >= size {
                    if let Some(log) = self.flush() {
                        result.push(log);
                    }
                }
            }
        } else if control {
            // Even the SIP version may be obscured. Report the ambiguous line now
            // and never emit possible continuations as standalone system messages.
            self.discarding = true;
            result.push(system_log_from_redacted(REDACTED.into(), "info"));
        } else if !line.is_empty() && !line.ends_with('#') {
            result.push(system_log_from_redacted(
                redact_stripped(&line).unwrap_or_else(|| REDACTED.into()),
                if line.to_lowercase().contains("error") || line.to_lowercase().contains("failed") {
                    "warn"
                } else {
                    "info"
                },
            ));
        }
        result
    }

    pub fn flush(&mut self) -> Option<SipLog> {
        self.discarding = false;
        let packet = self.packet.take()?;
        // Hidden text yields no summary, method or Call-ID.
        let raw = redact_stripped(&packet).unwrap_or_else(|| REDACTED.into());
        let first = raw.lines().next().unwrap_or("");
        let summary = first.strip_prefix("SIP/2.0 ").unwrap_or(first).to_string();
        let method = header(&raw, &["CSeq"])
            .and_then(|s| s.split_whitespace().nth(1))
            .map(str::to_owned);
        let call_id = header(&raw, &["Call-ID", "i"]).map(str::to_owned);
        let level = if first.starts_with("SIP/2.0 ")
            && first.as_bytes().get(8).is_some_and(|c| *c >= b'4')
        {
            "error"
        } else {
            "info"
        };
        Some(SipLog {
            id: Uuid::new_v4().to_string(),
            time: now(),
            direction: self.direction.clone(),
            level: level.into(),
            summary,
            raw,
            call_id,
            method,
            transport: self.transport.clone(),
            capture: SipCapture::default(),
            account: None,
        })
    }
}

pub struct LogStore {
    directory: PathBuf,
    max_size: u64,
}
impl LogStore {
    pub fn new(directory: &Path, max_size: u64) -> std::io::Result<Self> {
        fs::create_dir_all(directory)?;
        Ok(Self {
            directory: directory.into(),
            max_size,
        })
    }
    pub fn append(&self, log: &SipLog) -> std::io::Result<()> {
        let path = self.directory.join("sip.jsonl");
        if fs::metadata(&path).is_ok_and(|m| m.len() >= self.max_size) {
            let older = self.directory.join("sip.2.jsonl");
            let previous = self.directory.join("sip.1.jsonl");
            if older.exists() {
                fs::remove_file(&older)?;
            }
            if previous.exists() {
                fs::rename(&previous, &older)?;
            }
            fs::rename(&path, previous)?;
        }
        let mut file = OpenOptions::new().create(true).append(true).open(path)?;
        serde_json::to_writer(&mut file, log)?;
        file.write_all(b"\n")
    }
}

/// SIP packets arrive framed by the native stack, with authoritative direction.
pub fn native_sip_log(tx: bool, transport: &str, packet: &str, capture: SipCapture) -> SipLog {
    let packet = SGR.replace_all(packet, "");
    let (raw, opaque_id) = redact_packet(&packet).unwrap_or_else(|| (REDACTED.into(), None));
    let call_id = opaque_id
        .or_else(|| header(&raw, &["Call-ID", "i"]))
        .map(str::to_owned);
    let first = raw.lines().next().unwrap_or("");
    SipLog {
        id: Uuid::new_v4().to_string(),
        time: capture.captured_at_us
            .and_then(chrono::DateTime::from_timestamp_micros)
            .map(|t| t.to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
            .unwrap_or_else(now),
        capture,
        direction: if tx { "outbound" } else { "inbound" }.into(),
        level: if first.starts_with("SIP/2.0 ")
            && first.as_bytes().get(8).is_some_and(|c| *c >= b'4')
        {
            "error"
        } else {
            "info"
        }
        .into(),
        summary: first
            .strip_prefix("SIP/2.0 ")
            .unwrap_or(first)
            .chars()
            .take(180)
            .collect(),
        call_id,
        method: header(&raw, &["CSeq"])
            .and_then(|s| s.split_whitespace().nth(1))
            .map(str::to_owned),
        transport: Some(transport.into()),
        account: None,
        raw,
    }
}
