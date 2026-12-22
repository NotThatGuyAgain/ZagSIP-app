use zagsip_core::{
    diagnostics::{native_sip_log, redact, system_log, TraceParser},
    model::SipLog,
};

// Fixed xorshift64 stream so a failing case is reproducible on every CI platform.
struct Fragments(u64);

impl Fragments {
    fn pick<'a>(&mut self, choices: &[&'a str]) -> &'a str {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        choices[(self.0 % choices.len() as u64) as usize]
    }

    fn assignment(&mut self) -> String {
        let key = self.pick(&[
            "password",
            "auth_pass",
            "stun_pass",
            "turn_pass",
            "stunpass",
            "turnpass",
            "ice-pwd",
            "\"password\"",
            "TURN_PASSWORD",
            "stunpassword",
        ]);
        let separator = self.pick(&["=", ":", " = ", ":\t", "=\r\n", ":\n", "\r\n =\r\n\t"]);
        format!("{key}{separator}")
    }

    fn value(&mut self, secret: &str) -> String {
        self.pick(&[
            "@@",
            r#""a b @@""#,
            r#""a\"b @@""#,
            r#"\"a b @@\""#,
            r#""unfinished @@"#,
        ])
        .replace("@@", secret)
    }
}

fn check_log(log: &SipLog, secret: &str, input: &str) {
    for field in [
        log.raw.as_str(),
        &log.summary,
        log.call_id.as_deref().unwrap_or_default(),
        log.method.as_deref().unwrap_or_default(),
    ] {
        assert!(!field.contains(secret), "{input:?} -> {log:?}");
    }
}

fn check_case(start: &str, fragment: &str, secret: &str, visible: Option<&str>) {
    assert!(fragment.contains(secret));
    let text = redact(fragment);
    assert!(!text.contains(secret), "{fragment:?} -> {text:?}");
    let system = system_log(fragment, "info");
    check_log(&system, secret, fragment);

    let packet = format!("{start}\r\n{fragment}\r\nCall-ID: public\r\nCSeq: 1 INVITE\r\n\r\n");
    let native = native_sip_log(false, "UDP", &packet, Default::default());
    check_log(&native, secret, &packet);
    let mut parser = TraceParser::new(Default::default(), None);
    let mut logs = Vec::new();
    for line in packet.split_inclusive('\n') {
        logs.extend(parser.push(line));
    }
    logs.extend(parser.flush());
    for log in &logs {
        check_log(log, secret, &packet);
    }
    assert_eq!(logs.len(), 1, "{packet:?} -> {logs:?}");
    if let Some(public) = visible {
        for output in [
            &text,
            &system.raw,
            &system.summary,
            &native.raw,
            &logs[0].raw,
        ] {
            assert!(output.contains(public), "{fragment:?} -> {output:?}");
        }
    }
}

#[test]
fn generated_credentials_never_reach_a_log() {
    let mut rng = Fragments(0x55ba_0148_cafe_f00d);
    for case in 0..14_336 {
        let secret = format!("Secret{case:05}End");
        let key = rng.assignment();
        let previous = rng.assignment();
        let value = rng.value(&secret);
        let separator = rng.pick(&[",", ", ", ";", " ", "\r\n", "\n", "\r\n\t"]);
        let fold = rng.pick(&[" ", "\t", "\r\n ", "\n\t"]);
        let newline = rng.pick(&["\r\n", "\n"]);
        let auth = rng.pick(&["Authorization", "Proxy-Authorization"]);
        let header = rng.pick(&[auth, "WWW-Authenticate", "Proxy-Authenticate"]);
        let param = rng.pick(&["response", "cnonce", "rspauth", "auts"]);
        let scheme = rng.pick(&["Basic", "Bearer"]);
        let uri = rng.pick(&["sip:", "sips:", "stun:", "turn:"]);
        let control = rng.pick(&[
            "\x1b[0m",
            "\x1b[;m",
            "\x1b[1;32m",
            "\x1b[2K",
            "\x1b]title\x07",
            "\x1b[\x1b[0m0m",
            "\u{80}",
            "\u{9b}0m",
            "\u{9f}",
        ]);
        let mut start = "INVITE sip:u@h SIP/2.0".to_owned();
        let public = format!(
            r#"username="alice{case}", realm="example", nonce="n{case}", uri="sip:u@h", qop=auth, algorithm=MD5"#
        );
        let mut visible = None;
        let fragment = match case % 28 {
            0 => format!("{previous}x{separator}{key}{value}"),
            1 => format!("{key}\"first{newline}{header}: Digest {previous}x{newline}{secret}\""),
            2 => format!("{key}\"first{newline}Call-ID: {secret}{newline}last\""),
            3 => format!("{header}: Digest username=alice,{fold}{param}={value}"),
            4 => format!("{auth}:{fold}{scheme}{fold}{secret}"),
            5 => format!("Authentication-Info: qop=auth,{fold}{param}={value}"),
            6 => format!("{previous}x{separator}<{uri}user:{secret}@host>"),
            7 => format!("{header}: Digest realm=\"{uri}user:{secret}@host\", nonce=n"),
            8 => format!("{key}\"a\\\"b{newline}{auth}: {scheme} x{newline}{secret}\""),
            9 => format!("pass{control}word={value}"),
            10 => format!("Author{control}ization: Digest {param}={value}"),
            11 => {
                start = rng
                    .pick(&["SIP/2.0 401 Unauthorized", "INVITE sip:u@h SIP/2.0"])
                    .replace("SIP/2.0", &format!("SIP/{control}2.0"));
                format!("{auth}: Digest username=alice,{fold}{param}={value}")
            }
            12 => format!("{header}: Digest {param}=\"first{newline}Via: x{newline}{secret}\""),
            13 => format!(
                "{key}\"{uri}user:x@host{newline}{header}: Digest {param}=x{newline}{secret}\""
            ),
            14 => format!("{previous}x,{key}{value}{separator}{uri}user:x@host"),
            15 => format!(r#"{{\"password\":\"abc {secret}\"}}"#),
            16 => format!("{key}\"first{newline}\t{secret}"),
            17 => format!("{auth}: {scheme} \"first{newline}Via: x{newline}{secret}\""),
            18 => format!("{header}: Digest realm=\"{param}={secret}\", nonce=n"),
            19 => format!("{previous}x{separator}{auth}: {scheme} {secret}"),
            20 => format!("{key}\"first{newline}Call-ID: {uri}a:{secret}@h{newline}last\""),
            21 => format!(r#"{key}\"a\\\"b {secret}\""#),
            22 => format!("{key}\"first{newline}Via: {uri}u:x@h{newline}CSeq: 1 {secret}\""),
            23 => format!("{auth}: Digest {param}={newline}{value}"),
            24 => format!("{auth}: {scheme}{newline}{secret}"),
            25 => format!("{key}\"first{newline}UDP 127.0.0.1:1 -> 127.0.0.1:2{newline}{secret}\""),
            26 => format!("{auth}: Digest {param}={control}{value}"),
            _ => {
                visible = Some(public.as_str());
                format!(r#"{auth}: Digest {public},{fold}{param}="{secret}""#)
            }
        };
        check_case(&start, &fragment, &secret, visible);
    }
}
