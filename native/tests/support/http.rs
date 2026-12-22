use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

pub async fn http(
    discovery: &Value,
    authorization: Option<&str>,
    origin: bool,
    body: &str,
) -> String {
    let address = discovery["url"]
        .as_str()
        .unwrap()
        .trim_start_matches("http://")
        .trim_end_matches("/dispatch");
    let mut socket = tokio::net::TcpStream::connect(address).await.unwrap();
    let auth = authorization
        .map(|value| format!("Authorization: {value}\r\n"))
        .unwrap_or_default();
    let origin = if origin {
        "Origin: http://example.test\r\n"
    } else {
        ""
    };
    let request = format!("POST /dispatch HTTP/1.1\r\nHost: {address}\r\n{auth}{origin}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
    socket.write_all(request.as_bytes()).await.unwrap();
    let mut response = String::new();
    socket.read_to_string(&mut response).await.unwrap();
    response
}
