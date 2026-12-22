//! Minimal IPv4 loopback STUN/TURN responder for the embedded audio tests.
//! No external destinations. ChannelData is forwarded only to our synthetic peer.
use hmac::{Hmac, Mac};
use sha1::Sha1;
use std::{
    collections::{hash_map::Entry, HashMap},
    net::SocketAddr,
};
use tokio::net::UdpSocket;

pub const PASSWORD: &str = "synthetic-relay-only";
const BINDING: u16 = 1;
const ALLOCATE: u16 = 3;
const CHANNEL_BIND: u16 = 9;
const INTEGRITY: u16 = 8;

fn number(bytes: &[u8]) -> u16 {
    u16::from_be_bytes([bytes[0], bytes[1]])
}

fn attr(packet: &[u8], kind: u16) -> Option<(usize, &[u8])> {
    let mut pos = 20;
    while pos + 4 <= packet.len() {
        let len = number(&packet[pos + 2..]) as usize;
        if number(&packet[pos..]) == kind {
            return Some((pos, &packet[pos + 4..pos + 4 + len]));
        }
        pos += 4 + len.next_multiple_of(4);
    }
    None
}

fn append(packet: &mut Vec<u8>, kind: u16, data: &[u8]) {
    packet.extend(kind.to_be_bytes());
    packet.extend((data.len() as u16).to_be_bytes());
    packet.extend(data);
    packet.resize(packet.len().next_multiple_of(4), 0);
    let len = (packet.len() - 20) as u16;
    packet[2..4].copy_from_slice(&len.to_be_bytes());
}

fn address(port: u16) -> [u8; 8] {
    let [hi, lo] = (port ^ 0x2112).to_be_bytes();
    [0, 1, hi, lo, 127 ^ 0x21, 0x12, 0xa4, 1 ^ 0x42]
}

// Long-term credentials, with the length adjusted through MESSAGE-INTEGRITY.
fn signature(packet: &[u8], pos: usize) -> [u8; 20] {
    let key = md5::compute(format!("relay:loopback:{PASSWORD}"));
    let mut mac = Hmac::<Sha1>::new_from_slice(&key.0).unwrap();
    mac.update(&packet[..2]);
    mac.update(&((pos + 24 - 20) as u16).to_be_bytes());
    mac.update(&packet[4..pos]);
    mac.finalize().into_bytes().into()
}

pub async fn socket() -> UdpSocket {
    UdpSocket::bind("127.0.0.1:0").await.unwrap()
}

struct Allocation {
    mapped: UdpSocket,
    channel: Option<u16>,
}

pub struct Endpoint {
    server: UdpSocket,
    allocations: HashMap<SocketAddr, Allocation>,
    pub rejected: bool,
}

impl Endpoint {
    pub async fn new() -> Self {
        Self {
            server: socket().await,
            allocations: HashMap::new(),
            rejected: false,
        }
    }

    pub fn addr(&self) -> String {
        self.server.local_addr().unwrap().to_string()
    }

