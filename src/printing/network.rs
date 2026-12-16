//! Sending data to network printers over raw TCP (usually 9100/JetDirect).

use crate::protocol::ApiError;
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use tokio::net::TcpStream;
use tokio::time::timeout;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const WRITE_TIMEOUT: Duration = Duration::from_secs(60);

pub async fn send(addr: &str, data: &[u8], copies: u32) -> Result<(), ApiError> {
    let err = |m: String| ApiError::new("network_error", m);
    let mut stream = timeout(CONNECT_TIMEOUT, TcpStream::connect(addr))
        .await
        .map_err(|_| err(format!("{addr}: connection timed out")))?
        .map_err(|e| err(format!("{addr}: could not connect ({e})")))?;
    for _ in 0..copies {
        timeout(WRITE_TIMEOUT, stream.write_all(data))
            .await
            .map_err(|_| err(format!("{addr}: write timed out")))?
            .map_err(|e| err(format!("{addr}: could not write ({e})")))?;
    }
    stream
        .shutdown()
        .await
        .map_err(|e| err(format!("{addr}: could not close the connection ({e})")))?;
    Ok(())
}
