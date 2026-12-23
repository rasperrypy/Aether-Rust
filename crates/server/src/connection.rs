//! Per-connection task: legacy ping, handshake, status, login, configuration
//! and the play reader/writer loops.

use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use aether_auth as auth;
use aether_crypto::minecraft_server_hash;
use aether_data as data;
use aether_network::{
    answer_legacy_ping, legacy_ping_response, NetError, PacketReader, PacketWriter, RawConn,
};
use aether_protocol::buf::Reader;
use aether_protocol::ids;
use aether_protocol::packets::{config, handshake, login, status, GameProfile, KnownPack};
use aether_protocol::Writer;
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tracing::{debug, info, warn};

use crate::{CoreEvent, JoinRequest, Shared};

const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(15);
const LOGIN_TIMEOUT: Duration = Duration::from_secs(20);
const CONFIG_TIMEOUT: Duration = Duration::from_secs(20);

fn split_packet(data: &[u8]) -> Option<(i32, &[u8])> {
    let mut r = Reader::new(data);
    let id = r.read_varint().ok()?;
    let pos = r.position();
    Some((id, &data[pos..]))
}

async fn read_timeout(conn: &mut RawConn, timeout: Duration) -> Option<Vec<u8>> {
    match tokio::time::timeout(timeout, conn.read_packet()).await {
        Ok(Ok(packet)) => Some(packet),
        Ok(Err(e)) => {
            debug!("connection ended while waiting for packet: {}", e);
            None
        }
        Err(_) => {
            debug!("packet read timed out");
            None
        }
    }
}

async fn send(conn: &mut RawConn, packet: &[u8]) -> bool {
    match conn.write_packet(packet).await {
        Ok(()) => true,
        Err(e) => {
            debug!("write failed: {}", e);
            false
        }
    }
}

async fn login_disconnect(conn: &mut RawConn, text: &str) {
    let packet = login::Clientbound::Disconnect { reason_json: aether_protocol::json_text(text) }.encode();
    let _ = conn.write_packet(&packet).await;
    conn.shutdown().await;
}

/// Handles one TCP connection until it closes or enters the play loop.
pub async fn handle(mut stream: TcpStream, shared: Arc<Shared>, conn_id: u64) {
    // Legacy server list ping starts with 0xFE.
    let mut peek = [0u8; 1];
    match tokio::time::timeout(Duration::from_secs(5), stream.peek(&mut peek)).await {
        Ok(Ok(1)) if peek[0] == 0xFE => {
            let (motd, max_players) = {
                let cfg = shared.config();
                (cfg.motd.clone(), cfg.max_players as usize)
            };
            let response = legacy_ping_response(
                aether_protocol::PROTOCOL_VERSION,
                ids::VERSION_NAME,
                &motd,
                shared.online.load(Ordering::Relaxed),
                max_players,
            );
            let _ = answer_legacy_ping(&mut stream, &response).await;
            return;
        }
        Ok(Ok(_)) => {}
        _ => return,
    }
    let mut conn = match RawConn::new(stream) {
        Ok(c) => c,
        Err(e) => {
            debug!("cannot configure socket: {}", e);
            return;
        }
    };

    let Some(first) = read_timeout(&mut conn, HANDSHAKE_TIMEOUT).await else { return };
    let Some((id, body)) = split_packet(&first) else { return };
    if id != handshake::Handshake::ID {
        debug!("expected handshake, got packet id {}", id);
        return;
    }
    let hs = match handshake::Handshake::decode(&mut Reader::new(body)) {
        Ok(hs) => hs,
        Err(e) => {
            debug!("invalid handshake: {}", e);
            return;
        }
    };

    match hs.intent {
        handshake::INTENT_STATUS => handle_status(&mut conn, &shared).await,
        handshake::INTENT_LOGIN => {
            if hs.protocol_version != aether_protocol::PROTOCOL_VERSION {
                login_disconnect(
                    &mut conn,
                    &format!(
                        "Incompatible client! This server runs Minecraft {} (protocol {}).",
                        ids::VERSION_NAME,
                        aether_protocol::PROTOCOL_VERSION
                    ),
                )
                .await;
                return;
            }
            if let Err(e) = handle_login(conn, &shared, conn_id).await {
                debug!("connection {} ended: {}", conn_id, e);
            }
        }
        _ => {
            debug!("unsupported handshake intent {}", hs.intent);
        }
    }
}