    pub async fn respond(&mut self, peer: &UdpSocket) {
        let mut buf = [0; 2048];
        let (n, client) = self.server.recv_from(&mut buf).await.unwrap();
        assert!(client.ip().is_loopback());
        let request = &buf[..n];
        let kind = number(request);
        if (0x4000..=0x7fff).contains(&kind) {
            let allocation = &self.allocations[&client];
            if allocation.channel == Some(kind) {
                allocation
                    .mapped
                    .send_to(&request[4..], peer.local_addr().unwrap())
                    .await
                    .unwrap();
            }
            return;
        }
        if !matches!(kind, BINDING | ALLOCATE | CHANNEL_BIND) {
            return;
        }
        assert_eq!(&request[4..8], &[0x21, 0x12, 0xa4, 0x42]);
        let mut reply = request[..20].to_vec();
        reply[0] = 1; // success
        let auth = attr(request, INTEGRITY);
        let valid = auth.is_some_and(|(pos, value)| {
            assert_eq!(attr(request, 6).unwrap().1, b"relay");
            signature(request, pos) == value
        });
        if kind != BINDING && !valid {
            self.rejected |= auth.is_some();
            reply[1] |= 0x10; // error response, 401 Unauthorized
            append(&mut reply, 9, b"\0\0\x04\x01Unauthorized");
            append(&mut reply, 0x14, b"loopback");
            append(&mut reply, 0x15, b"nonce");
        } else {
            if kind == CHANNEL_BIND {
                let channel = number(attr(request, 0x0c).unwrap().1);
                if attr(request, 0x12).unwrap().1 == address(peer.local_addr().unwrap().port()) {
                    self.allocations.get_mut(&client).unwrap().channel = Some(channel);
                }
            } else {
                // ICE may retransmit before it processes the first mapped address.
                let allocation = match self.allocations.entry(client) {
                    Entry::Occupied(entry) => entry.into_mut(),
                    Entry::Vacant(entry) => entry.insert(Allocation {
                        mapped: socket().await,
                        channel: None,
                    }),
                };
                let port = allocation.mapped.local_addr().unwrap().port();
                if kind == ALLOCATE {
                    append(&mut reply, 0x16, &address(port)); // XOR-RELAYED-ADDRESS
                    append(&mut reply, 0x0d, &600u32.to_be_bytes());
                }
                let public = if kind == BINDING { port } else { client.port() };
                append(&mut reply, 0x20, &address(public)); // XOR-MAPPED-ADDRESS
            }
            if auth.is_some() {
                let mac = signature(&reply, reply.len());
                append(&mut reply, INTEGRITY, &mac);
            }
        }
        self.server.send_to(&reply, client).await.unwrap();
    }

    pub fn has_port(&self, port: u16) -> bool {
        self.allocations
            .values()
            .any(|a| a.mapped.local_addr().unwrap().port() == port)
    }

    // Echo the DUT's 440 Hz PCMU tone with a distinct SSRC. For STUN the
    // "public" port maps back to the client. TURN uses the negotiated channel.
    pub async fn echo(&mut self, peer: &UdpSocket, port: u16, turn: bool) {
        let mut buf = [0; 2048];
        let mut packets = 0;
        while packets < 50 {
            tokio::select! {
                () = self.respond(peer) => continue,
                packet = peer.recv_from(&mut buf) => {
                    let (n, source) = packet.unwrap();
                    assert_eq!(buf[1] & 0x7f, 0);
                    assert!(buf[12..n].windows(2).any(|s| s[0] != s[1]));
                    let (&client, allocation) = self.allocations.iter()
                        .find(|(_, a)| a.mapped.local_addr().unwrap().port() == port).unwrap();
                    assert_eq!(source.port(), if turn { port } else { client.port() });
                    buf[8..12].copy_from_slice(&123456u32.to_be_bytes());
                    peer.send_to(&buf[..n], allocation.mapped.local_addr().unwrap()).await.unwrap();
                    let n = allocation.mapped.recv(&mut buf).await.unwrap();
                    if turn {
                        let mut frame = allocation.channel.unwrap().to_be_bytes().to_vec();
                        frame.extend((n as u16).to_be_bytes());
                        frame.extend(&buf[..n]);
                        self.server.send_to(&frame, client).await.unwrap();
                    } else {
                        peer.send_to(&buf[..n], client).await.unwrap();
                    }
                    packets += 1;
                }
            }
        }
    }
}

#[tokio::test]
async fn binding_retransmissions_keep_the_original_mapped_port() {
    let mut endpoint = Endpoint::new().await;
    let peer = socket().await;
    let client = socket().await;
    let request = b"\x00\x01\x00\x00\x21\x12\xa4\x42transaction1";
    let mut ports = [0; 2];
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        for port in &mut ports {
            client.send_to(request, endpoint.addr()).await.unwrap();
            endpoint.respond(&peer).await;
            let mut reply = [0; 64];
            let n = client.recv(&mut reply).await.unwrap();
            let (_, mapped) = attr(&reply[..n], 0x20).unwrap();
            *port = number(&mapped[2..]) ^ 0x2112;
        }
    })
    .await
    .unwrap();
    assert_eq!(ports[0], ports[1]);
    assert!(endpoint.has_port(ports[0]));
}
