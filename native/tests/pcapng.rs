use std::{fs, net::SocketAddr};
use zagsip_core::{
    diagnostics::{native_sip_log, system_log},
    model::{SipCapture, SipLog, Snapshot},
    pcapng::{self, MediaFrame},
    query::{logs, LogQuery},
};

const START: i64 = 1_767_225_600_123_456;

fn call() -> Vec<SipLog> {
    [
        ("INVITE sip:204@example.test SIP/2.0", "1 INVITE"),
        ("SIP/2.0 180 Ringing", "1 INVITE"),
        ("SIP/2.0 200 OK", "1 INVITE"),
        ("ACK sip:204@example.test SIP/2.0", "1 ACK"),
        ("BYE sip:204@example.test SIP/2.0", "2 BYE"),
        ("SIP/2.0 200 OK", "2 BYE"),
    ]
    .into_iter()
    .enumerate()
    .map(|(i, (first, cseq))| {
        let tx = !first.starts_with("SIP/");
        let local = "192.0.2.10:5080".parse().unwrap();
        let remote = "198.51.100.20:5060".parse().unwrap();
        let tag = if i == 0 { "" } else { ";tag=b" };
        let branch = match i {
            0..=2 => 1,
            3 => 2,
            _ => 3,
        };
        let raw = format!(
            "{first}\r\nVia: SIP/2.0/UDP {local};branch=z9hG4bK-{branch}\r\n\
            From: <sip:101@example.test>;tag=a\r\nTo: <sip:204@example.test>{tag}\r\n\
            Call-ID: flow@example.test\r\nCSeq: {cseq}\r\nContent-Length: 0\r\n\r\n"
        );
        native_sip_log(
            tx,
            "UDP",
            &raw,
            SipCapture {
                source: Some(if tx { local } else { remote }),
                destination: Some(if tx { remote } else { local }),
                captured_at_us: Some(START + i as i64 * 500_000),
            },
        )
    })
    .collect()
}

fn session() -> Vec<SipLog> {
    let mut logs = vec![system_log("never a packet", "info")];
    for (i, transport) in ["UDP", "TCP", "TLS", "WS", "WSS"].into_iter().enumerate() {
        let raw = format!("OPTIONS sip:204@example.test SIP/2.0\r\nVia: SIP/2.0/{transport} [2001:db8::1]:41234;branch=z9hG4bK-{i}\r\n\
            From: <sip:101@example.test>;tag=a\r\nTo: <sip:204@example.test>\r\n\
            Call-ID: options-{i}@example.test\r\nCSeq: 1 OPTIONS\r\nContent-Length: 0\r\n\r\n");
        logs.push(native_sip_log(
            true,
            transport,
            &raw,
            SipCapture {
                source: Some("[2001:db8::1]:41234".parse().unwrap()),
                destination: Some("[2001:db8::2]:5061".parse().unwrap()),
                captured_at_us: Some(START + [0, 1, 1, -1, 3][i]),
            },
        ));
    }
    let mut legacy = native_sip_log(false, "UDP", "SIP/2.0 200 OK\r\nCall-ID: options-0@example.test\r\nCSeq: 1 OPTIONS\r\nContent-Length: 0\r\n\r\n", SipCapture::default());
    legacy.time = "2026-01-01T00:00:01.456Z".into();
    logs.push(legacy);
    logs
}

fn le(bytes: &[u8]) -> u32 {
    u32::from_le_bytes(bytes[..4].try_into().unwrap())
}
fn be(bytes: &[u8]) -> u16 {
    u16::from_be_bytes(bytes[..2].try_into().unwrap())
}

fn block<'a>(input: &mut &'a [u8], kind: u32) -> &'a [u8] {
    assert_eq!(le(input), kind);
    let len = le(&input[4..]) as usize;
    assert_eq!(len % 4, 0);
    let (block, rest) = input.split_at(len);
    *input = rest;
    assert_eq!(le(&block[len - 4..]) as usize, len);
    &block[8..len - 4]
}

fn packets(mut data: &[u8]) -> Vec<(u64, &[u8], &str)> {
    let section = block(&mut data, 0x0a0d0d0a);
    assert_eq!(le(section), 0x1a2b3c4d);
    assert_eq!(le(&section[4..]), 1);
    assert_eq!(le(block(&mut data, 1)), 1);
    let mut result = vec![];
    while !data.is_empty() {
        let body = block(&mut data, 6);
        assert_eq!(le(body), 0);
        let time = (u64::from(le(&body[4..])) << 32) | u64::from(le(&body[8..]));
        let len = le(&body[12..]) as usize;
        assert_eq!(le(&body[16..]) as usize, len);
        let options = &body[20 + len.next_multiple_of(4)..];
        assert_eq!(&options[..2], &[1, 0]);
        let n = (le(options) >> 16) as usize;
        let comment = std::str::from_utf8(&options[4..4 + n]).unwrap();
        assert_eq!(&options[4 + n.next_multiple_of(4)..], &[0; 4]);
        result.push((time, &body[20..20 + len], comment));
    }
    result
}

fn check_sum(bytes: &[u8]) {
    let mut sum = 0u32;
    for (i, b) in bytes.iter().enumerate() {
        sum += u32::from(*b) << (if i % 2 == 0 { 8 } else { 0 });
    }
    assert_eq!(sum % 65535, 0);
}

