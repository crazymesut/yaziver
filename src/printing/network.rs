//! Sending data to network printers over raw TCP (usually 9100/JetDirect).
//!
//! Raw TCP has no acknowledgement: success means every byte was handed to the printer's
//! socket, not that it printed. Error messages say how much was sent, so an application
//! can tell "safe to retry" (nothing sent) from "check the printer first" (some sent).

use crate::protocol::ApiError;
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use tokio::net::TcpStream;
use tokio::time::timeout;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const WRITE_TIMEOUT: Duration = Duration::from_secs(60);

pub async fn send(addr: &str, data: &[u8], copies: u32) -> Result<(), ApiError> {
    send_with(addr, data, copies, CONNECT_TIMEOUT, WRITE_TIMEOUT).await
}

async fn send_with(
    addr: &str,
    data: &[u8],
    copies: u32,
    connect_limit: Duration,
    write_limit: Duration,
) -> Result<(), ApiError> {
    let err = |m: String| ApiError::new("network_error", m);
    let mut stream = timeout(connect_limit, TcpStream::connect(addr))
        .await
        .map_err(|_| err(format!("{addr}: connection timed out; nothing was sent")))?
        .map_err(|e| err(format!("{addr}: could not connect ({e}); nothing was sent")))?;
    let partial = |done: u32, what: String| {
        err(format!(
            "{addr}: {what} after {done} of {copies} copies were fully sent; \
             check the printer before printing again"
        ))
    };
    for done in 0..copies {
        timeout(write_limit, stream.write_all(data))
            .await
            .map_err(|_| partial(done, "write timed out".into()))?
            .map_err(|e| partial(done, format!("could not write ({e})")))?;
    }
    timeout(write_limit, stream.shutdown())
        .await
        .map_err(|_| partial(copies, "closing the connection timed out".into()))?
        .map_err(|e| partial(copies, format!("could not close the connection ({e})")))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::AsyncReadExt;
    use tokio::net::TcpListener;

    /// A fake JetDirect printer: returns everything it received once the client is done.
    async fn fake_printer() -> (String, tokio::task::JoinHandle<Vec<u8>>) {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap().to_string();
        let task = tokio::spawn(async move {
            let (mut s, _) = l.accept().await.unwrap();
            let mut got = Vec::new();
            s.read_to_end(&mut got).await.unwrap();
            got
        });
        (addr, task)
    }

    #[tokio::test]
    async fn sends_every_copy_byte_for_byte() {
        // ZPL, EPL, ESC/POS and PCL are opaque bytes to YaziVer; they must arrive unchanged.
        for job in [
            &b"^XA^FO50,50^A0N,40,40^FD\xc5\x9feker^FS^XZ"[..],
            b"N\r\nA50,50,0,4,1,1,N,\"YaziVer\"\r\nP1\r\n",
            b"\x1b@\x1bt\x12\xfe\xf0\xdd\n\x1dV\x00",
            b"\x1bE\x1b&l0O Hello\x0c\x1bE",
            &[0u8, 255, 0, 255],
        ] {
            let (addr, printer) = fake_printer().await;
            send(&addr, job, 3).await.unwrap();
            assert_eq!(printer.await.unwrap(), job.repeat(3));
        }
    }

    #[tokio::test]
    async fn large_jobs_arrive_complete() {
        let (addr, printer) = fake_printer().await;
        let job: Vec<u8> = (0..8 * 1024 * 1024).map(|i| (i % 251) as u8).collect();
        send(&addr, &job, 1).await.unwrap();
        assert_eq!(printer.await.unwrap(), job);
    }

    #[tokio::test]
    async fn refused_connection_says_nothing_was_sent() {
        // Port 1 (tcpmux) is closed on any machine that runs these tests.
        let e = send("127.0.0.1:1", b"x", 1).await.unwrap_err();
        assert_eq!(e.code, "network_error");
        assert!(e.message.contains("nothing was sent"), "{}", e.message);
    }

    #[tokio::test]
    async fn unresponsive_printer_times_out() {
        // 192.0.2.0/24 is reserved for documentation and never routed.
        let e = send_with(
            "192.0.2.1:9100",
            b"x",
            1,
            Duration::from_millis(200),
            WRITE_TIMEOUT,
        )
        .await
        .unwrap_err();
        assert!(e.message.contains("nothing was sent"), "{}", e.message);
    }

    #[tokio::test]
    async fn printer_that_stops_reading_times_out_and_reports_progress() {
        // A small, fixed receive buffer: without it Windows grows the loopback window and
        // takes the whole job into its buffers, so the write never stalls.
        let socket = tokio::net::TcpSocket::new_v4().unwrap();
        socket.set_recv_buffer_size(64 * 1024).unwrap();
        socket.bind("127.0.0.1:0".parse().unwrap()).unwrap();
        let l = socket.listen(1).unwrap();
        let addr = l.local_addr().unwrap().to_string();
        // Accept, then never read: the socket buffers fill and writes stall.
        let hold = tokio::spawn(async move {
            let (s, _) = l.accept().await.unwrap();
            tokio::time::sleep(Duration::from_secs(10)).await;
            drop(s);
        });
        let job = vec![b'A'; 32 * 1024 * 1024];
        let e = send_with(&addr, &job, 2, CONNECT_TIMEOUT, Duration::from_millis(300))
            .await
            .unwrap_err();
        assert!(
            e.message.contains("write timed out after 0 of 2 copies"),
            "{}",
            e.message
        );
        hold.abort();
    }

    #[tokio::test]
    async fn printer_that_disconnects_mid_job_is_reported() {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap().to_string();
        tokio::spawn(async move {
            let (mut s, _) = l.accept().await.unwrap();
            let mut buf = vec![0u8; 1024];
            let _ = s.read(&mut buf).await;
            // Closing with unread data makes the peer see a reset.
            drop(s);
        });
        let job = vec![b'A'; 16 * 1024 * 1024];
        let e = send(&addr, &job, 3).await.unwrap_err();
        assert!(e.message.contains("check the printer"), "{}", e.message);
    }
}