async fn handle_status(conn: &mut RawConn, shared: &Arc<Shared>) {
    let Some(request) = read_timeout(conn, Duration::from_secs(10)).await else { return };
    let Some((id, _)) = split_packet(&request) else { return };
    if id != ids::status_serverbound::STATUS_REQUEST {
        return;
    }
    let online = shared.online.load(Ordering::Relaxed);
    let json = serde_json::json!({
        "version": {
            "name": ids::VERSION_NAME,
            "protocol": aether_protocol::PROTOCOL_VERSION,
        },
        "players": {
            "max": shared.config().max_players,
            "online": online,
            "sample": [],
        },
        "description": {
            "text": shared.config().motd,
        },
        "enforcesSecureChat": false,
        "previewsChat": false,
    })
    .to_string();
    if !send(conn, &status::StatusResponse { json }.encode()).await {
        return;
    }
    if let Some(ping) = read_timeout(conn, Duration::from_secs(10)).await {
        if let Some((id, body)) = split_packet(&ping) {
            if id == ids::status_serverbound::PING_REQUEST {
                let mut r = Reader::new(body);
                if let Ok(timestamp) = r.read_i64() {
                    let _ = send(conn, &status::PongResponse { timestamp }.encode()).await;
                }
            }
        }
    }
    conn.shutdown().await;
}

fn valid_username(name: &str) -> bool {
    let len = name.chars().count();
    (1..=16).contains(&len) && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

enum FlowError {
    Closed,
    Protocol(String),
}

impl std::fmt::Display for FlowError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FlowError::Closed => f.write_str("connection closed"),
            FlowError::Protocol(msg) => f.write_str(msg),
        }
    }
}

