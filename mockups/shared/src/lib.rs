//! Shared domain state, realistic SIP diagnostics, and design tokens
//! used by all four ZagSIP UI framework mockups (GPUI, egui, Iced, Floem).

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemeMode {
    Dark,
    Light,
}

impl ThemeMode {
    pub fn toggle(self) -> Self {
        match self {
            Self::Dark => Self::Light,
            Self::Light => Self::Dark,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Dark => "Light",
            Self::Light => "Dark",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    pub const fn hex(v: u32) -> Self {
        Self(((v >> 16) & 0xff) as u8, ((v >> 8) & 0xff) as u8, (v & 0xff) as u8)
    }

    pub const fn as_u32(self) -> u32 {
        ((self.0 as u32) << 16) | ((self.1 as u32) << 8) | (self.2 as u32)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub bg: Rgb,
    pub surface: Rgb,
    pub surface_alt: Rgb,
    pub surface_hover: Rgb,
    pub border: Rgb,
    pub border_subtle: Rgb,
    pub text: Rgb,
    pub text_secondary: Rgb,
    pub text_muted: Rgb,
    pub accent: Rgb,
    pub accent_hover: Rgb,
    pub accent_soft: Rgb,
    pub accent_text: Rgb,
    pub inbound: Rgb,
    pub inbound_soft: Rgb,
    pub warn: Rgb,
    pub warn_soft: Rgb,
    pub danger: Rgb,
    pub danger_hover: Rgb,
    pub danger_soft: Rgb,
    pub selected: Rgb,
    pub code_bg: Rgb,
}

impl Palette {
    pub const fn for_mode(mode: ThemeMode) -> Self {
        match mode {
            ThemeMode::Dark => Self {
                bg: Rgb::hex(0x0B0F14),
                surface: Rgb::hex(0x121821),
                surface_alt: Rgb::hex(0x18212E),
                surface_hover: Rgb::hex(0x202C3D),
                border: Rgb::hex(0x263447),
                border_subtle: Rgb::hex(0x1B2533),
                text: Rgb::hex(0xF1F5F9),
                text_secondary: Rgb::hex(0x94A3B8),
                text_muted: Rgb::hex(0x64748B),
                accent: Rgb::hex(0x10B981),
                accent_hover: Rgb::hex(0x059669),
                accent_soft: Rgb::hex(0x0D2E25),
                accent_text: Rgb::hex(0x34D399),
                inbound: Rgb::hex(0x38BDF8),
                inbound_soft: Rgb::hex(0x0D2538),
                warn: Rgb::hex(0xF59E0B),
                warn_soft: Rgb::hex(0x2F220B),
                danger: Rgb::hex(0xF43F5E),
                danger_hover: Rgb::hex(0xE11D48),
                danger_soft: Rgb::hex(0x35121B),
                selected: Rgb::hex(0x1A2B40),
                code_bg: Rgb::hex(0x080C11),
            },
            ThemeMode::Light => Self {
                bg: Rgb::hex(0xF3F6FA),
                surface: Rgb::hex(0xFFFFFF),
                surface_alt: Rgb::hex(0xF1F5F9),
                surface_hover: Rgb::hex(0xE6EDF5),
                border: Rgb::hex(0xD8E1EC),
                border_subtle: Rgb::hex(0xE8EEF5),
                text: Rgb::hex(0x0F172A),
                text_secondary: Rgb::hex(0x475569),
                text_muted: Rgb::hex(0x64748B),
                accent: Rgb::hex(0x0D9488),
                accent_hover: Rgb::hex(0x0F766E),
                accent_soft: Rgb::hex(0xE6F7F4),
                accent_text: Rgb::hex(0x0F766E),
                inbound: Rgb::hex(0x0284C7),
                inbound_soft: Rgb::hex(0xE0F2FE),
                warn: Rgb::hex(0xB45309),
                warn_soft: Rgb::hex(0xFEF3C7),
                danger: Rgb::hex(0xE11D48),
                danger_hover: Rgb::hex(0xBE123C),
                danger_soft: Rgb::hex(0xFFE4E6),
                selected: Rgb::hex(0xE4EFFB),
                code_bg: Rgb::hex(0xF8FAFC),
            },
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Workspace,
    History,
    Settings,
    AiAccess,
}

impl Tab {
    pub const ALL: [Tab; 4] = [Tab::Workspace, Tab::History, Tab::Settings, Tab::AiAccess];

    pub fn label(self) -> &'static str {
        match self {
            Tab::Workspace => "Workspace",
            Tab::History => "History",
            Tab::Settings => "Settings",
            Tab::AiAccess => "AI Access",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogDirection {
    In,
    Out,
    Sys,
}

impl LogDirection {
    pub fn label(self) -> &'static str {
        match self {
            Self::In => "IN",
            Self::Out => "OUT",
            Self::Sys => "SYS",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogFilter {
    Sip,
    Inbound,
    Outbound,
    Events,
    All,
}

impl LogFilter {
    pub const ALL: [LogFilter; 5] = [
        LogFilter::Sip,
        LogFilter::Inbound,
        LogFilter::Outbound,
        LogFilter::Events,
        LogFilter::All,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Sip => "SIP",
            Self::Inbound => "Inbound",
            Self::Outbound => "Outbound",
            Self::Events => "Events",
            Self::All => "All",
        }
    }

    pub fn matches(self, dir: LogDirection) -> bool {
        match self {
            Self::Sip => matches!(dir, LogDirection::In | LogDirection::Out),
            Self::Inbound => dir == LogDirection::In,
            Self::Outbound => dir == LogDirection::Out,
            Self::Events => dir == LogDirection::Sys,
            Self::All => true,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Account {
    pub id: &'static str,
    pub label: &'static str,
    pub identity: &'static str,
    pub server: &'static str,
    pub transport: &'static str,
    pub registered: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CallPhase {
    Active,
    Held,
    Incoming,
}

impl CallPhase {
    pub fn label(self) -> &'static str {
        match self {
            Self::Active => "In call",
            Self::Held => "On hold",
            Self::Incoming => "Incoming call",
        }
    }
}

#[derive(Clone, Debug)]
pub struct ActiveCall {
    pub peer_name: String,
    pub peer_uri: String,
    pub phase: CallPhase,
    pub duration: String,
    pub muted: bool,
    pub codec: &'static str,
}

#[derive(Clone, Debug)]
pub struct RecentCall {
    pub peer_name: &'static str,
    pub number: &'static str,
    pub direction: &'static str,
    pub when: &'static str,
    pub duration: &'static str,
    pub account: &'static str,
}

#[derive(Clone, Debug)]
pub struct SipLogEntry {
    pub id: usize,
    pub time: String,
    pub dir: LogDirection,
    pub summary: String,
    pub transport: &'static str,
    pub response_code: u16,
    pub call_id: String,
    pub raw: String,
}

pub const DIALPAD_KEYS: [(&str, &str); 12] = [
    ("1", ""),
    ("2", "ABC"),
    ("3", "DEF"),
    ("4", "GHI"),
    ("5", "JKL"),
    ("6", "MNO"),
    ("7", "PQRS"),
    ("8", "TUV"),
    ("9", "WXYZ"),
    ("*", ""),
    ("0", "+"),
    ("#", ""),
];

#[derive(Clone, Debug)]
pub struct MockupState {
    pub theme: ThemeMode,
    pub tab: Tab,
    pub accounts: Vec<Account>,
    pub selected_account: usize,
    pub connected: bool,
    pub active_call: Option<ActiveCall>,
    pub dial_input: String,
    pub recent_calls: Vec<RecentCall>,
    pub logs: Vec<SipLogEntry>,
    pub selected_log: usize,
    pub log_filter: LogFilter,
    pub search_query: String,
    pub mcp_enabled: bool,
    pub status_banner: Option<String>,
    next_log_id: usize,
}

impl Default for MockupState {
    fn default() -> Self {
        Self::new()
    }
}

impl MockupState {
    pub fn new() -> Self {
        let accounts = vec![
            Account {
                id: "acct-work",
                label: "Work PBX",
                identity: "sip:alex@pbx.zagsip.io",
                server: "pbx.zagsip.io:5061",
                transport: "TLS",
                registered: true,
            },
            Account {
                id: "acct-lab",
                label: "Asterisk Lab",
                identity: "sip:1001@10.0.4.20",
                server: "10.0.4.20:5060",
                transport: "UDP",
                registered: true,
            },
            Account {
                id: "acct-trunk",
                label: "Carrier Staging",
                identity: "sip:noc@edge.voip.example",
                server: "edge.voip.example:5061",
                transport: "TLS",
                registered: false,
            },
        ];

        let recent_calls = vec![
            RecentCall {
                peer_name: "Sarah Chen",
                number: "204",
                direction: "Outbound",
                when: "14:18",
                duration: "04:18",
                account: "Work PBX",
            },
            RecentCall {
                peer_name: "NOC Bridge",
                number: "sip:bridge@pbx.zagsip.io",
                direction: "Inbound",
                when: "13:02",
                duration: "18:45",
                account: "Work PBX",
            },
            RecentCall {
                peer_name: "Echo Test",
                number: "*43",
                direction: "Outbound",
                when: "11:40",
                duration: "00:32",
                account: "Asterisk Lab",
            },
            RecentCall {
                peer_name: "Marcus Rivera",
                number: "+14155550192",
                direction: "Missed",
                when: "Yesterday",
                duration: "00:00",
                account: "Work PBX",
            },
        ];

        let logs = vec![
            SipLogEntry {
                id: 1,
                time: "14:17:58.104".into(),
                dir: LogDirection::Sys,
                summary: "baresip 4.12.0 engine ready · TLS/SRTP enabled".into(),
                transport: "SYS",
                response_code: 0,
                call_id: "-".into(),
                raw: "2026-12-08 14:17:58.104 [engine] baresip 4.12.0 initialized\nAudio: default PipeWire sink/source (48000 Hz, opus)\nTLS CA bundle loaded, SRTP mandatory for Work PBX".into(),
            },
            SipLogEntry {
                id: 2,
                time: "14:17:58.420".into(),
                dir: LogDirection::Out,
                summary: "REGISTER sip:pbx.zagsip.io".into(),
                transport: "TLS",
                response_code: 0,
                call_id: "reg-8f3c91a2@zagsip".into(),
                raw: "REGISTER sip:pbx.zagsip.io SIP/2.0\nVia: SIP/2.0/TLS 192.168.1.42:52814;branch=z9hG4bK84f19a;rport\nFrom: \"Alex\" <sip:alex@pbx.zagsip.io>;tag=7c210e\nTo: <sip:alex@pbx.zagsip.io>\nCall-ID: reg-8f3c91a2@zagsip\nCSeq: 1 REGISTER\nContact: <sip:alex@192.168.1.42:52814;transport=tls>\nExpires: 600\nUser-Agent: ZagSIP/0.1\nContent-Length: 0".into(),
            },
            SipLogEntry {
                id: 3,
                time: "14:17:58.478".into(),
                dir: LogDirection::In,
                summary: "401 Unauthorized · REGISTER".into(),
                transport: "TLS",
                response_code: 401,
                call_id: "reg-8f3c91a2@zagsip".into(),
                raw: "SIP/2.0 401 Unauthorized\nVia: SIP/2.0/TLS 192.168.1.42:52814;branch=z9hG4bK84f19a;received=203.0.113.18\nFrom: \"Alex\" <sip:alex@pbx.zagsip.io>;tag=7c210e\nTo: <sip:alex@pbx.zagsip.io>;tag=pbx-991a\nCall-ID: reg-8f3c91a2@zagsip\nCSeq: 1 REGISTER\nWWW-Authenticate: Digest realm=\"pbx.zagsip.io\", nonce=\"[REDACTED]\", algorithm=SHA-256\nContent-Length: 0".into(),
            },
            SipLogEntry {
                id: 4,
                time: "14:17:58.540".into(),
                dir: LogDirection::In,
                summary: "200 OK · REGISTER (Expires: 600s)".into(),
                transport: "TLS",
                response_code: 200,
                call_id: "reg-8f3c91a2@zagsip".into(),
                raw: "SIP/2.0 200 OK\nVia: SIP/2.0/TLS 192.168.1.42:52814;branch=z9hG4bK91b4cc;received=203.0.113.18\nFrom: \"Alex\" <sip:alex@pbx.zagsip.io>;tag=7c210e\nTo: <sip:alex@pbx.zagsip.io>;tag=pbx-992b\nCall-ID: reg-8f3c91a2@zagsip\nCSeq: 2 REGISTER\nContact: <sip:alex@203.0.113.18:52814;transport=tls>;expires=600\nContent-Length: 0".into(),
            },
            SipLogEntry {
                id: 5,
                time: "14:18:12.015".into(),
                dir: LogDirection::Out,
                summary: "INVITE sip:204@pbx.zagsip.io".into(),
                transport: "TLS",
                response_code: 0,
                call_id: "call-44d9e0f1@zagsip".into(),
                raw: "INVITE sip:204@pbx.zagsip.io SIP/2.0\nVia: SIP/2.0/TLS 192.168.1.42:52814;branch=z9hG4bK77c310;rport\nFrom: \"Alex\" <sip:alex@pbx.zagsip.io>;tag=4f082a\nTo: \"Sarah Chen\" <sip:204@pbx.zagsip.io>\nCall-ID: call-44d9e0f1@zagsip\nCSeq: 1 INVITE\nContact: <sip:alex@192.168.1.42:52814;transport=tls>\nContent-Type: application/sdp\nContent-Length: 284\n\nv=0\no=- 190382 190382 IN IP4 192.168.1.42\ns=ZagSIP\nc=IN IP4 192.168.1.42\nt=0 0\nm=audio 49172 RTP/SAVP 111 0 8\na=rtpmap:111 opus/48000/2\na=fmtp:111 minptime=10;useinbandfec=1\na=crypto:1 AES_CM_128_HMAC_SHA1_80 inline:[REDACTED]\na=sendrecv".into(),
            },
            SipLogEntry {
                id: 6,
                time: "14:18:12.091".into(),
                dir: LogDirection::In,
                summary: "180 Ringing · INVITE".into(),
                transport: "TLS",
                response_code: 180,
                call_id: "call-44d9e0f1@zagsip".into(),
                raw: "SIP/2.0 180 Ringing\nVia: SIP/2.0/TLS 192.168.1.42:52814;branch=z9hG4bK77c310\nFrom: \"Alex\" <sip:alex@pbx.zagsip.io>;tag=4f082a\nTo: \"Sarah Chen\" <sip:204@pbx.zagsip.io>;tag=sarah-71c\nCall-ID: call-44d9e0f1@zagsip\nCSeq: 1 INVITE\nContent-Length: 0".into(),
            },
            SipLogEntry {
                id: 7,
                time: "14:18:14.882".into(),
                dir: LogDirection::In,
                summary: "200 OK · INVITE (SDP: opus/48000)".into(),
                transport: "TLS",
                response_code: 200,
                call_id: "call-44d9e0f1@zagsip".into(),
                raw: "SIP/2.0 200 OK\nVia: SIP/2.0/TLS 192.168.1.42:52814;branch=z9hG4bK77c310\nFrom: \"Alex\" <sip:alex@pbx.zagsip.io>;tag=4f082a\nTo: \"Sarah Chen\" <sip:204@pbx.zagsip.io>;tag=sarah-71c\nCall-ID: call-44d9e0f1@zagsip\nCSeq: 1 INVITE\nContact: <sip:204@10.20.0.14:5061;transport=tls>\nContent-Type: application/sdp\nContent-Length: 241\n\nv=0\no=pbx 9912 9912 IN IP4 10.20.0.14\ns=PBX Media\nc=IN IP4 10.20.0.14\nt=0 0\nm=audio 30124 RTP/SAVP 111\na=rtpmap:111 opus/48000/2\na=sendrecv".into(),
            },
            SipLogEntry {
                id: 8,
                time: "14:18:14.890".into(),
                dir: LogDirection::Out,
                summary: "ACK sip:204@10.20.0.14:5061".into(),
                transport: "TLS",
                response_code: 0,
                call_id: "call-44d9e0f1@zagsip".into(),
                raw: "ACK sip:204@10.20.0.14:5061;transport=tls SIP/2.0\nVia: SIP/2.0/TLS 192.168.1.42:52814;branch=z9hG4bK91e0aa;rport\nFrom: \"Alex\" <sip:alex@pbx.zagsip.io>;tag=4f082a\nTo: \"Sarah Chen\" <sip:204@pbx.zagsip.io>;tag=sarah-71c\nCall-ID: call-44d9e0f1@zagsip\nCSeq: 1 ACK\nContent-Length: 0".into(),
            },
        ];

        Self {
            theme: ThemeMode::Dark,
            tab: Tab::Workspace,
            accounts,
            selected_account: 0,
            connected: true,
            active_call: Some(ActiveCall {
                peer_name: "Sarah Chen".into(),
                peer_uri: "sip:204@pbx.zagsip.io".into(),
                phase: CallPhase::Active,
                duration: "04:18".into(),
                muted: false,
                codec: "Opus 48kHz · 14ms · SRTP",
            }),
            dial_input: String::new(),
            recent_calls,
            logs,
            selected_log: 7,
            log_filter: LogFilter::Sip,
            search_query: String::new(),
            mcp_enabled: false,
            status_banner: None,
            next_log_id: 9,
        }
    }

    pub fn palette(&self) -> Palette {
        Palette::for_mode(self.theme)
    }

    pub fn current_account(&self) -> &Account {
        &self.accounts[self.selected_account]
    }

    pub fn cycle_account(&mut self) {
        self.selected_account = (self.selected_account + 1) % self.accounts.len();
        let label = self.current_account().label;
        let id = self.current_account().identity;
        self.push_log(
            LogDirection::Sys,
            format!("Switched active account to {label} ({id})"),
            "SYS",
            0,
            "-",
            format!("Account switch completed.\nActive identity: {id}\nTransport: {}", self.current_account().transport),
        );
    }

    pub fn toggle_connection(&mut self) {
        self.connected = !self.connected;
        if !self.connected {
            self.active_call = None;
            self.push_log(
                LogDirection::Sys,
                "Disconnected from registrar".into(),
                "SYS",
                0,
                "-",
                "User requested disconnect. SIP stack remains warm; registration cleared.".into(),
            );
        } else {
            let server = self.current_account().server;
            let transport = self.current_account().transport;
            self.push_log(
                LogDirection::In,
                format!("200 OK · REGISTER {server}"),
                transport,
                200,
                "reg-reconnect@zagsip",
                format!("SIP/2.0 200 OK\nServer: {server}\nTransport: {transport}\nExpires: 600"),
            );
        }
    }

    pub fn press_digit(&mut self, digit: &str) {
        if self.active_call.is_some() {
            self.push_log(
                LogDirection::Out,
                format!("DTMF RFC4733 digit '{digit}'"),
                self.current_account().transport,
                0,
                "call-44d9e0f1@zagsip",
                format!("RTP telephone-event (RFC 4733)\nDigit: {digit}\nDuration: 160ms"),
            );
            self.status_banner = Some(format!("Sent DTMF tone {digit}"));
        } else {
            self.dial_input.push_str(digit);
        }
    }

    pub fn backspace(&mut self) {
        self.dial_input.pop();
    }

    pub fn start_dial(&mut self) {
        if !self.connected || self.dial_input.trim().is_empty() {
            return;
        }
        let target = self.dial_input.trim().to_string();
        let uri = if target.contains('@') || target.starts_with("sip:") {
            target.clone()
        } else {
            format!("sip:{target}@pbx.zagsip.io")
        };
        let transport = self.current_account().transport;
        self.active_call = Some(ActiveCall {
            peer_name: target.clone(),
            peer_uri: uri.clone(),
            phase: CallPhase::Active,
            duration: "00:01".into(),
            muted: false,
            codec: "Opus 48kHz · 12ms · SRTP",
        });
        self.push_log(
            LogDirection::Out,
            format!("INVITE {uri}"),
            transport,
            0,
            "call-new@zagsip",
            format!("INVITE {uri} SIP/2.0\nFrom: <{}>\nTo: <{uri}>\nCall-ID: call-new@zagsip\nCSeq: 1 INVITE\nContent-Type: application/sdp", self.current_account().identity),
        );
        self.push_log(
            LogDirection::In,
            "200 OK · INVITE".into(),
            transport,
            200,
            "call-new@zagsip",
            format!("SIP/2.0 200 OK\nTo: <{uri}>\nCall-ID: call-new@zagsip\nCSeq: 1 INVITE\nContent-Type: application/sdp"),
        );
        self.status_banner = None;
    }

    pub fn simulate_incoming(&mut self) {
        self.connected = true;
        self.active_call = Some(ActiveCall {
            peer_name: "Marcus Rivera".into(),
            peer_uri: "sip:+14155550192@pbx.zagsip.io".into(),
            phase: CallPhase::Incoming,
            duration: "00:00".into(),
            muted: false,
            codec: "Opus 48kHz · SRTP",
        });
        let transport = self.current_account().transport;
        self.push_log(
            LogDirection::In,
            "INVITE sip:alex@pbx.zagsip.io (Marcus Rivera)".into(),
            transport,
            0,
            "call-in-77a@zagsip",
            "INVITE sip:alex@192.168.1.42:52814;transport=tls SIP/2.0\nFrom: \"Marcus Rivera\" <sip:+14155550192@pbx.zagsip.io>;tag=m910\nTo: <sip:alex@pbx.zagsip.io>\nCall-ID: call-in-77a@zagsip\nCSeq: 1 INVITE\nContent-Type: application/sdp".into(),
        );
    }

    pub fn answer_call(&mut self) {
        if let Some(call) = &mut self.active_call {
            call.phase = CallPhase::Active;
            call.duration = "00:01".into();
        }
        let transport = self.current_account().transport;
        self.push_log(
            LogDirection::Out,
            "200 OK · INVITE (Answered)".into(),
            transport,
            200,
            "call-in-77a@zagsip",
            "SIP/2.0 200 OK\nCall-ID: call-in-77a@zagsip\nCSeq: 1 INVITE\nContent-Type: application/sdp".into(),
        );
    }

    pub fn hangup_call(&mut self) {
        if let Some(call) = self.active_call.take() {
            let transport = self.current_account().transport;
            let verb = if call.phase == CallPhase::Incoming {
                "603 Decline"
            } else {
                "BYE"
            };
            self.push_log(
                LogDirection::Out,
                format!("{verb} {}", call.peer_uri),
                transport,
                if verb.starts_with("603") { 603 } else { 0 },
                "call-44d9e0f1@zagsip",
                format!("{verb} {} SIP/2.0\nCall-ID: call-44d9e0f1@zagsip\nContent-Length: 0", call.peer_uri),
            );
        }
        self.status_banner = None;
    }

    pub fn toggle_mute(&mut self) {
        if let Some(call) = &mut self.active_call {
            call.muted = !call.muted;
        }
    }

    pub fn toggle_hold(&mut self) {
        if let Some(call) = &mut self.active_call {
            call.phase = match call.phase {
                CallPhase::Active => CallPhase::Held,
                CallPhase::Held => CallPhase::Active,
                CallPhase::Incoming => CallPhase::Incoming,
            };
        }
    }

    pub fn filtered_logs(&self) -> Vec<&SipLogEntry> {
        let q = self.search_query.trim().to_lowercase();
        self.logs
            .iter()
            .filter(|entry| {
                self.log_filter.matches(entry.dir)
                    && (q.is_empty()
                        || entry.summary.to_lowercase().contains(&q)
                        || entry.raw.to_lowercase().contains(&q)
                        || entry.call_id.to_lowercase().contains(&q))
            })
            .collect()
    }

    pub fn selected_log_entry(&self) -> Option<&SipLogEntry> {
        self.logs
            .iter()
            .find(|e| e.id == self.selected_log)
            .or_else(|| self.logs.last())
    }

    pub fn clear_logs(&mut self) {
        self.logs.clear();
        self.selected_log = 0;
    }

    fn push_log(
        &mut self,
        dir: LogDirection,
        summary: String,
        transport: &'static str,
        response_code: u16,
        call_id: &str,
        raw: String,
    ) {
        let id = self.next_log_id;
        self.next_log_id += 1;
        let secs = 15 + (id % 45);
        self.logs.push(SipLogEntry {
            id,
            time: format!("14:22:{secs:02}.{:03}", (id * 137) % 1000),
            dir,
            summary,
            transport,
            response_code,
            call_id: call_id.to_string(),
            raw,
        });
        self.selected_log = id;
    }
}
