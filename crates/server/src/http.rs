//! Optional HTTP endpoint serving Prometheus-style metrics at `GET /metrics`.

use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;
use tracing::{info, warn};

use crate::Shared;

/// Serves `/metrics` until shutdown.
pub async fn run(shared: Arc<Shared>, bind: String, mut shutdown: watch::Receiver<bool>) -> std::io::Result<()> {
    let listener = TcpListener::bind(&bind).await?;
    info!("HTTP metrics listening on {}", listener.local_addr()?);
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
                    Ok((stream, _peer)) => {
                        let shared = shared.clone();
                        tokio::spawn(async move {
                            handle(stream, shared).await;
                        });
                    }
                    Err(e) => {
                        warn!("http metrics accept failed: {}", e);
                        tokio::time::sleep(Duration::from_millis(50)).await;
                    }
                }
            }
        }
    }
    Ok(())
}

async fn handle(mut stream: TcpStream, shared: Arc<Shared>) {
    let mut buf = vec![0u8; 2048];
    let n = match tokio::time::timeout(Duration::from_secs(5), stream.read(&mut buf)).await {
        Ok(Ok(n)) if n > 0 => n,
        _ => return,
    };
    let request = String::from_utf8_lossy(&buf[..n]);
    let path = request
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .unwrap_or("/");
    let path = path.split('?').next().unwrap_or(path);
    let (status, body) = if path == "/metrics" {
        ("200 OK", metrics_body(&shared))
    } else {
        ("404 Not Found", "not found\n".to_string())
    };
    let response = format!(
        "HTTP/1.1 {}\r\nContent-Type: text/plain; version=0.0.4; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        status,
        body.len(),
        body
    );
    let _ = stream.write_all(response.as_bytes()).await;
    let _ = stream.shutdown().await;
}

/// Prometheus text exposition of the latest metrics snapshot.
pub fn metrics_body(shared: &Shared) -> String {
    let snapshot = shared.metrics.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let Some(s) = snapshot else {
        return "# Aether Server metrics are not available yet\n".to_string();
    };
    let mut out = String::new();
    let gauges: [(&str, &str, f64); 5] = [
        ("aether_tps", "Current ticks per second (20 is full speed)", s.tps),
        ("aether_mspt_avg", "Average milliseconds per tick", s.mspt_avg),
        ("aether_mspt_p95", "95th percentile milliseconds per tick", s.mspt_p95),
        ("aether_mspt_max", "Worst tick in the recent window in milliseconds", s.mspt_max),
        ("aether_worst_tick_ms", "Worst single tick since startup in milliseconds", s.worst_tick_ms),
    ];
    for (name, help, value) in gauges {
        out.push_str(&format!("# HELP {} {}\n# TYPE {} gauge\n{} {:.3}\n", name, help, name, name, value));
    }
    out.push_str("# HELP aether_online Players currently online\n# TYPE aether_online gauge\n");
    out.push_str(&format!("aether_online {}\n", s.online));
    let counters: [(&str, &str, u64); 11] = [
        ("aether_total_ticks", "Ticks executed since startup", s.total_ticks),
        ("aether_connections_total", "Accepted connections", s.connections_total),
        ("aether_logins_total", "Successful logins", s.logins_total),
        ("aether_disconnects_total", "Disconnects", s.disconnects_total),
        ("aether_packets_in_total", "Packets received", s.packets_in),
        ("aether_packets_out_total", "Packets sent", s.packets_out),
        ("aether_chunks_sent_total", "Chunks sent to clients", s.chunks_sent),
        ("aether_block_changes_total", "Block changes", s.block_changes),
        ("aether_chat_messages_total", "Chat messages", s.chat_messages),
        ("aether_commands_executed_total", "Commands executed", s.commands_executed),
        ("aether_saves_total", "World saves", s.saves),
    ];
    for (name, help, value) in counters {
        out.push_str(&format!("# HELP {} {}\n# TYPE {} counter\n{} {}\n", name, help, name, name, value));
    }
    out
}