async fn handle_login(mut conn: RawConn, shared: &Arc<Shared>, conn_id: u64) -> Result<(), FlowError> {
    let packet = read_timeout(&mut conn, LOGIN_TIMEOUT).await.ok_or(FlowError::Closed)?;
    let (id, body) = split_packet(&packet).ok_or_else(|| FlowError::Protocol("bad packet".into()))?;
    let login_start = match login::decode(id, &mut Reader::new(body)) {
        Ok(login::Serverbound::Start { name, .. }) => name,
        _ => return Err(FlowError::Protocol("expected login start".into())),
    };
    let name = login_start;
    if !valid_username(&name) {
        login_disconnect(&mut conn, "Invalid username").await;
        return Ok(());
    }
    if shared.is_banned(&name) {
        login_disconnect(&mut conn, "You are banned from this server.").await;
        return Ok(());
    }
    if !shared.whitelist_allows(&name) {
        login_disconnect(&mut conn, "You are not white-listed on this server!").await;
        return Ok(());
    }
    let online = shared.online.load(Ordering::Relaxed);
    if online >= shared.config().max_players as usize {
        login_disconnect(&mut conn, "The server is full!").await;
        return Ok(());
    }

    // Authentication.
    let profile: GameProfile = if shared.config().online_mode {
        let verify_token: Vec<u8> = (0..4).map(|_| rand::random::<u8>()).collect();
        let request = login::Clientbound::EncryptionRequest {
            server_id: String::new(),
            public_key: shared.server_key.public_key_der().to_vec(),
            verify_token: verify_token.clone(),
            should_authenticate: true,
        };
        if !send(&mut conn, &request.encode()).await {
            return Err(FlowError::Closed);
        }
        let response = read_timeout(&mut conn, LOGIN_TIMEOUT).await.ok_or(FlowError::Closed)?;
        let (id, body) = split_packet(&response).ok_or_else(|| FlowError::Protocol("bad packet".into()))?;
        let (shared_secret, token_encrypted) = match login::decode(id, &mut Reader::new(body)) {
            Ok(login::Serverbound::EncryptionResponse { shared_secret, verify_token }) => {
                (shared_secret, verify_token)
            }
            _ => return Err(FlowError::Protocol("expected encryption response".into())),
        };
        let secret = shared.server_key.decrypt(&shared_secret).map_err(|e| FlowError::Protocol(e.to_string()))?;
        let token = shared.server_key.decrypt(&token_encrypted).map_err(|e| FlowError::Protocol(e.to_string()))?;
        if secret.len() != 16 || !aether_crypto::constant_time_eq(&token, &verify_token) {
            login_disconnect(&mut conn, "Invalid encryption response").await;
            return Ok(());
        }
        let mut secret_arr = [0u8; 16];
        secret_arr.copy_from_slice(&secret);
        conn.enable_encryption(&secret_arr).map_err(|e| FlowError::Protocol(e.to_string()))?;
        let server_hash = minecraft_server_hash("", &secret_arr, shared.server_key.public_key_der());
        let username = name.clone();
        let result = tokio::task::spawn_blocking(move || auth::has_joined(&username, &server_hash))
            .await
            .map_err(|e| FlowError::Protocol(e.to_string()))?;
        match result {
            Ok(Some(profile)) => {
                if !profile.name.eq_ignore_ascii_case(&name) {
                    login_disconnect(&mut conn, "Failed to verify username!").await;
                    return Ok(());
                }
                profile
            }
            Ok(None) => {
                login_disconnect(&mut conn, "Failed to verify username!").await;
                return Ok(());
            }
            Err(e) => {
                warn!("session verification failed for {}: {}", name, e);
                login_disconnect(&mut conn, "Authentication servers are down. Please try again later.").await;
                return Ok(());
            }
        }
    } else {
        auth::offline_profile(&name)
    };

    // Compression + login success.
    let compression_threshold = shared.config().compression_threshold;
    if compression_threshold >= 0 {
        let packet = login::Clientbound::SetCompression { threshold: compression_threshold }.encode();
        if !send(&mut conn, &packet).await {
            return Err(FlowError::Closed);
        }
        conn.enable_compression(compression_threshold)
            .map_err(|e| FlowError::Protocol(e.to_string()))?;
    }
    let success = login::Clientbound::LoginSuccess { profile: profile.clone(), session_id: profile.uuid }.encode();
    if !send(&mut conn, &success).await {
        return Err(FlowError::Closed);
    }
    let ack = read_timeout(&mut conn, LOGIN_TIMEOUT).await.ok_or(FlowError::Closed)?;
    let (ack_id, _) = split_packet(&ack).ok_or_else(|| FlowError::Protocol("bad packet".into()))?;
    if ack_id != ids::login_serverbound::LOGIN_ACKNOWLEDGED {
        return Err(FlowError::Protocol(format!("expected login acknowledged, got {}", ack_id)));
    }
    info!("{} authenticated (offline UUID {}), entering configuration", profile.name, profile.uuid);

    // Configuration phase.
    let mut brand = Writer::new();
    brand.write_string("aether");
    let packets = [
        config::Clientbound::PluginMessage { channel: "minecraft:brand".into(), data: brand.into_inner().to_vec() }.encode(),
        config::Clientbound::UpdateEnabledFeatures { features: vec!["minecraft:vanilla".into()] }.encode(),
        config::Clientbound::SelectKnownPacks {
            packs: vec![KnownPack { namespace: "minecraft".into(), id: "core".into(), version: ids::VERSION_NAME.into() }],
        }
        .encode(),
    ];
    for packet in packets {
        if !send(&mut conn, &packet).await {
            return Err(FlowError::Closed);
        }
    }

    // Wait for the client's known-pack answer (ignoring other config packets).
    let mut answered = false;
    for _ in 0..16 {
        let packet = read_timeout(&mut conn, CONFIG_TIMEOUT).await.ok_or(FlowError::Closed)?;
        let Some((id, body)) = split_packet(&packet) else { return Err(FlowError::Protocol("bad packet".into())) };
        let decoded = config::decode(id, &mut Reader::new(body)).map_err(|e| FlowError::Protocol(e.to_string()))?;
        if let config::Serverbound::SelectKnownPacks { packs } = decoded {
            debug!("client knows {} packs", packs.len());
            answered = true;
            break;
        }
    }
    if !answered {
        return Err(FlowError::Protocol("client did not answer select_known_packs".into()));
    }

    // Registry data and tags, replayed byte-for-byte from official captures.
    for blob in data::registries() {
        let mut w = Writer::with_capacity(blob.payload.len() + 5);
        w.write_varint(ids::configuration_clientbound::REGISTRY_DATA);
        w.write_raw(blob.payload);
        if !send(&mut conn, &w.into_inner()).await {
            return Err(FlowError::Closed);
        }
    }
    {
        let mut w = Writer::with_capacity(data::update_tags_payload().len() + 5);
        w.write_varint(ids::configuration_clientbound::UPDATE_TAGS);
        w.write_raw(data::update_tags_payload());
        if !send(&mut conn, &w.into_inner()).await {
            return Err(FlowError::Closed);
        }
    }

    // Register the player with the core before finishing configuration. Play
    // packets queued by the core are only written once the play writer starts.
    let (outbound_tx, outbound_rx) = mpsc::channel::<Vec<u8>>(1024);
    let (reply_tx, reply_rx) = tokio::sync::oneshot::channel();
    if shared
        .events
        .send(CoreEvent::Join(JoinRequest { conn: conn_id, profile: profile.clone(), outbound: outbound_tx, reply: reply_tx }))
        .is_err()
    {
        return Err(FlowError::Closed);
    }
    let entity_id = match tokio::time::timeout(Duration::from_secs(10), reply_rx).await {
        Ok(Ok(Ok(entity_id))) => entity_id,
        Ok(Ok(Err(reason))) => {
            let packet = config::Clientbound::Disconnect { reason }.encode();
            let _ = conn.write_packet(&packet).await;
            let _ = conn.shutdown().await;
            return Ok(());
        }
        _ => return Err(FlowError::Protocol("core did not answer join request".into())),
    };
    debug!("{} joined the core as entity {}", profile.name, entity_id);

    // Finish configuration and wait for the client's acknowledgement.
    let finish = config::Clientbound::FinishConfiguration.encode();
    let result: Result<(), FlowError> = async {
        if !send(&mut conn, &finish).await {
            return Err(FlowError::Closed);
        }
        for _ in 0..64 {
            let packet = read_timeout(&mut conn, CONFIG_TIMEOUT).await.ok_or(FlowError::Closed)?;
            let Some((id, _)) = split_packet(&packet) else { return Err(FlowError::Protocol("bad packet".into())) };
            if id == ids::configuration_serverbound::FINISH_CONFIGURATION {
                return Ok(());
            }
        }
        Err(FlowError::Protocol("no finish_configuration acknowledgement".into()))
    }
    .await;
    if let Err(e) = result {
        // Tell the core to remove the player again.
        let _ = shared.events.send(CoreEvent::ReaderClosed { conn: conn_id });
        return Err(e);
    }

    // Play state: split the connection into reader and writer tasks.
    let (mut reader, writer) = conn.into_split();
    let events = shared.events.clone();
    tokio::spawn(async move {
        writer_loop(conn_id, writer, outbound_rx, events).await;
    });
    info!("{} entered the play state", profile.name);
    reader_loop(conn_id, &mut reader, &shared.events).await;
    Ok(())
}

async fn writer_loop(
    conn: u64,
    mut writer: PacketWriter,
    mut rx: mpsc::Receiver<Vec<u8>>,
    events: mpsc::UnboundedSender<CoreEvent>,
) {
    while let Some(packet) = rx.recv().await {
        match writer.write_packet(&packet).await {
            Ok(()) => {}
            Err(e) => {
                debug!("writer for connection {} failed: {}", conn, e);
                let _ = events.send(CoreEvent::WriterFailed { conn });
                break;
            }
        }
    }
    writer.shutdown().await;
}

async fn reader_loop(conn: u64, reader: &mut PacketReader, events: &mpsc::UnboundedSender<CoreEvent>) {
    loop {
        match reader.read_packet().await {
            Ok(data) => {
                if events.send(CoreEvent::Packet { conn, data }).is_err() {
                    break;
                }
            }
            Err(NetError::Closed) => break,
            Err(e) => {
                debug!("reader for connection {} ended: {}", conn, e);
                break;
            }
        }
    }
    let _ = events.send(CoreEvent::ReaderClosed { conn });
}

