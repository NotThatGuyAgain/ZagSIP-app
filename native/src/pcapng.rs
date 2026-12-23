//! Reconstruct Ethernet/IP/UDP packets from the redacted capture, never wire SIP.
use crate::model::SipLog;
use std::{
    io::{self, Write},
    net::{IpAddr, SocketAddr},
    path::Path,
};

/// Write beside the destination so even a late encoding error leaves it intact.
pub fn save(path: &Path, logs: &[SipLog]) -> io::Result<()> {
    let mut file = tempfile::NamedTempFile::new_in(path.parent().unwrap_or(Path::new(".")))?;
    write(io::BufWriter::new(file.as_file_mut()), logs, [])?;
    file.persist(path)?;
    Ok(())
}

/// A complete Ethernet frame from a timestamp-ordered RTP/RTCP capture.
/// The SIP-only desktop does not open audio files.
pub struct MediaFrame {
    pub captured_at_us: u64,
    pub ethernet: Vec<u8>,
}

/// Merge with at most one buffered media frame. Never reorder SIP on a clock
/// adjustment. For equal timestamps put signaling before media.
pub fn write(
    mut out: impl Write,
    logs: &[SipLog],
    media: impl IntoIterator<Item = io::Result<MediaFrame>>,
) -> io::Result<()> {
    // Little-endian section, version 1.0, unknown section length. One Ethernet
    // interface with no snap length limit and the default microsecond clock.
    block(
        &mut out,
        0x0a0d0d0a,
        &[
            0x4d, 0x3c, 0x2b, 0x1a, 1, 0, 0, 0, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
        ],
    )?;
    block(&mut out, 1, &[1, 0, 0, 0, 0, 0, 0, 0])?;

    let mut media = media.into_iter();
    let mut next = media.next().transpose()?;
    let mut written = false;
    for log in logs
        .iter()
        .filter(|l| matches!(l.direction.as_str(), "inbound" | "outbound" | "unknown"))
    {
        let time = log
            .capture
            .captured_at_us
            .or_else(|| {
                chrono::DateTime::parse_from_rfc3339(&log.time)
                    .ok()
                    .map(|t| t.timestamp_micros())
            })
            .and_then(|t| u64::try_from(t).ok())
            .ok_or_else(|| invalid("Invalid SIP capture time"))?;
        while let Some(frame) = next.take_if(|f| f.captured_at_us < time) {
            packet(&mut out, frame.captured_at_us, &frame.ethernet, "RTP/RTCP")?;
            next = media.next().transpose()?;
        }
        let (source, destination, placeholder) = endpoints(log);
        let transport = log
            .transport
            .as_deref()
            .filter(|t| matches!(*t, "UDP" | "TCP" | "TLS" | "WS" | "WSS"))
            .unwrap_or("unknown");
        let mut comment = format!("SIP original transport: {transport}");
        if placeholder {
            comment.push_str("; placeholder endpoints");
        }
        let frame = udp_frame(
            source,
            destination,
            log.raw.as_bytes(),
            log.direction == "inbound",
        )?;
        packet(&mut out, time, &frame, &comment)?;
        written = true;
    }
    while let Some(frame) = next {
        packet(&mut out, frame.captured_at_us, &frame.ethernet, "RTP/RTCP")?;
        written = true;
        next = media.next().transpose()?;
    }
    if !written {
        return Err(invalid("No captured packets to export"));
    }
    out.flush()
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn endpoints(log: &SipLog) -> (SocketAddr, SocketAddr, bool) {
    if let (Some(src), Some(dst)) = (log.capture.source, log.capture.destination) {
        if src.is_ipv4() == dst.is_ipv4() {
            return (src, dst, false);
        }
    }
    let local = SocketAddr::from(([192, 0, 2, 1], 5060));
    let remote = SocketAddr::from(([192, 0, 2, 2], 5060));
    if log.direction == "inbound" {
        (remote, local, true)
    } else {
        (local, remote, true)
    }
}

fn block(out: &mut impl Write, kind: u32, body: &[u8]) -> io::Result<()> {
    let length = (body.len() as u32 + 12).to_le_bytes();
    out.write_all(&kind.to_le_bytes())?;
    out.write_all(&length)?;
    out.write_all(body)?;
    out.write_all(&length)
}

fn packet(out: &mut impl Write, time: u64, frame: &[u8], comment: &str) -> io::Result<()> {
    let mut body = Vec::with_capacity(frame.len() + comment.len() + 36);
    let len = frame.len() as u32;
    for field in [0, (time >> 32) as u32, time as u32, len, len] {
        body.extend(field.to_le_bytes());
    }
    body.extend(frame);
    body.resize(body.len().next_multiple_of(4), 0);
    body.extend(1u16.to_le_bytes()); // opt_comment
    body.extend((comment.len() as u16).to_le_bytes());
    body.extend(comment.as_bytes());
    body.resize(body.len().next_multiple_of(4), 0);
    body.extend([0; 4]); // opt_endofopt
    block(out, 6, &body)
}

fn udp_frame(src: SocketAddr, dst: SocketAddr, data: &[u8], inbound: bool) -> io::Result<Vec<u8>> {
    let too_large = || invalid("SIP message too large for UDP. Use Export JSON instead.");
    let len = u16::try_from(8 + data.len()).map_err(|_| too_large())?;
    let mut frame = Vec::with_capacity(62 + data.len());
    let (to, from) = if inbound { (1, 2) } else { (2, 1) };
    frame.extend([2, 0, 0, 0, 0, to, 2, 0, 0, 0, 0, from]);

    let addresses = match (src.ip(), dst.ip()) {
        (IpAddr::V4(a), IpAddr::V4(b)) => {
            frame.extend([0x08, 0x00, 0x45, 0]);
            frame.extend(len.checked_add(20).ok_or_else(too_large)?.to_be_bytes());
            frame.extend([0, 0, 0x40, 0, 64, 17, 0, 0]);
            frame.extend(a.octets());
            frame.extend(b.octets());
            let check = checksum(sum(&frame[14..]));
            frame[24..26].copy_from_slice(&check.to_be_bytes());
            &frame[26..]
        }
        (IpAddr::V6(a), IpAddr::V6(b)) => {
            frame.extend([0x86, 0xdd, 0x60, 0, 0, 0]);
            frame.extend(len.to_be_bytes());
            frame.extend([17, 64]);
            frame.extend(a.octets());
            frame.extend(b.octets());
            &frame[22..]
        }
        _ => return Err(invalid("Incompatible IP addresses")),
    };
    // Both pseudo-headers sum to the address words, UDP protocol and length.
    let pseudo = sum(addresses) + 17 + u32::from(len);
    let udp = frame.len();
    frame.extend(src.port().to_be_bytes());
    frame.extend(dst.port().to_be_bytes());
    frame.extend(len.to_be_bytes());
    frame.extend([0, 0]);
    frame.extend(data);
    let check = checksum(pseudo + sum(&frame[udp..]));
    let check = if check == 0 { 0xffff } else { check };
    frame[udp + 6..udp + 8].copy_from_slice(&check.to_be_bytes());
    frame.resize(frame.len().max(60), 0); // Ethernet minimum without FCS
    Ok(frame)
}

fn sum(bytes: &[u8]) -> u32 {
    bytes
        .chunks(2)
        .map(|p| u32::from(p[0]) * 256 + u32::from(*p.get(1).unwrap_or(&0)))
        .sum()
}

fn checksum(mut value: u32) -> u16 {
    while value > 0xffff {
        value = (value & 0xffff) + (value >> 16);
    }
    !(value as u16)
}
