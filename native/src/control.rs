use serde_json::Value;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt};

pub fn encode(message: &Value) -> Vec<u8> {
    let payload = serde_json::to_vec(message).expect("JSON value is serializable");
    let mut framed = format!("{}:", payload.len()).into_bytes();
    framed.extend(payload);
    framed.push(b',');
    framed
}

pub async fn read(reader: &mut (impl AsyncBufRead + Unpin)) -> Result<Value, String> {
    let mut prefix = Vec::new();
    // A malformed peer must not cause an unbounded read while waiting for ':'.
    for _ in 0..9 {
        let byte = reader
            .read_u8()
            .await
            .map_err(|e| format!("Control connection closed: {e}"))?;
        if byte == b':' {
            break;
        }
        if !byte.is_ascii_digit() {
            return Err("Invalid netstring length".into());
        }
        prefix.push(byte);
    }
    let size = std::str::from_utf8(&prefix)
        .ok()
        .and_then(|s| s.parse::<usize>().ok())
        .filter(|n| *n > 0 && *n <= 1024 * 1024)
        .ok_or("Control message size outside 1..1048576")?;
    let mut payload = vec![0; size];
    reader
        .read_exact(&mut payload)
        .await
        .map_err(|e| e.to_string())?;
    if reader.read_u8().await.map_err(|e| e.to_string())? != b',' {
        return Err("Invalid netstring terminator".into());
    }
    serde_json::from_slice(&payload).map_err(|e| format!("Invalid control JSON: {e}"))
}

pub async fn read_output_line(
    reader: &mut (impl AsyncBufRead + Unpin),
) -> Result<Option<String>, String> {
    let mut bytes = Vec::new();
    loop {
        let available = reader.fill_buf().await.map_err(|e| e.to_string())?;
        if available.is_empty() {
            return if bytes.is_empty() {
                Ok(None)
            } else {
                Ok(Some(String::from_utf8_lossy(&bytes).into_owned()))
            };
        }
        let end = available.iter().position(|b| *b == b'\n').map(|n| n + 1);
        let count = end.unwrap_or(available.len());
        if bytes.len() + count > 128 * 1024 {
            return Err("Engine output line exceeded 128 KiB".into());
        }
        bytes.extend_from_slice(&available[..count]);
        reader.consume(count);
        if end.is_some() {
            return Ok(Some(String::from_utf8_lossy(&bytes).into_owned()));
        }
    }
}
