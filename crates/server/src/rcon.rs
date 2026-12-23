//! Minimal Source RCON server: password authentication and console command
//! execution over TCP. Packet format (little endian): length, request id,
//! type, body, two NUL bytes. Types: 3 = auth, 2 = auth response / command,
//! 0 = command response.

use std::sync::Arc;
use std::time::Duration;

use aether_metrics as _;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{oneshot, watch};
use tracing::{info, warn};

use crate::{CoreEvent, Shared};

const TYPE_RESPONSE: i32 = 0;
const TYPE_EXEC: i32 = 2;
const TYPE_AUTH_RESPONSE: i32 = 2;
const TYPE_AUTH: i32 = 3;
const MAX_PACKET: usize = 8192;

/// Accepts RCON connections until shutdown.
pub async fn run(shared: Arc<Shared>, bind: String, mut shutdown: watch::Receiver<bool>) -> std::io::Result<()> {
    let listener = TcpListener::bind(&bind).await?;
    info!("RCON listening on {}", listener.local_addr()?);
    loop {
        tokio::select! {
            biased;
            changed = shutdown.changed() => {
                if changed.is_err() || *shutdown.borrow() {
                    break;
                }
            }
            accepted = listener.accept() => {
                match accepted {
                    Ok((stream, peer)) => {
                        let shared = shared.clone();
                        tokio::spawn(async move {
                            if let Err(e) = handle(stream, shared).await {
                                warn!("rcon connection from {} closed: {}", peer, e);
                            }
                        });
                    }
                    Err(e) => {
                        warn!("rcon accept failed: {}", e);
                        tokio::time::sleep(Duration::from_millis(50)).await;
                    }
                }
            }
        }
    }
    Ok(())
}

async fn handle(mut stream: TcpStream, shared: Arc<Shared>) -> std::io::Result<()> {
    let mut authed = false;
    loop {
        let mut len_buf = [0u8; 4];
        if stream.read_exact(&mut len_buf).await.is_err() {
            return Ok(());
        }
        let len = i32::from_le_bytes(len_buf);
        if !(10..=MAX_PACKET as i32).contains(&len) {
            return Ok(());
        }
        let mut body = vec![0u8; len as usize];
        stream.read_exact(&mut body).await?;
        let id = i32::from_le_bytes([body[0], body[1], body[2], body[3]]);
        let kind = i32::from_le_bytes([body[4], body[5], body[6], body[7]]);
        let payload = String::from_utf8_lossy(&body[8..body.len().saturating_sub(2)]).to_string();
        match kind {
            TYPE_AUTH => {
                let expected = shared.config().rcon_password;
                let ok = !expected.is_empty() && payload == expected;
                authed = ok;
                let reply_id = if ok { id } else { -1 };
                write_packet(&mut stream, reply_id, TYPE_AUTH_RESPONSE, "").await?;
            }
            TYPE_EXEC => {
                if !authed {
                    write_packet(&mut stream, id, TYPE_RESPONSE, "Not authenticated").await?;
                    continue;
                }
                let (tx, rx) = oneshot::channel();
                if shared.events.send(CoreEvent::Rcon { command: payload, reply: tx }).is_err() {
                    return Ok(());
                }
                let response = match tokio::time::timeout(Duration::from_secs(5), rx).await {
                    Ok(Ok(text)) => text,
                    _ => "Command timed out".to_string(),
                };
                for chunk in response.as_bytes().chunks(4096) {
                    let text = String::from_utf8_lossy(chunk).to_string();
                    write_packet(&mut stream, id, TYPE_RESPONSE, &text).await?;
                }
                if response.is_empty() {
                    write_packet(&mut stream, id, TYPE_RESPONSE, "").await?;
                }
            }
            _ => {
                write_packet(&mut stream, id, TYPE_RESPONSE, "").await?;
            }
        }
    }
}

async fn write_packet(stream: &mut TcpStream, id: i32, kind: i32, body: &str) -> std::io::Result<()> {
    let body = body.as_bytes();
    let len = (4 + 4 + body.len() + 2) as i32;
    let mut out = Vec::with_capacity(len as usize + 4);
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(&id.to_le_bytes());
    out.extend_from_slice(&kind.to_le_bytes());
    out.extend_from_slice(body);
    out.extend_from_slice(&[0, 0]);
    stream.write_all(&out).await?;
    stream.flush().await
}