fn check_datagram(frame: &[u8], src: SocketAddr, dst: SocketAddr, raw: &str) {
    let ip = &frame[14..];
    let (mut pseudo, udp) = match (src, dst) {
        (SocketAddr::V4(a), SocketAddr::V4(b)) => {
            assert_eq!(be(&frame[12..]), 0x0800);
            assert_eq!((ip[0], ip[9]), (0x45, 17));
            assert_eq!(be(&ip[2..]) as usize, ip.len());
            assert_eq!(&ip[12..16], &a.ip().octets());
            assert_eq!(&ip[16..20], &b.ip().octets());
            check_sum(&ip[..20]);
            (ip[12..20].to_vec(), &ip[20..])
        }
        (SocketAddr::V6(a), SocketAddr::V6(b)) => {
            assert_eq!(be(&frame[12..]), 0x86dd);
            assert_eq!((ip[0] >> 4, ip[6]), (6, 17));
            assert_eq!(be(&ip[4..]) as usize, ip.len() - 40);
            assert_eq!(&ip[8..24], &a.ip().octets());
            assert_eq!(&ip[24..40], &b.ip().octets());
            (ip[8..40].to_vec(), &ip[40..])
        }
        _ => panic!(),
    };
    assert_eq!(be(udp), src.port());
    assert_eq!(be(&udp[2..]), dst.port());
    assert_eq!(be(&udp[4..]) as usize, udp.len());
    assert_ne!(be(&udp[6..]), 0);
    pseudo.extend([0, 17]);
    pseudo.extend(&udp[4..6]);
    pseudo.extend(udp);
    check_sum(&pseudo);
    assert_eq!(&udp[8..], raw.as_bytes());
}

#[test]
fn golden_call_and_session() {
    for (name, logs) in [("call", call()), ("session", session())] {
        let mut data = vec![];
        pcapng::write(&mut data, &logs, []).unwrap();
        let expected = fs::read(format!("tests/golden/{name}.pcapng")).unwrap();
        assert_eq!(data, expected, "{name} capture changed");
        let packets = packets(&data);
        let sip: Vec<_> = logs.iter().filter(|l| l.direction != "system").collect();
        assert_eq!(packets.len(), sip.len());
        for ((time, frame, comment), log) in packets.into_iter().zip(sip) {
            assert!(comment.contains(log.transport.as_ref().unwrap()));
            if let Some(us) = log.capture.captured_at_us {
                assert_eq!(time, us as u64);
                assert!(!comment.contains("placeholder"));
                check_datagram(
                    frame,
                    log.capture.source.unwrap(),
                    log.capture.destination.unwrap(),
                    &log.raw,
                );
            } else {
                assert_eq!(time, 1_767_225_601_456_000);
                assert!(comment.contains("placeholder"));
                check_datagram(
                    frame,
                    "192.0.2.2:5060".parse().unwrap(),
                    "192.0.2.1:5060".parse().unwrap(),
                    &log.raw,
                );
            }
        }
    }
}

#[test]
fn media_interleaves_with_signaling_and_survives_the_last_message() {
    let logs = call();
    let media = [-1, 0, 1, 500001].map(|offset| {
        Ok(MediaFrame {
            captured_at_us: (START + offset) as u64,
            ethernet: vec![0x42; 60],
        })
    });
    let mut data = vec![];
    pcapng::write(&mut data, &logs[..2], media).unwrap();
    let frames = packets(&data);
    assert_eq!(
        frames
            .iter()
            .map(|p| p.0 as i64 - START)
            .collect::<Vec<_>>(),
        [-1, 0, 0, 1, 500000, 500001]
    );
    for (i, (_, frame, _)) in frames.iter().enumerate() {
        assert_eq!(*frame == [0x42; 60], !matches!(i, 1 | 4));
    }
}

#[test]
fn filtered_session_keeps_non_call_signaling_and_only_stored_text() {
    let mut snapshot = Snapshot::default();
    snapshot.logs = session();
    let mut registration = native_sip_log(
        true,
        "TLS",
        "REGISTER sip:example.test SIP/2.0\r\nCall-ID: line@example.test\r\n\
         Authorization: Digest username=\"alex\", response=\"private-digest\"\r\n\
         Contact: <sip:alex:private-sip@example.test>\r\n\r\n\
         turn_password=private-turn\r\na=ice-pwd:private-ice\r\n",
        SipCapture::default(),
    );
    registration.summary = "private-summary".into();
    snapshot.logs.push(registration.clone());
    let query = LogQuery {
        call_id: "LINE@".into(),
        direction: "outbound".into(),
        ..Default::default()
    };
    let mut data = vec![];
    pcapng::write(&mut data, &logs(&snapshot, &query), []).unwrap();
    let frames = packets(&data);
    assert_eq!(frames.len(), 1);
    let (_, frame, comment) = frames[0];
    assert!(comment.contains("TLS") && comment.contains("placeholder"));
    assert!(!String::from_utf8_lossy(&data).contains("private-"));
    check_datagram(
        frame,
        "192.0.2.1:5060".parse().unwrap(),
        "192.0.2.2:5060".parse().unwrap(),
        &registration.raw,
    );
}

#[test]
fn empty_or_oversized_exports_do_not_replace_a_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test.pcapng");
    let mut logs = call();
    pcapng::save(&path, &logs).unwrap();
    let original = fs::read(&path).unwrap();
    assert!(pcapng::save(&path, &[system_log("event", "info")]).is_err());
    logs[1].raw = "x".repeat(65508);
    assert!(pcapng::save(&path, &logs).is_err());
    assert_eq!(fs::read(path).unwrap(), original);
}
