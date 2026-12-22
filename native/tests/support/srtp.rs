//! A raw SIP/RTP peer for SDES-SRTP tests. It answers with the engine's own key, so echoed
//! packets decrypt only when the engine really encrypts and authenticates them.
use super::loopback::{header, response};
use std::sync::{Arc, Mutex};
use tokio::net::UdpSocket;

/// RTP header plus 20 ms of G.711.
pub const PLAIN: usize = 172;
/// The same packet with the 80-bit authentication tag.
pub const ENCRYPTED: usize = PLAIN + 10;
pub const SUITE: &str = "AES_CM_128_HMAC_SHA1_80";
/// 30 bytes of synthetic master key and salt.
pub const KEY: &str = "c3ludGhldGljLXNydHAtbWFzdGVyLWtleS0wMDAx";

/// How the peer answers an offer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Answer {
    Encrypted,
    /// The offered profile without a key.
    NoKey,
    /// The offered profile with a key of the wrong length.
    ShortKey,
    /// Plain RTP/AVP, whatever was offered.
    Plain,
    /// `488 Not Acceptable Here`.
    Refused,
}

#[derive(Default)]
pub struct Seen {
    pub offers: Vec<String>,
    pub answers: Vec<String>,
    pub statuses: Vec<String>,
    /// Sizes of the received RTP packets.
    pub media: Vec<usize>,
    pub byes: usize,
}

pub struct Peer {
    pub address: String,
    pub seen: Arc<Mutex<Seen>>,
    pub sip: Arc<UdpSocket>,
    media_port: u16,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Peer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn sdp(port: u16, proto: &str, crypto: &str, direction: &str) -> String {
    format!("v=0\r\no=peer 1 1 IN IP4 127.0.0.1\r\ns=loopback\r\nc=IN IP4 127.0.0.1\r\nt=0 0\r\nm=audio {port} {proto} 0\r\na=rtpmap:0 PCMU/8000\r\n{crypto}a={direction}\r\n")
}

pub fn crypto(raw: &str) -> Option<&str> {
    raw.lines().find(|line| line.starts_with("a=crypto:"))
}

pub fn proto(raw: &str) -> &str {
    raw.lines()
        .find_map(|line| line.strip_prefix("m=audio "))
        .and_then(|line| line.split(' ').nth(1))
        .unwrap()
}

fn answer(request: &str, mode: Answer, address: &str, port: u16) -> String {
    let in_dialog = |text: String| text.replace(";tag=loopback;tag=loopback", ";tag=loopback");
    if mode == Answer::Refused {
        return in_dialog(response(request, "488 Not Acceptable Here", ""));
    }
    let line = match mode {
        Answer::Encrypted => format!("{}\r\n", crypto(request).expect("No key offered")),
        Answer::ShortKey => format!("a=crypto:1 {SUITE} inline:c2hvcnQ=\r\n"),
        _ => String::new(),
    };
    let profile = if mode == Answer::Plain {
        "RTP/AVP"
    } else {
        proto(request)
    };
    let direction = if request.contains("a=sendonly") {
        "recvonly"
    } else {
        "sendrecv"
    };
    let body = sdp(port, profile, &line, direction);
    in_dialog(response(
        request,
        "200 OK",
        &format!("Contact: <sip:peer@{address}>\r\nContent-Type: application/sdp\r\n"),
    ))
    .replace(
        "Content-Length: 0",
        &format!("Content-Length: {}", body.len()),
    ) + &body
}

impl Peer {
    pub async fn new(mode: Answer) -> Self {
        let sip = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
        let media = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let address = sip.local_addr().unwrap().to_string();
        let media_port = media.local_addr().unwrap().port();
        let seen = Arc::new(Mutex::new(Seen::default()));
        let (socket, log, own) = (sip.clone(), seen.clone(), address.clone());
        let task = tokio::spawn(async move {
            let (mut signal, mut packet) = ([0; 8192], [0; 2048]);
            loop {
                tokio::select! {
                    // Windows reports a closed remote port here; keep receiving.
                    received = media.recv_from(&mut packet) => {
                        let Ok((n, from)) = received else { continue };
                        log.lock().unwrap().media.push(n);
                        let _ = media.send_to(&packet[..n], from).await;
                    }
                    received = socket.recv_from(&mut signal) => {
                        let Ok((n, from)) = received else { continue };
                        let text = String::from_utf8_lossy(&signal[..n]).into_owned();
                        let reply = if text.starts_with("INVITE ") {
                            let reply = answer(&text, mode, &own, media_port);
                            log.lock().unwrap().offers.push(text);
                            Some(reply)
                        } else if text.starts_with("BYE ") {
                            log.lock().unwrap().byes += 1;
                            Some(response(&text, "200 OK", ""))
                        } else if text.starts_with("SIP/2.0 ") && header(&text, "CSeq") == "1 INVITE" {
                            let status = text[8..11].to_owned();
                            let ack = (!status.starts_with('1')).then(|| format!(
                                "ACK sip:dut@{from} SIP/2.0\r\nVia: SIP/2.0/UDP {own};branch=z9hG4bK-ack;rport\r\nFrom: {}\r\nTo: {}\r\nCall-ID: {}\r\nCSeq: 1 ACK\r\nMax-Forwards: 70\r\nContent-Length: 0\r\n\r\n",
                                header(&text, "From"), header(&text, "To"), header(&text, "Call-ID")
                            ));
                            let mut log = log.lock().unwrap();
                            log.statuses.push(status);
                            log.answers.push(text);
                            ack
                        } else {
                            None
                        };
                        if let Some(reply) = reply {
                            socket.send_to(reply.as_bytes(), from).await.unwrap();
                        }
                    }
                }
            }
        });
        Self {
            address,
            seen,
            sip,
            media_port,
            task,
        }
    }

    pub async fn invite(&self, port: u16, id: &str, profile: &str, crypto: &str) {
        let body = sdp(self.media_port, profile, crypto, "sendrecv");
        let from = &self.address;
        let invite = format!("INVITE sip:dut@127.0.0.1:{port} SIP/2.0\r\nVia: SIP/2.0/UDP {from};branch=z9hG4bK-{id};rport\r\nFrom: <sip:peer@{from}>;tag={id}\r\nTo: <sip:dut@127.0.0.1:{port}>\r\nCall-ID: {id}\r\nCSeq: 1 INVITE\r\nContact: <sip:peer@{from}>\r\nMax-Forwards: 70\r\nContent-Type: application/sdp\r\nContent-Length: {}\r\n\r\n{body}", body.len());
        self.sip
            .send_to(invite.as_bytes(), ("127.0.0.1", port))
            .await
            .unwrap();
    }

    /// Waits until the peer has seen what `predicate` describes.
    pub async fn wait(&self, what: &str, predicate: impl Fn(&Seen) -> bool) {
        for _ in 0..500 {
            if predicate(&self.seen.lock().unwrap()) {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        let seen = self.seen.lock().unwrap();
        panic!(
            "Peer did not see {what}: {} offers, statuses {:?}, {} RTP packets, {} BYE",
            seen.offers.len(),
            seen.statuses,
            seen.media.len(),
            seen.byes
        );
    }
}
