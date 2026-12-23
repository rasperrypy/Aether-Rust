//! End-to-end protocol tests: start the real `aether-server` binary on a free
//! local port and drive it with a small test client built on `aether-network`
//! and `aether-protocol`.

use std::collections::VecDeque;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use aether_data as data;
use aether_network::RawConn;
use aether_protocol::buf::Reader;
use aether_protocol::ids;
use aether_protocol::Writer;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("aether-it-{}-{}", name, std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn free_port() -> u16 {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.local_addr().unwrap().port()
}

struct ServerProc {
    child: Child,
    dir: PathBuf,
}

impl ServerProc {
    fn stop_and_wait(&mut self, timeout: Duration) -> Option<std::process::ExitStatus> {
        let start = Instant::now();
        while start.elapsed() < timeout {
            if let Ok(Some(status)) = self.child.try_wait() {
                return Some(status);
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = self.child.kill();
        None
    }
}

impl Drop for ServerProc {
    fn drop(&mut self) {
        if let Ok(None) = self.child.try_wait() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

fn write_config(dir: &Path, port: u16, world_dir: &Path, ops: &[&str]) -> PathBuf {
    let world = world_dir.to_string_lossy().replace('\\', "/");
    let ops_list = ops.iter().map(|o| format!("\"{}\"", o)).collect::<Vec<_>>().join(", ");
    let toml = format!(
        "bind = \"127.0.0.1:{port}\"\n\
         motd = \"Aether Test Server\"\n\
         max_players = 10\n\
         view_distance = 2\n\
         simulation_distance = 2\n\
         online_mode = false\n\
         compression_threshold = 256\n\
         world_dir = \"{world}\"\n\
         level_name = \"test\"\n\
         seed = 12345\n\
         level_type = \"flat\"\n\
         difficulty = \"normal\"\n\
         gamemode = \"survival\"\n\
         ops = [{ops_list}]\n\
         whitelist_enabled = false\n\
         whitelist = []\n\
         autosave_seconds = 0\n\
         keepalive_timeout_seconds = 30\n\
         spawn_passive_mobs = false\n"
    );
    let config_path = dir.join("aether.toml");
    std::fs::write(&config_path, toml).unwrap();
    config_path
}

fn spawn_server(dir: &Path, config_path: PathBuf) -> ServerProc {
    let log = File::create(dir.join("server.log")).unwrap();
    let log_err = log.try_clone().unwrap();
    let child = Command::new(env!("CARGO_BIN_EXE_aether-server"))
        .arg("--config")
        .arg(&config_path)
        .current_dir(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::from(log))
        .stderr(Stdio::from(log_err))
        .spawn()
        .expect("spawn aether-server");
    ServerProc { child, dir: dir.to_path_buf() }
}

async fn wait_for_port(port: u16) -> bool {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(15) {
        if let Ok(stream) = TcpStream::connect(("127.0.0.1", port)).await {
            drop(stream);
            return true;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    false
}

fn split(data: &[u8]) -> (i32, &[u8]) {
    let mut r = Reader::new(data);
    let id = r.read_varint().unwrap();
    let pos = r.position();
    (id, &data[pos..])
}

fn log_tail(server: &ServerProc) -> String {
    std::fs::read_to_string(server.dir.join("server.log")).unwrap_or_default()
}

// ---------------------------------------------------------------------------
// Test client
// ---------------------------------------------------------------------------

struct Client {
    conn: RawConn,
    pending: VecDeque<(i32, Vec<u8>)>,
    skipped: Vec<(i32, Vec<u8>)>,
    name: String,
    registries_seen: Vec<Vec<u8>>,
    tags_seen: Option<Vec<u8>>,
}

impl Client {
    async fn connect(port: u16) -> Client {
        let stream = TcpStream::connect(("127.0.0.1", port)).await.expect("connect");
        let conn = RawConn::new(stream).unwrap();
        Client {
            conn,
            pending: VecDeque::new(),
            skipped: Vec::new(),
            name: String::new(),
            registries_seen: Vec::new(),
            tags_seen: None,
        }
    }

    async fn send(&mut self, id: i32, body: &[u8]) {
        let mut w = Writer::new();
        w.write_varint(id);
        w.write_raw(body);
        self.conn.write_packet(&w.into_inner()).await.expect("write packet");
    }

    async fn next_raw(&mut self, timeout_ms: u64) -> Option<(i32, Vec<u8>)> {
        if let Some(p) = self.pending.pop_front() {
            return Some(p);
        }
        match tokio::time::timeout(Duration::from_millis(timeout_ms), self.conn.read_packet()).await {
            Ok(Ok(data)) => {
                let (id, body) = split(&data);
                Some((id, body.to_vec()))
            }
            _ => None,
        }
    }

    async fn wait_for(&mut self, id: i32, timeout_ms: u64) -> Option<Vec<u8>> {
        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return None;
            }
            let (pid, body) = self.next_raw(remaining.as_millis() as u64).await?;
            if pid == id {
                return Some(body);
            }
            self.skipped.push((pid, body));
        }
    }

    fn took(&mut self, id: i32) -> Option<Vec<u8>> {
        if let Some(pos) = self.skipped.iter().position(|(pid, _)| *pid == id) {
            Some(self.skipped.remove(pos).1)
        } else {
            None
        }
    }

    fn count_seen(&mut self, id: i32) -> usize {
        let n = self.skipped.iter().filter(|(pid, _)| *pid == id).count();
        self.skipped.retain(|(pid, _)| *pid != id);
        n
    }

    /// Performs handshake, offline login and configuration, then collects play
    /// packets until the initial chunk batch is complete.
    async fn join(port: u16, name: &str) -> Client {
        let mut client = Client::connect(port).await;
        client.name = name.to_string();
        // Handshake
        let mut w = Writer::new();
        w.write_varint(777);
        w.write_string("localhost");
        w.write_u16(port);
        w.write_varint(2);
        client.send(ids::handshake_serverbound::INTENTION, &w.into_inner()).await;
        // Login start
        let mut w = Writer::new();
        w.write_string(name);
        w.write_uuid(&aether_util::Uuid::NIL);
        client.send(ids::login_serverbound::HELLO, &w.into_inner()).await;

        // Login responses
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            let (id, body) = client.next_raw(remaining.as_millis() as u64).await.expect("login response");
            match id {
                ids::login_clientbound::LOGIN_COMPRESSION => {
                    let mut r = Reader::new(&body);
                    let threshold = r.read_varint().unwrap();
                    assert_eq!(threshold, 256);
                    client.conn.enable_compression(threshold).unwrap();
                }
                ids::login_clientbound::LOGIN_FINISHED => {
                    let mut r = Reader::new(&body);
                    let _uuid = r.read_uuid().unwrap();
                    let got_name = r.read_string(16).unwrap();
                    assert_eq!(got_name, name);
                    let props = r.read_varint().unwrap();
                    assert_eq!(props, 0);
                    let _session = r.read_uuid().unwrap();
                    break;
                }
                ids::login_clientbound::LOGIN_DISCONNECT => {
                    panic!("login disconnected: {:?}", String::from_utf8_lossy(&body));
                }
                other => panic!("unexpected login packet {}", other),
            }
        }
        client.send(ids::login_serverbound::LOGIN_ACKNOWLEDGED, &[]).await;

        // Configuration
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            let (id, body) = client.next_raw(remaining.as_millis() as u64).await.expect("config packet");
            match id {
                ids::configuration_clientbound::SELECT_KNOWN_PACKS => {
                    // Reply with an empty known-pack list (one count VarInt 0).
                    let mut w = Writer::new();
                    w.write_varint(0);
                    client.send(ids::configuration_serverbound::SELECT_KNOWN_PACKS, &w.into_inner()).await;
                }
                ids::configuration_clientbound::REGISTRY_DATA => {
                    client.registries_seen.push(body);
                }
                ids::configuration_clientbound::UPDATE_TAGS => {
                    client.tags_seen = Some(body);
                }
                ids::configuration_clientbound::CUSTOM_PAYLOAD
                | ids::configuration_clientbound::UPDATE_ENABLED_FEATURES => {}
                ids::configuration_clientbound::FINISH_CONFIGURATION => {
                    client.send(ids::configuration_serverbound::FINISH_CONFIGURATION, &[]).await;
                    break;
                }
                ids::configuration_clientbound::DISCONNECT => {
                    panic!("config disconnected: {:?}", String::from_utf8_lossy(&body));
                }
                other => panic!("unexpected config packet {}", other),
            }
        }

        // Play: collect until the initial chunk batch is finished and the
        // join broadcast (sent after the chunks) has arrived.
        let deadline = Instant::now() + Duration::from_secs(15);
        let mut batch_finished = false;
        let mut saw_join_message = false;
        while !(batch_finished
            && saw_join_message
            && client.skipped.iter().filter(|(id, _)| *id == ids::play_clientbound::LEVEL_CHUNK_WITH_LIGHT).count() == 25)
        {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                panic!("timeout waiting for join play packets; got {} packets", client.skipped.len());
            }
            let (id, body) = client.next_raw(remaining.as_millis() as u64).await.expect("play packet");
            if id == ids::play_clientbound::CHUNK_BATCH_FINISHED {
                batch_finished = true;
            }
            if id == ids::play_clientbound::SYSTEM_CHAT {
                let mut r = Reader::new(&body);
                if let Ok(tag) = r.read_nbt() {
                    if format!("{:?}", tag).contains("joined the game") {
                        saw_join_message = true;
                    }
                }
            }
            client.skipped.push((id, body));
        }
        client
    }

    async fn command(&mut self, command: &str) {
        let mut w = Writer::new();
        w.write_string(command);
        w.write_i64(0);
        w.write_i64(0);
        w.write_varint(0);
        w.write_varint(0);
        w.write_raw(&[0, 0, 0]);
        w.write_u8(1);
        self.send(ids::play_serverbound::CHAT_COMMAND, &w.into_inner()).await;
    }

    async fn chat(&mut self, message: &str) {
        let mut w = Writer::new();
        w.write_string(message);
        w.write_i64(0);
        w.write_i64(0);
        w.write_bool(false);
        w.write_varint(0);
        w.write_raw(&[0, 0, 0]);
        w.write_u8(1);
        self.send(ids::play_serverbound::CHAT, &w.into_inner()).await;
    }

    async fn move_to(&mut self, x: f64, y: f64, z: f64) {
        let mut w = Writer::new();
        w.write_f64(x);
        w.write_f64(y);
        w.write_f64(z);
        w.write_u8(0x01);
        self.send(ids::play_serverbound::MOVE_PLAYER_POS, &w.into_inner()).await;
    }

    async fn use_item_on(&mut self, x: i32, y: i32, z: i32, face: i32, sequence: i32) {
        let mut w = Writer::new();
        w.write_varint(0); // hand
        w.write_i64(aether_protocol::packets::play::pack_position(x, y, z));
        w.write_varint(face);
        w.write_f32(0.5);
        w.write_f32(0.5);
        w.write_f32(0.5);
        w.write_bool(false);
        w.write_bool(false);
        w.write_varint(sequence);
        self.send(ids::play_serverbound::USE_ITEM_ON, &w.into_inner()).await;
    }

    async fn container_click(&mut self, window_id: i32, state_id: i32, slot: i16, button: i8, mode: i32) {
        let mut w = Writer::new();
        w.write_varint(window_id);
        w.write_varint(state_id);
        w.write_i16(slot);
        w.write_i8(button);
        w.write_varint(mode);
        w.write_varint(0); // no changed slots
        w.write_varint(0); // empty carried slot
        self.send(ids::play_serverbound::CONTAINER_CLICK, &w.into_inner()).await;
    }

    async fn close_container(&mut self, window_id: i32) {
        let mut w = Writer::new();
        w.write_varint(window_id);
        self.send(ids::play_serverbound::CONTAINER_CLOSE, &w.into_inner()).await;
    }

    /// Waits for `container_set_content` of a window (stale content packets
    /// for other windows stay in `skipped`).
    async fn wait_content(&mut self, window_id: i32, timeout_ms: u64) -> MenuContent {
        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        loop {
            if let Some(pos) = self.skipped.iter().position(|(id, body)| {
                *id == ids::play_clientbound::CONTAINER_SET_CONTENT && {
                    let mut r = Reader::new(body);
                    r.read_varint().ok() == Some(window_id)
                }
            }) {
                let (_, body) = self.skipped.remove(pos);
                return parse_menu_content(&body);
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                panic!("timeout waiting for container content of window {}", window_id);
            }
            let (id, body) = self.next_raw(remaining.as_millis() as u64).await.expect("packet while waiting for menu");
            if id == ids::play_clientbound::CONTAINER_SET_CONTENT {
                let mut r = Reader::new(&body);
                if r.read_varint().ok() == Some(window_id) {
                    return parse_menu_content(&body);
                }
            }
            self.skipped.push((id, body));
        }
    }

    async fn dig(&mut self, x: i32, y: i32, z: i32, status: i32, sequence: i32) {
        let mut w = Writer::new();
        w.write_varint(status);
        w.write_i64(aether_protocol::packets::play::pack_position(x, y, z));
        w.write_i8(1);
        w.write_varint(sequence);
        self.send(ids::play_serverbound::PLAYER_ACTION, &w.into_inner()).await;
    }

    async fn attack(&mut self, target: i32) {
        let mut w = Writer::new();
        w.write_varint(target);
        self.send(ids::play_serverbound::ATTACK, &w.into_inner()).await;
    }

    async fn suggest(&mut self, transaction_id: i32, text: &str) -> (i32, i32, Vec<String>) {
        let mut w = Writer::new();
        w.write_varint(transaction_id);
        w.write_string(text);
        self.send(ids::play_serverbound::COMMAND_SUGGESTION, &w.into_inner()).await;
        let body = self
            .wait_for(ids::play_clientbound::COMMAND_SUGGESTIONS, 5000)
            .await
            .expect("command suggestions");
        let mut r = Reader::new(&body);
        assert_eq!(r.read_varint().unwrap(), transaction_id);
        let start = r.read_varint().unwrap();
        let length = r.read_varint().unwrap();
        let count = r.read_varint().unwrap();
        let mut matches = Vec::new();
        for _ in 0..count {
            matches.push(r.read_string(256).unwrap());
            let _tooltip = r.read_optional_nbt().unwrap();
        }
        (start, length, matches)
    }
}

async fn chat_text(client: &mut Client, timeout_ms: u64) -> String {
    let body = client
        .wait_for(ids::play_clientbound::SYSTEM_CHAT, timeout_ms)
        .await
        .expect("system chat");
    let mut r = Reader::new(&body);
    let tag = r.read_nbt().unwrap();
    format!("{:?}", tag)
}

fn add_entity_info(body: &[u8]) -> (i32, i32) {
    let mut r = Reader::new(body);
    let entity_id = r.read_varint().unwrap();
    let _uuid = r.read_uuid().unwrap();
    let entity_type = r.read_varint().unwrap();
    (entity_id, entity_type)
}

fn entity_health(body: &[u8]) -> Option<(i32, f32)> {
    let mut r = Reader::new(body);
    let entity_id = r.read_varint().ok()?;
    let mut health = None;
    loop {
        let index = r.read_u8().ok()?;
        if index == 0xFF {
            break;
        }
        match r.read_varint().ok()? {
            0 => {
                let _ = r.read_i8().ok()?;
            }
            1 => {
                let _ = r.read_varint().ok()?;
            }
            3 => {
                let value = r.read_f32().ok()?;
                if index == 9 {
                    health = Some(value);
                }
            }
            4 => {
                let _ = r.read_string(32767).ok()?;
            }
            7 => {
                let count = r.read_varint().ok()?;
                if count > 0 {
                    let _item = r.read_varint().ok()?;
                }
            }
            8 => {
                let _ = r.read_bool().ok()?;
            }
            _ => return None,
        }
    }
    health.map(|h| (entity_id, h))
}

fn entity_event_info(body: &[u8]) -> (i32, i8) {
    let mut r = Reader::new(body);
    (r.read_i32().unwrap(), r.read_i8().unwrap())
}

fn remove_entities_info(body: &[u8]) -> Vec<i32> {
    let mut r = Reader::new(body);
    let count = r.read_varint().unwrap();
    (0..count).map(|_| r.read_varint().unwrap()).collect()
}

fn block_update_info(body: &[u8]) -> ((i32, i32, i32), i32) {
    let mut r = Reader::new(body);
    let pos = aether_protocol::packets::play::unpack_position(r.read_i64().unwrap());
    let state = r.read_varint().unwrap();
    (pos, state)
}

fn game_event_info(body: &[u8]) -> (u8, f32) {
    let mut r = Reader::new(body);
    (r.read_u8().unwrap(), r.read_f32().unwrap())
}

struct MenuContent {
    state: i32,
    slots: Vec<(i32, i32)>,
    carried: (i32, i32),
}

fn parse_slot(r: &mut Reader) -> (i32, i32) {
    let count = r.read_varint().unwrap();
    if count <= 0 {
        return (0, 0);
    }
    let item = r.read_varint().unwrap();
    let _added = r.read_varint().unwrap();
    let _removed = r.read_varint().unwrap();
    (item, count)
}

fn parse_menu_content(body: &[u8]) -> MenuContent {
    let mut r = Reader::new(body);
    let _window = r.read_varint().unwrap();
    let state = r.read_varint().unwrap();
    let n = r.read_varint().unwrap() as usize;
    let slots = (0..n).map(|_| parse_slot(&mut r)).collect();
    let carried = parse_slot(&mut r);
    assert!(r.is_empty(), "trailing bytes in container content");
    MenuContent { state, slots, carried }
}

// ---------------------------------------------------------------------------
// Chunk decoding
// ---------------------------------------------------------------------------

struct DecodedChunk {
    cx: i32,
    cz: i32,
    sections: Vec<Vec<u16>>,
    /// Per-section 4×4×4 biome cells (64 entries each).
    biomes: Vec<Vec<u16>>,
}

fn decode_chunk(body: &[u8]) -> DecodedChunk {
    let mut r = Reader::new(body);
    let cx = r.read_i32().unwrap();
    let cz = r.read_i32().unwrap();
    let heightmaps = r.read_varint().unwrap();
    assert_eq!(heightmaps, 3);
    for _ in 0..heightmaps {
        let _kind = r.read_varint().unwrap();
        let len = r.read_varint().unwrap();
        for _ in 0..len {
            let _ = r.read_i64().unwrap();
        }
    }
    let size = r.read_varint().unwrap() as usize;
    let section_bytes = r.read_fixed(size).unwrap().to_vec();
    let mut sr = Reader::new(&section_bytes);
    let mut sections = Vec::new();
    let mut biomes = Vec::new();
    for _ in 0..24 {
        let block_count = sr.read_i16().unwrap();
        let fluid_count = sr.read_i16().unwrap();
        let bits = sr.read_u8().unwrap();
        let mut states = vec![0u16; 4096];
        if bits == 0 {
            let value = sr.read_varint().unwrap() as u16;
            states.fill(value);
        } else if bits <= 8 {
            let palette_len = sr.read_varint().unwrap() as usize;
            let mut palette = Vec::with_capacity(palette_len);
            for _ in 0..palette_len {
                palette.push(sr.read_varint().unwrap() as u16);
            }
            let per_long = 64 / bits as usize;
            let long_count = 4096usize.div_ceil(per_long);
            let mask = (1u64 << bits) - 1;
            for l in 0..long_count {
                let value = sr.read_i64().unwrap() as u64;
                for j in 0..per_long {
                    let idx = l * per_long + j;
                    if idx < 4096 {
                        let v = ((value >> (j * bits as usize)) & mask) as usize;
                        states[idx] = palette[v];
                    }
                }
            }
        } else {
            // Direct palette: global block state ids.
            let per_long = 64 / bits as usize;
            let long_count = 4096usize.div_ceil(per_long);
            let mask = (1u64 << bits) - 1;
            for l in 0..long_count {
                let value = sr.read_i64().unwrap() as u64;
                for j in 0..per_long {
                    let idx = l * per_long + j;
                    if idx < 4096 {
                        states[idx] = ((value >> (j * bits as usize)) & mask) as u16;
                    }
                }
            }
        }
        let non_air = states.iter().filter(|&&s| s != 0).count() as i16;
        assert_eq!(block_count, non_air, "block count mismatch in section");
        let fluids = states
            .iter()
            .filter(|&&s| matches!(aether_data::block_name(s as u32), Some("minecraft:water") | Some("minecraft:lava")))
            .count() as i16;
        assert_eq!(fluid_count, fluids, "fluid count mismatch in section");
        // Biome container for 4×4×4 cells (64 entries).
        let biome_bits = sr.read_u8().unwrap() as usize;
        let mut biome_cells = vec![0u16; 64];
        if biome_bits == 0 {
            let biome = sr.read_varint().unwrap() as u16;
            assert!(aether_data::biome_name(biome as i32).is_some(), "valid biome id {}", biome);
            biome_cells.fill(biome);
        } else {
            let palette_len = sr.read_varint().unwrap() as usize;
            let palette: Vec<u16> = (0..palette_len).map(|_| sr.read_varint().unwrap() as u16).collect();
            for &id in &palette {
                assert!(aether_data::biome_name(id as i32).is_some(), "valid biome id {}", id);
            }
            let per_long = 64 / biome_bits;
            let long_count = 64usize.div_ceil(per_long);
            let mask = (1u64 << biome_bits) - 1;
            let mut longs = Vec::with_capacity(long_count);
            for _ in 0..long_count {
                longs.push(sr.read_i64().unwrap() as u64);
            }
            for i in 0..64 {
                let idx = ((longs[i / per_long] >> ((i % per_long) * biome_bits)) & mask) as usize;
                biome_cells[i] = palette.get(idx).copied().unwrap_or(0);
            }
        }
        sections.push(states);
        biomes.push(biome_cells);
    }
    assert!(sr.is_empty(), "trailing bytes in section data");
    let block_entities = r.read_varint().unwrap();
    assert_eq!(block_entities, 0);
    DecodedChunk { cx, cz, sections, biomes }
}

impl DecodedChunk {
    fn block(&self, x: i32, y: i32, z: i32) -> u16 {
        let section = ((y + 64) >> 4) as usize;
        let local_y = ((y + 64) & 15) as usize;
        let idx = local_y * 256 + (z & 15) as usize * 16 + (x & 15) as usize;
        self.sections[section][idx]
    }
}

fn find_chunk(skipped: &[(i32, Vec<u8>)], cx: i32, cz: i32) -> Option<DecodedChunk> {
    for (id, body) in skipped {
        if *id == ids::play_clientbound::LEVEL_CHUNK_WITH_LIGHT {
            let mut r = Reader::new(body);
            let x = r.read_i32().unwrap();
            let z = r.read_i32().unwrap();
            if x == cx && z == cz {
                return Some(decode_chunk(body));
            }
        }
    }
    None
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[tokio::test]
async fn status_ping_legacy_and_wrong_version() {
    let dir = temp_dir("status");
    let port = free_port();
    let world = dir.join("world");
    let config = write_config(&dir, port, &world, &[]);
    let server = spawn_server(&dir, config);
    assert!(wait_for_port(port).await, "server did not start: {}", log_tail(&server));

    // Modern status ping.
    let mut client = Client::connect(port).await;
    let mut w = Writer::new();
    w.write_varint(777);
    w.write_string("localhost");
    w.write_u16(port);
    w.write_varint(1);
    client.send(ids::handshake_serverbound::INTENTION, &w.into_inner()).await;
    client.send(ids::status_serverbound::STATUS_REQUEST, &[]).await;
    let body = client.wait_for(ids::status_clientbound::STATUS_RESPONSE, 5000).await.expect("status response");
    let mut r = Reader::new(&body);
    let json: serde_json::Value = serde_json::from_str(&r.read_string(32767).unwrap()).unwrap();
    assert_eq!(json["version"]["name"], "26.3");
    assert_eq!(json["version"]["protocol"], 777);
    assert_eq!(json["players"]["max"], 10);
    assert_eq!(json["players"]["online"], 0);
    assert_eq!(json["description"]["text"], "Aether Test Server");
    let mut w = Writer::new();
    w.write_i64(123456789);
    client.send(ids::status_serverbound::PING_REQUEST, &w.into_inner()).await;
    let pong = client.wait_for(ids::status_clientbound::PONG_RESPONSE, 5000).await.expect("pong");
    let mut r = Reader::new(&pong);
    assert_eq!(r.read_i64().unwrap(), 123456789);

    // Legacy 0xFE ping.
    let mut raw = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    raw.write_all(&[0xFE, 0x01]).await.unwrap();
    raw.flush().await.unwrap();
    let mut buf = vec![0u8; 512];
    let n = tokio::time::timeout(Duration::from_secs(5), raw.read(&mut buf)).await.unwrap().unwrap();
    assert!(n > 3);
    assert_eq!(buf[0], 0xFF);
    let len = u16::from_be_bytes([buf[1], buf[2]]) as usize;
    assert_eq!(len, n - 3);
    let units: Vec<u16> = buf[3..n].chunks(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
    let text = String::from_utf16(&units).unwrap();
    assert!(text.starts_with("\u{00a7}1\u{0000}777\u{0000}26.3\u{0000}Aether Test Server\u{0000}0\u{0000}10"), "legacy text: {:?}", text);

    // Wrong protocol version: login is refused with a JSON disconnect.
    let mut old = Client::connect(port).await;
    let mut w = Writer::new();
    w.write_varint(776);
    w.write_string("localhost");
    w.write_u16(port);
    w.write_varint(2);
    old.send(ids::handshake_serverbound::INTENTION, &w.into_inner()).await;
    let mut w = Writer::new();
    w.write_string("OldClient");
    w.write_uuid(&aether_util::Uuid::NIL);
    old.send(ids::login_serverbound::HELLO, &w.into_inner()).await;
    let body = old.wait_for(ids::login_clientbound::LOGIN_DISCONNECT, 5000).await.expect("disconnect");
    let mut r = Reader::new(&body);
    let reason = r.read_string(1024).unwrap();
    assert!(reason.contains("26.3"), "disconnect reason: {}", reason);

    drop(server);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn full_session_play_chat_commands_blocks_and_persistence() {
    let dir = temp_dir("session");
    let port = free_port();
    let world = dir.join("world");
    let config = write_config(&dir, port, &world, &["Tester"]);
    let mut server = spawn_server(&dir, config.clone());
    assert!(wait_for_port(port).await, "server did not start: {}", log_tail(&server));

    // ---- Join and verify the configuration replay and join sequence ----
    let mut alice = Client::join(port, "Tester").await;
    assert_eq!(alice.registries_seen.len(), 32, "registry count");
    for (seen, blob) in alice.registries_seen.iter().zip(data::registries()) {
        assert_eq!(seen.as_slice(), blob.payload, "registry payload for {}", blob.id);
    }
    assert_eq!(alice.tags_seen.as_deref(), Some(data::update_tags_payload()), "update_tags payload");

    // Commands packet.
    let commands = alice.took(ids::play_clientbound::COMMANDS).expect("commands packet");
    let mut r = Reader::new(&commands);
    let node_count = r.read_varint().unwrap();
    assert!(node_count > 20);
    // Play login packet: check dimension and flat flag.
    let login = alice.took(ids::play_clientbound::LOGIN).expect("play login");
    let mut r = Reader::new(&login);
    assert_eq!(r.read_i32().unwrap(), 1); // entity id
    assert!(!r.read_bool().unwrap()); // hardcore
    let dims = r.read_varint().unwrap();
    assert_eq!(dims, 3);
    assert_eq!(r.read_identifier().unwrap(), "minecraft:overworld");
    assert_eq!(r.read_identifier().unwrap(), "minecraft:the_end");
    assert_eq!(r.read_identifier().unwrap(), "minecraft:the_nether");
    assert_eq!(r.read_varint().unwrap(), 10); // max players
    assert_eq!(r.read_varint().unwrap(), 2); // view distance
    assert_eq!(r.read_varint().unwrap(), 2); // simulation distance
    assert!(!r.read_bool().unwrap());
    assert!(r.read_bool().unwrap());
    assert!(!r.read_bool().unwrap());
    assert_eq!(r.read_varint().unwrap(), 0); // dimension type
    assert_eq!(r.read_identifier().unwrap(), "minecraft:overworld");
    assert_eq!(r.read_i64().unwrap(), 12345); // hashed seed
    assert_eq!(r.read_u8().unwrap(), 0); // game mode survival
    assert_eq!(r.read_i8().unwrap(), 0); // previous game mode
    assert!(!r.read_bool().unwrap());
    assert!(r.read_bool().unwrap()); // is flat
    assert!(!r.read_bool().unwrap()); // no death location
    assert_eq!(r.read_varint().unwrap(), 0); // portal cooldown
    let sea_level = r.read_varint().unwrap();
    assert_eq!(sea_level, -63);
    assert!(!r.read_bool().unwrap()); // online mode
    assert!(!r.read_bool().unwrap()); // enforces secure chat
    assert!(r.is_empty(), "play login trailing bytes: {}", r.remaining());

    // Raw official payloads replayed in play.
    let recipes = alice.took(ids::play_clientbound::UPDATE_RECIPES).expect("update recipes");
    assert_eq!(recipes.as_slice(), data::update_recipes_payload());
    let advancements = alice.took(ids::play_clientbound::UPDATE_ADVANCEMENTS).expect("update advancements");
    let full = data::update_advancements_packet();
    let (adv_id, adv_body) = split(full);
    assert_eq!(adv_id, ids::play_clientbound::UPDATE_ADVANCEMENTS);
    assert_eq!(advancements.as_slice(), adv_body);
    assert!(alice.took(ids::play_clientbound::RECIPE_BOOK_SETTINGS).is_some());
    assert!(alice.took(ids::play_clientbound::RECIPE_BOOK_ADD).is_some());
    assert!(alice.took(ids::play_clientbound::SET_DEFAULT_SPAWN_POSITION).is_some());
    assert!(alice.took(ids::play_clientbound::INITIALIZE_BORDER).is_some());
    assert!(alice.took(ids::play_clientbound::SET_HEALTH).is_some());
    assert!(alice.took(ids::play_clientbound::PLAYER_POSITION).is_some());

    // Chunk batch: 25 chunks around (0,0), flat layout decodes.
    assert!(alice.took(ids::play_clientbound::CHUNK_BATCH_START).is_some());
    assert!(alice.took(ids::play_clientbound::CHUNK_BATCH_FINISHED).is_some());
    let flat = find_chunk(&alice.skipped, 0, 0).expect("chunk (0,0)");
    assert_eq!(flat.block(0, -64, 0), 88, "bedrock");
    assert_eq!(flat.block(3, -61, 5), 9, "grass block");
    assert_eq!(flat.block(3, -60, 5), 0, "air");
    let chunk_count = alice.count_seen(ids::play_clientbound::LEVEL_CHUNK_WITH_LIGHT);
    assert_eq!(chunk_count, 25, "chunks in initial view");

    // ---- Commands and chat ----
    alice.skipped.clear();
    alice.command("seed").await;
    let body = alice.wait_for(ids::play_clientbound::SYSTEM_CHAT, 5000).await.expect("seed response");
    let mut r = Reader::new(&body);
    let tag = r.read_nbt().unwrap();
    let text = format!("{:?}", tag);
    assert!(text.contains("Seed: [12345]"), "seed response: {}", text);
    assert!(!r.read_bool().unwrap()); // overlay false

    alice.command("help").await;
    assert!(alice.wait_for(ids::play_clientbound::SYSTEM_CHAT, 5000).await.is_some());

    alice.command("time set day").await;
    let body = alice.wait_for(ids::play_clientbound::SET_TIME, 5000).await.expect("set time broadcast");
    let mut r = Reader::new(&body);
    let _age = r.read_i64().unwrap();
    let clocks = r.read_varint().unwrap();
    assert_eq!(clocks, 2);
    let _clock0 = r.read_varint().unwrap();
    let time0 = r.read_varlong().unwrap();
    assert_eq!(time0, 1000);
    // Confirmation chat follows the broadcast.
    assert!(alice.wait_for(ids::play_clientbound::SYSTEM_CHAT, 5000).await.is_some());

    // Move next to the target column, then give stone and place it at
    // (0,-60,0) by clicking the grass block below.
    alice.move_to(0.5, -60.0, 0.5).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    alice.skipped.clear();
    alice.command("give stone 3").await;
    let inv = alice.wait_for(ids::play_clientbound::CONTAINER_SET_CONTENT, 5000).await.expect("inventory sync");
    let mut r = Reader::new(&inv);
    assert_eq!(r.read_varint().unwrap(), 0);
    let _state = r.read_varint().unwrap();
    let slots = r.read_varint().unwrap();
    assert_eq!(slots, 46);
    let mut stone_count = 0;
    for _ in 0..46 {
        let count = r.read_varint().unwrap();
        if count > 0 {
            let item = r.read_varint().unwrap();
            let _added = r.read_varint().unwrap();
            let _removed = r.read_varint().unwrap();
            if item == 1 {
                stone_count += count;
            }
        }
    }
    assert_eq!(stone_count, 3, "gave 3 stone");
    let _carried = r.read_varint().unwrap();

    // Place stone at (0,-60,0): click block (0,-61,0), face 1 (+Y).
    alice.use_item_on(0, -61, 0, 1, 7).await;
    let ack = alice.wait_for(ids::play_clientbound::BLOCK_CHANGED_ACK, 5000).await.expect("ack");
    let mut r = Reader::new(&ack);
    assert_eq!(r.read_varint().unwrap(), 7);
    let update = alice.wait_for(ids::play_clientbound::BLOCK_UPDATE, 5000).await.expect("block update");
    let mut r = Reader::new(&update);
    let pos = aether_protocol::packets::play::unpack_position(r.read_i64().unwrap());
    assert_eq!(pos, (0, -60, 0));
    assert_eq!(r.read_varint().unwrap(), 1, "stone state id");
    // Survival consumes one stone: ContainerSetSlot for slot 36.
    let slot = alice.wait_for(ids::play_clientbound::CONTAINER_SET_SLOT, 5000).await.expect("slot sync");
    let mut r = Reader::new(&slot);
    assert_eq!(r.read_varint().unwrap(), 0); // window
    let _state = r.read_varint().unwrap();
    assert_eq!(r.read_i16().unwrap(), 36);
    assert_eq!(r.read_varint().unwrap(), 2); // count
    assert_eq!(r.read_varint().unwrap(), 1); // stone item id

    // Break the block (dig status 0) and check the ack and update.
    alice.skipped.clear();
    alice.dig(0, -60, 0, 0, 11).await;
    let ack = alice.wait_for(ids::play_clientbound::BLOCK_CHANGED_ACK, 5000).await.expect("break ack");
    let mut r = Reader::new(&ack);
    assert_eq!(r.read_varint().unwrap(), 11);
    let update = alice.wait_for(ids::play_clientbound::BLOCK_UPDATE, 5000).await.expect("break update");
    let mut r = Reader::new(&update);
    assert_eq!(aether_protocol::packets::play::unpack_position(r.read_i64().unwrap()), (0, -60, 0));
    assert_eq!(r.read_varint().unwrap(), 0);

    // Place another stone at (2,-60,2) for the persistence check.
    alice.skipped.clear();
    alice.use_item_on(2, -61, 2, 1, 13).await;
    let update = alice.wait_for(ids::play_clientbound::BLOCK_UPDATE, 5000).await.expect("place for persistence");
    let mut r = Reader::new(&update);
    assert_eq!(aether_protocol::packets::play::unpack_position(r.read_i64().unwrap()), (2, -60, 2));
    assert_eq!(r.read_varint().unwrap(), 1);

    // Unknown command feedback.
    alice.skipped.clear();
    alice.command("doesnotexist").await;
    let body = alice.wait_for(ids::play_clientbound::SYSTEM_CHAT, 5000).await.expect("unknown command feedback");
    let mut r = Reader::new(&body);
    let tag = r.read_nbt().unwrap();
    assert!(format!("{:?}", tag).contains("Unknown command"));

    // Move a few blocks; the server accepts the move without a teleport back.
    alice.skipped.clear();
    alice.move_to(3.5, -60.0, 3.5).await;
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert!(alice.took(ids::play_clientbound::PLAYER_POSITION).is_none(), "server must not teleport back for a normal move");

    // ---- Second player: visibility, chat, permissions ----
    alice.skipped.clear();
    let mut bob = Client::join(port, "Bob").await;
    // Bob sees Alice as an entity and in the player list.
    let bob_info = bob.took(ids::play_clientbound::PLAYER_INFO_UPDATE).expect("bob player info");
    let mut r = Reader::new(&bob_info);
    let _actions = r.read_u8().unwrap();
    let entries = r.read_varint().unwrap();
    assert_eq!(entries, 2, "alice and bob in tab list");
    let add_entity = bob.took(ids::play_clientbound::ADD_ENTITY).expect("bob sees alice entity");
    let mut r = Reader::new(&add_entity);
    let _eid = r.read_varint().unwrap();
    let _uuid = r.read_uuid().unwrap();
    assert_eq!(r.read_varint().unwrap(), 159, "player entity type");
    let bob_chunks = bob.count_seen(ids::play_clientbound::LEVEL_CHUNK_WITH_LIGHT);
    assert_eq!(bob_chunks, 25);

    // Alice receives Bob's add-entity bundle, player info and join message.
    let add_bob = match alice.wait_for(ids::play_clientbound::ADD_ENTITY, 5000).await {
        Some(b) => b,
        None => panic!("alice sees bob entity; skipped ids: {:?}", alice.skipped.iter().map(|(id, _)| *id).collect::<Vec<_>>()),
    };
    let mut r = Reader::new(&add_bob);
    let _eid = r.read_varint().unwrap();
    let _uuid = r.read_uuid().unwrap();
    assert_eq!(r.read_varint().unwrap(), 159);
    let join_msg = alice.wait_for(ids::play_clientbound::SYSTEM_CHAT, 5000).await.expect("join message");
    let mut r = Reader::new(&join_msg);
    let tag = r.read_nbt().unwrap();
    assert!(format!("{:?}", tag).contains("Bob joined the game"), "join message: {:?}", tag);

    // Bob chats; both clients receive the formatted message.
    alice.skipped.clear();
    bob.skipped.clear();
    bob.chat("hello world").await;
    for (who, client) in [("alice", &mut alice), ("bob", &mut bob)] {
        let body = client.wait_for(ids::play_clientbound::SYSTEM_CHAT, 5000).await.unwrap_or_else(|| panic!("{} did not receive chat", who));
        let mut r = Reader::new(&body);
        let tag = r.read_nbt().unwrap();
        assert!(format!("{:?}", tag).contains("<Bob> hello world"), "{} chat: {:?}", who, tag);
    }
    // Bob says hi with /say (allowed for everyone).
    alice.skipped.clear();
    bob.command("say hi everyone").await;
    let body = alice.wait_for(ids::play_clientbound::SYSTEM_CHAT, 5000).await.expect("say broadcast");
    let mut r = Reader::new(&body);
    let tag = r.read_nbt().unwrap();
    assert!(format!("{:?}", tag).contains("[Server] hi everyone"));
    let body = bob.wait_for(ids::play_clientbound::SYSTEM_CHAT, 5000).await.expect("say broadcast to bob");
    let mut r = Reader::new(&body);
    let tag = r.read_nbt().unwrap();
    assert!(format!("{:?}", tag).contains("[Server] hi everyone"));

    // Bob cannot stop the server.
    bob.skipped.clear();
    bob.command("stop").await;
    let body = bob.wait_for(ids::play_clientbound::SYSTEM_CHAT, 5000).await.expect("permission denied");
    let mut r = Reader::new(&body);
    let tag = r.read_nbt().unwrap();
    assert!(format!("{:?}", tag).contains("permission"));

    // Tab completion suggestions for command names.
    bob.skipped.clear();
    let mut w = Writer::new();
    w.write_varint(42); // transaction id
    w.write_string("/ga");
    bob.send(ids::play_serverbound::COMMAND_SUGGESTION, &w.into_inner()).await;
    let body = bob.wait_for(ids::play_clientbound::COMMAND_SUGGESTIONS, 5000).await.expect("suggestions");
    let mut r = Reader::new(&body);
    assert_eq!(r.read_varint().unwrap(), 42);
    assert_eq!(r.read_varint().unwrap(), 1); // start
    assert_eq!(r.read_varint().unwrap(), 2); // length
    assert_eq!(r.read_varint().unwrap(), 2); // matches count
    let mut completion_names = Vec::new();
    for _ in 0..2 {
        completion_names.push(r.read_string(64).unwrap());
        let _tooltip = r.read_optional_nbt().unwrap();
    }
    assert_eq!(completion_names, vec!["gamemode", "gamerule"]);

    // Bob's gamemode change: op Alice sets Bob to creative.
    bob.skipped.clear();
    alice.skipped.clear();
    alice.command("gamemode creative Bob").await;
    let abilities = bob.wait_for(ids::play_clientbound::PLAYER_ABILITIES, 5000).await.expect("bob abilities");
    let mut r = Reader::new(&abilities);
    let flags = r.read_u8().unwrap();
    assert_eq!(flags & 0x08, 0x08, "creative flag");
    let _ = bob.wait_for(ids::play_clientbound::GAME_EVENT, 5000).await.expect("game event");

    // ---- Stop the server as op: players receive Disconnect, world is saved ----
    alice.skipped.clear();
    alice.command("stop").await;
    let disconnect = alice.wait_for(ids::play_clientbound::DISCONNECT, 8000).await.expect("disconnect on stop");
    assert!(!disconnect.is_empty());
    let status = server.stop_and_wait(Duration::from_secs(10)).expect("server exits after /stop");
    assert!(status.success(), "server exit status: {:?}", status);

    // World files saved.
    assert!(world.join("level.dat").exists(), "level.dat");
    assert!(world.join("dimensions/minecraft/overworld/region/r.0.0.mca").exists(), "region file");
    let player_files: Vec<_> = std::fs::read_dir(world.join("players/data"))
        .expect("players/data directory")
        .filter_map(|e| e.ok())
        .filter(|e| e.path().extension().map(|x| x == "dat").unwrap_or(false))
        .collect();
    assert!(!player_files.is_empty(), "player data files saved");
    // level.dat carries the advanced world time.
    let root = aether_storage::read_gzip_nbt(&world.join("level.dat")).unwrap();
    let level_time = aether_storage::level_data(&root).unwrap().get_i64("Time").unwrap();
    assert!(level_time > 0, "world time saved");

    // ---- Restart on the same world: block and inventory persisted ----
    let port2 = free_port();
    let config2 = write_config(&dir, port2, &world, &["Tester"]);
    let mut server2 = spawn_server(&dir, config2);
    assert!(wait_for_port(port2).await, "restarted server did not start: {}", log_tail(&server2));
    let mut alice2 = Client::join(port2, "Tester").await;
    let chunk = find_chunk(&alice2.skipped, 0, 0).expect("chunk (0,0) after restart");
    assert_eq!(chunk.cx, 0);
    assert_eq!(chunk.cz, 0);
    assert_eq!(chunk.block(2, -60, 2), 1, "stone block persisted at (2,-60,2)");
    assert_eq!(chunk.block(0, -60, 0), 0, "broken block stayed air");
    assert_eq!(chunk.block(0, -64, 0), 88, "bedrock");
    assert_eq!(chunk.block(0, -63, 0), 10, "dirt");
    assert_eq!(chunk.block(0, -62, 0), 10, "dirt");
    assert_eq!(chunk.block(0, -61, 0), 9, "grass block");
    assert_eq!(chunk.block(7, 50, 7), 0, "air above surface");
    // Heightmap: column (2,2) now has top y=-60 -> value = -60 + 64 + 1 = 5.
    // The inventory persisted too: 1 stone left + 1 stone in slot 38? We gave 3,
    // placed 2 (one was broken, one at (2,-60,2)): 1 stone remains in slot 36.
    let inv = alice2.took(ids::play_clientbound::CONTAINER_SET_CONTENT).expect("inventory after restart");
    let mut r = Reader::new(&inv);
    assert_eq!(r.read_varint().unwrap(), 0);
    let _state = r.read_varint().unwrap();
    assert_eq!(r.read_varint().unwrap(), 46);
    let mut stone_total = 0;
    for _ in 0..46 {
        let count = r.read_varint().unwrap();
        if count > 0 {
            let item = r.read_varint().unwrap();
            let _added = r.read_varint().unwrap();
            let _removed = r.read_varint().unwrap();
            if item == 1 {
                stone_total += count;
            }
        }
    }
    assert_eq!(stone_total, 1, "one stone left after two placements");

    // Stop the second server via console? Use op /stop again.
    alice2.command("stop").await;
    let _ = alice2.wait_for(ids::play_clientbound::DISCONNECT, 8000).await;
    let status = server2.stop_and_wait(Duration::from_secs(10)).expect("second server exits");
    assert!(status.success());

    let _ = std::fs::remove_dir_all(&dir);
}

fn write_terrain_config(dir: &Path, port: u16, world_dir: &Path, ops: &[&str]) -> PathBuf {
    let world = world_dir.to_string_lossy().replace('\\', "/");
    let ops_list = ops.iter().map(|o| format!("\"{}\"", o)).collect::<Vec<_>>().join(", ");
    let toml = format!(
        "bind = \"127.0.0.1:{port}\"\n\
         motd = \"Aether Terrain Test\"\n\
         max_players = 10\n\
         view_distance = 2\n\
         simulation_distance = 2\n\
         online_mode = false\n\
         compression_threshold = 256\n\
         world_dir = \"{world}\"\n\
         level_name = \"terrain\"\n\
         seed = 12345\n\
         level_type = \"default\"\n\
         difficulty = \"normal\"\n\
         gamemode = \"survival\"\n\
         ops = [{ops_list}]\n\
         whitelist_enabled = false\n\
         whitelist = []\n\
         autosave_seconds = 0\n\
         keepalive_timeout_seconds = 30\n\
         spawn_passive_mobs = false\n"
    );
    let config_path = dir.join("aether-terrain.toml");
    std::fs::write(&config_path, toml).unwrap();
    config_path
}

#[tokio::test]
async fn terrain_survival_items_death_commands_and_unload() {
    let dir = temp_dir("aether-terrain");
    let port = free_port();
    let world = dir.join("world");
    let config = write_terrain_config(&dir, port, &world, &["Tester"]);
    let mut server = spawn_server(&dir, config);
    assert!(wait_for_port(port).await, "server did not start: {}", log_tail(&server));

    let mut alice = Client::join(port, "Tester").await;
    let mut spawn = None;
    for (id, body) in &alice.skipped {
        if *id == ids::play_clientbound::PLAYER_POSITION {
            let mut r = Reader::new(body);
            let _tid = r.read_varint().unwrap();
            let x = r.read_f64().unwrap();
            let y = r.read_f64().unwrap();
            let z = r.read_f64().unwrap();
            spawn = Some((x, y, z));
            break;
        }
    }
    let (spawn_x, spawn_y, spawn_z) = spawn.expect("player position after join");
    assert!(spawn_y > 63.0, "spawn above sea level: {:?}", spawn_y);
    let (spawn_bx, spawn_by, spawn_bz) = (spawn_x.floor() as i32, spawn_y.floor() as i32 - 1, spawn_z.floor() as i32);
    // Vanilla seed 12345 spawns on land far from the ocean at (0,0); check the
    // terrain chunk around the vanilla spawn instead.
    let spawn_chunk = find_chunk(&alice.skipped, spawn_bx.div_euclid(16), spawn_bz.div_euclid(16)).expect("spawn chunk");
    let h = aether_world::terrain_height(12345, spawn_bx, spawn_bz);
    assert_eq!(h, spawn_by, "terrain height at spawn");
    assert_eq!(spawn_chunk.block(spawn_bx, -64, spawn_bz), 88, "bedrock in terrain world");
    assert_ne!(spawn_chunk.block(spawn_bx, h, spawn_bz), 0, "terrain surface block at spawn");
    assert_eq!(spawn_chunk.block(spawn_bx, (h + 50).min(300), spawn_bz), 0, "air well above terrain");
    assert!(spawn_chunk.biomes.iter().flatten().all(|&b| aether_data::biome_name(b as i32).is_some()));
    assert_eq!(spawn_chunk.block(spawn_bx, spawn_by, spawn_bz), 9, "grass block under spawn");

    // /setblock and /fill in the terrain world (high above terrain and trees).
    alice.skipped.clear();
    alice.command("setblock 5 250 5 stone").await;
    let upd = alice.wait_for(ids::play_clientbound::BLOCK_UPDATE, 5000).await.expect("setblock update");
    let mut r = Reader::new(&upd);
    assert_eq!(aether_protocol::packets::play::unpack_position(r.read_i64().unwrap()), (5, 250, 5));
    assert_eq!(r.read_varint().unwrap(), 1);
    alice.skipped.clear();
    alice.command("fill 6 250 6 7 250 7 stone").await;
    let mut filled = 0;
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline && filled < 4 {
        let Some((id, body)) = alice.next_raw(500).await else { continue };
        if id == ids::play_clientbound::BLOCK_UPDATE {
            filled += 1;
        } else {
            alice.skipped.push((id, body));
        }
    }
    assert_eq!(filled, 4, "four blocks filled");

    // Break the grass block under spawn: a dropped item entity spawns and is
    // picked up into the inventory.
    alice.skipped.clear();
    alice.dig(spawn_bx, spawn_by, spawn_bz, 0, 21).await;
    let _ = alice.wait_for(ids::play_clientbound::BLOCK_CHANGED_ACK, 5000).await.expect("break ack");
    let add = alice.wait_for(ids::play_clientbound::ADD_ENTITY, 5000).await.expect("dropped item entity");
    let mut r = Reader::new(&add);
    let _eid = r.read_varint().unwrap();
    let _uuid = r.read_uuid().unwrap();
    assert_eq!(r.read_varint().unwrap(), aether_data::entity_type_id("minecraft:item").unwrap());
    let mut picked = false;
    let deadline = Instant::now() + Duration::from_secs(6);
    while Instant::now() < deadline {
        let Some((id, body)) = alice.next_raw(600).await else { continue };
        if id == ids::play_clientbound::CONTAINER_SET_CONTENT {
            let mut r = Reader::new(&body);
            let _w = r.read_varint().unwrap();
            let _s = r.read_varint().unwrap();
            let n = r.read_varint().unwrap();
            let mut total = 0;
            for _ in 0..n {
                let c = r.read_varint().unwrap();
                if c > 0 {
                    let _item = r.read_varint().unwrap();
                    let _a = r.read_varint().unwrap();
                    let _rm = r.read_varint().unwrap();
                    total += c;
                }
            }
            if total > 0 {
                picked = true;
                break;
            }
        } else {
            alice.skipped.push((id, body));
        }
    }
    assert!(picked, "dropped dirt picked up into inventory");

    // /kill: death packet, then respawn through Client Command action 0.
    alice.skipped.clear();
    alice.command("kill").await;
    let _ = alice.wait_for(ids::play_clientbound::PLAYER_COMBAT_KILL, 5000).await.expect("combat kill packet");
    let mut w = Writer::new();
    w.write_varint(0);
    alice.send(ids::play_serverbound::CLIENT_COMMAND, &w.into_inner()).await;
    let _ = alice.wait_for(ids::play_clientbound::RESPAWN, 5000).await.expect("respawn packet");
    let pos = alice.wait_for(ids::play_clientbound::PLAYER_POSITION, 5000).await.expect("position after respawn");
    let mut r = Reader::new(&pos);
    let _tid = r.read_varint().unwrap();
    let _x = r.read_f64().unwrap();
    let y = r.read_f64().unwrap();
    assert!(y > 63.0, "respawn above sea level: {}", y);

    // Second player: private message and /kill <player>.
    let mut bob = Client::join(port, "Bob").await;
    alice.skipped.clear();
    bob.skipped.clear();
    alice.command("msg Bob hello there").await;
    let body = bob.wait_for(ids::play_clientbound::SYSTEM_CHAT, 5000).await.expect("private message");
    let mut r = Reader::new(&body);
    let tag = r.read_nbt().unwrap();
    assert!(format!("{:?}", tag).contains("from Tester: hello there"), "msg: {:?}", tag);
    bob.skipped.clear();
    alice.skipped.clear();
    alice.command("kill Bob").await;
    let _ = bob.wait_for(ids::play_clientbound::PLAYER_COMBAT_KILL, 5000).await.expect("bob killed");
    assert!(bob.took(ids::play_clientbound::SET_HEALTH).is_some(), "bob received health 0 before the kill message");

    // Walk far away from the vanilla spawn: chunks outside the new view are unloaded.
    // Moves stay under the 10-block vanilla limit per packet, so walk in 6-block steps.
    let mut forgot = 0;
    let mut walk_x = spawn_x;
    for _ in 0..10 {
        if forgot > 0 {
            break;
        }
        walk_x += 6.0;
        alice.move_to(walk_x, spawn_y, spawn_z).await;
        let deadline = Instant::now() + Duration::from_millis(700);
        while Instant::now() < deadline && forgot == 0 {
            match alice.next_raw(100).await {
                Some((id, body)) => {
                    if id == ids::play_clientbound::FORGET_LEVEL_CHUNK {
                        forgot += 1;
                    } else {
                        alice.skipped.push((id, body));
                    }
                }
                None => {}
            }
        }
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline && forgot == 0 {
        match alice.next_raw(100).await {
            Some((id, body)) => {
                if id == ids::play_clientbound::FORGET_LEVEL_CHUNK {
                    forgot += 1;
                } else {
                    alice.skipped.push((id, body));
                }
            }
            None => {}
        }
    }
    assert!(forgot > 0, "moving away must unload old chunks");

    alice.skipped.clear();
    alice.command("stop").await;
    let _ = alice.wait_for(ids::play_clientbound::DISCONNECT, 8000).await;
    let status = server.stop_and_wait(Duration::from_secs(10)).expect("terrain server exits");
    assert!(status.success(), "server exit status: {:?}", status);
    let _ = std::fs::remove_dir_all(&dir);
}

fn write_gameplay_config(dir: &Path, port: u16, world_dir: &Path, ops: &[&str]) -> PathBuf {
    let world = world_dir.to_string_lossy().replace('\\', "/");
    let ops_list = ops.iter().map(|o| format!("\"{}\"", o)).collect::<Vec<_>>().join(", ");
    let toml = format!(
        "bind = \"127.0.0.1:{port}\"\n\
         motd = \"Aether Gameplay Test\"\n\
         max_players = 10\n\
         view_distance = 2\n\
         simulation_distance = 2\n\
         online_mode = false\n\
         compression_threshold = 256\n\
         world_dir = \"{world}\"\n\
         level_name = \"gameplay\"\n\
         seed = 12345\n\
         level_type = \"default\"\n\
         difficulty = \"normal\"\n\
         gamemode = \"survival\"\n\
         ops = [{ops_list}]\n\
         whitelist_enabled = false\n\
         whitelist = []\n\
         autosave_seconds = 0\n\
         keepalive_timeout_seconds = 30\n\
         spawn_passive_mobs = true\n"
    );
    let config_path = dir.join("aether-gameplay.toml");
    std::fs::write(&config_path, toml).unwrap();
    config_path
}

#[tokio::test]
async fn mobs_water_weather_gamerules_and_argument_completion() {
    let dir = temp_dir("aether-gameplay");
    let port = free_port();
    let world = dir.join("world");
    let config = write_gameplay_config(&dir, port, &world, &["Tester"]);
    let mut server = spawn_server(&dir, config.clone());
    assert!(wait_for_port(port).await, "server did not start: {}", log_tail(&server));

    let mut alice = Client::join(port, "Tester").await;

    // ---- Natural passive mob spawning ----
    let passive_ids: Vec<i32> = ["minecraft:cow", "minecraft:pig", "minecraft:sheep", "minecraft:chicken", "minecraft:rabbit"]
        .iter()
        .map(|name| data::entity_type_id(name).unwrap())
        .collect();
    let mut natural_mob: Option<(i32, i32)> = None;
    let deadline = Instant::now() + Duration::from_secs(16);
    while Instant::now() < deadline && natural_mob.is_none() {
        let remaining = deadline.saturating_duration_since(Instant::now());
        let Some((id, body)) = alice.next_raw(remaining.as_millis().min(1000) as u64).await else { continue };
        if id == ids::play_clientbound::ADD_ENTITY {
            let (eid, etype) = add_entity_info(&body);
            if passive_ids.contains(&etype) {
                natural_mob = Some((eid, etype));
            }
        }
        alice.skipped.push((id, body));
    }
    let (natural_eid, natural_type) = natural_mob.unwrap_or_else(|| panic!("a passive mob should spawn naturally near the player; log: {}", log_tail(&server)));
    assert!(natural_eid > 0 && passive_ids.contains(&natural_type));

    // Stop natural spawning so the rest of the test is deterministic.
    alice.skipped.clear();
    alice.command("gamerule doMobSpawning false").await;
    let text = chat_text(&mut alice, 5000).await;
    assert!(text.contains("doMobSpawning is now set to: false"), "gamerule response: {}", text);

    // ---- /summon and melee combat with a cow ----
    alice.skipped.clear();
    alice.command("summon cow ~ ~ ~1").await;
    let mut cow: Option<i32> = None;
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline && cow.is_none() {
        let remaining = deadline.saturating_duration_since(Instant::now());
        let Some((id, body)) = alice.next_raw(remaining.as_millis().min(500) as u64).await else { continue };
        if id == ids::play_clientbound::ADD_ENTITY {
            let (eid, etype) = add_entity_info(&body);
            if etype == data::entity_type_id("minecraft:cow").unwrap() {
                cow = Some(eid);
                break;
            }
        }
        alice.skipped.push((id, body));
    }
    let cow = cow.unwrap_or_else(|| panic!("summoned cow AddEntity packet; log: {}", log_tail(&server)));

    alice.skipped.clear();
    alice.attack(cow).await;
    let mut hurt_health: Option<f32> = None;
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline && hurt_health.is_none() {
        let remaining = deadline.saturating_duration_since(Instant::now());
        let Some((id, body)) = alice.next_raw(remaining.as_millis().min(400) as u64).await else { continue };
        if id == ids::play_clientbound::SET_ENTITY_DATA {
            if let Some((eid, health)) = entity_health(&body) {
                // The spawn bundle also carries the initial 10.0 health; wait for the hit.
                if eid == cow && health < 9.5 {
                    hurt_health = Some(health);
                    break;
                }
            }
        }
        alice.skipped.push((id, body));
    }
    let hurt_health = hurt_health.expect("cow health metadata after the first hit");
    assert!((hurt_health - 6.0).abs() < 0.01, "cow health after first hit: {}", hurt_health);

    alice.skipped.clear();
    alice.attack(cow).await;
    alice.attack(cow).await;
    let (mut saw_death, mut saw_remove, mut saw_drop) = (false, false, false);
    let deadline = Instant::now() + Duration::from_secs(4);
    while Instant::now() < deadline && !(saw_death && saw_remove && saw_drop) {
        let remaining = deadline.saturating_duration_since(Instant::now());
        let Some((id, body)) = alice.next_raw(remaining.as_millis().min(400) as u64).await else { continue };
        match id {
            ids::play_clientbound::ENTITY_EVENT => {
                let (eid, status) = entity_event_info(&body);
                if eid == cow && status == 3 {
                    saw_death = true;
                }
            }
            ids::play_clientbound::REMOVE_ENTITIES => {
                if remove_entities_info(&body).contains(&cow) {
                    saw_remove = true;
                }
            }
            ids::play_clientbound::ADD_ENTITY => {
                let (_, etype) = add_entity_info(&body);
                if etype == data::entity_type_id("minecraft:item").unwrap() {
                    saw_drop = true;
                }
            }
            _ => {}
        }
        alice.skipped.push((id, body));
    }
    assert!(saw_death && saw_remove && saw_drop, "cow death: event={} remove={} drops={}", saw_death, saw_remove, saw_drop);

    // ---- Tab completion for arguments ----
    alice.skipped.clear();
    let (start, len, matches) = alice.suggest(101, "/gamemode ").await;
    assert_eq!((start, len), (10, 0));
    assert!(matches.contains(&"creative".to_string()) && matches.contains(&"survival".to_string()), "{:?}", matches);
    let (start, len, matches) = alice.suggest(102, "/give st").await;
    assert_eq!((start, len), (6, 2));
    assert!(matches.contains(&"stone".to_string()), "{:?}", matches);
    let (start, len, matches) = alice.suggest(103, "/gamerule keepInventory ").await;
    assert_eq!((start, len), (24, 0));
    assert_eq!(matches, vec!["false".to_string(), "true".to_string()]);
    let (_, _, matches) = alice.suggest(104, "/summon co").await;
    assert_eq!(matches, vec!["cow".to_string()]);
    let (_, _, matches) = alice.suggest(105, "/kill @").await;
    assert!(matches.contains(&"@p".to_string()) && matches.contains(&"@a".to_string()), "{:?}", matches);

    // ---- Weather state, sync on join and timed clear ----
    alice.skipped.clear();
    alice.command("weather thunder 10").await;
    let mut weather_events: Vec<(u8, f32)> = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline && weather_events.len() < 3 {
        let remaining = deadline.saturating_duration_since(Instant::now());
        let Some((id, body)) = alice.next_raw(remaining.as_millis().min(400) as u64).await else { continue };
        if id == ids::play_clientbound::GAME_EVENT {
            weather_events.push(game_event_info(&body));
        } else {
            alice.skipped.push((id, body));
        }
    }
    assert!(weather_events.iter().any(|(e, v)| *e == 2 && *v == 0.0), "rain start event: {:?}", weather_events);
    assert!(weather_events.iter().any(|(e, v)| *e == 7 && (*v - 1.0).abs() < 0.01), "rain level event: {:?}", weather_events);
    assert!(weather_events.iter().any(|(e, v)| *e == 8 && (*v - 1.0).abs() < 0.01), "thunder level event: {:?}", weather_events);

    // Bob joins while it is thundering and receives the current weather state.
    let mut bob = Client::join(port, "Bob").await;
    let mut bob_rain = false;
    let mut bob_thunder = false;
    for (id, body) in &bob.skipped {
        if *id == ids::play_clientbound::GAME_EVENT {
            let (event, value) = game_event_info(body);
            if event == 7 && (value - 1.0).abs() < 0.01 {
                bob_rain = true;
            }
            if event == 8 && (value - 1.0).abs() < 0.01 {
                bob_thunder = true;
            }
        }
    }
    assert!(bob_rain && bob_thunder, "Bob should receive the current thunder state at join: rain={} thunder={}", bob_rain, bob_thunder);

    // A one-second rain ends with the clear events.
    alice.skipped.clear();
    alice.command("weather rain 1").await;
    let (mut saw_rain, mut saw_clear) = (false, false);
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline && !(saw_rain && saw_clear) {
        let remaining = deadline.saturating_duration_since(Instant::now());
        let Some((id, body)) = alice.next_raw(remaining.as_millis().min(400) as u64).await else { continue };
        if id == ids::play_clientbound::GAME_EVENT {
            let (event, value) = game_event_info(&body);
            if event == 7 && (value - 1.0).abs() < 0.01 {
                saw_rain = true;
            }
            if event == 1 {
                saw_clear = true;
            }
        } else {
            alice.skipped.push((id, body));
        }
    }
    assert!(saw_rain && saw_clear, "rain={} clear={}", saw_rain, saw_clear);

    // ---- Gamerules and keepInventory on death/respawn ----
    alice.skipped.clear();
    alice.command("gamerule keepInventory true").await;
    let text = chat_text(&mut alice, 5000).await;
    assert!(text.contains("keepInventory is now set to: true"), "{}", text);
    alice.skipped.clear();
    alice.command("gamerule keepInventory").await;
    let text = chat_text(&mut alice, 5000).await;
    assert!(text.contains("keepInventory = true"), "{}", text);
    alice.skipped.clear();
    alice.command("gamerule").await;
    let text = chat_text(&mut alice, 5000).await;
    assert!(text.contains("doMobSpawning = false") && text.contains("keepInventory = true"), "{}", text);
    alice.skipped.clear();
    alice.command("gamerule pvp maybe").await;
    let text = chat_text(&mut alice, 5000).await;
    assert!(text.contains("true or false"), "{}", text);

    alice.skipped.clear();
    alice.command("give stone 5").await;
    let _ = alice.wait_for(ids::play_clientbound::CONTAINER_SET_CONTENT, 5000).await.expect("inventory after give");
    alice.skipped.clear();
    alice.command("kill").await;
    let _ = alice.wait_for(ids::play_clientbound::PLAYER_COMBAT_KILL, 5000).await.expect("kill packet");
    let mut w = Writer::new();
    w.write_varint(0);
    alice.send(ids::play_serverbound::CLIENT_COMMAND, &w.into_inner()).await;
    let _ = alice.wait_for(ids::play_clientbound::RESPAWN, 5000).await.expect("respawn packet");
    let inv = alice.wait_for(ids::play_clientbound::CONTAINER_SET_CONTENT, 5000).await.expect("inventory after respawn");
    let mut r = Reader::new(&inv);
    let _window = r.read_varint().unwrap();
    let _state = r.read_varint().unwrap();
    let slots = r.read_varint().unwrap();
    let mut stone_total = 0;
    for _ in 0..slots {
        let count = r.read_varint().unwrap();
        if count > 0 {
            let item = r.read_varint().unwrap();
            let _added = r.read_varint().unwrap();
            let _removed = r.read_varint().unwrap();
            if item == 1 {
                stone_total += count;
            }
        }
    }
    assert!(stone_total >= 5, "keepInventory should keep the 5 stone, got {}", stone_total);

    // Selectors: /clear @s clears the executor's inventory.
    alice.skipped.clear();
    alice.command("clear @s").await;
    let text = chat_text(&mut alice, 5000).await;
    assert!(text.contains("Cleared the inventory of Tester"), "{}", text);

    // ---- /tp <player> <x> <y> <z> with relative coordinates ----
    bob.skipped.clear();
    alice.skipped.clear();
    alice.command("tp Bob 8 ~ 8").await;
    let pos = bob.wait_for(ids::play_clientbound::PLAYER_POSITION, 5000).await.expect("bob teleported");
    let mut r = Reader::new(&pos);
    let _teleport_id = r.read_varint().unwrap();
    let x = r.read_f64().unwrap();
    let _y = r.read_f64().unwrap();
    let z = r.read_f64().unwrap();
    assert!((x - 8.0).abs() < 1e-6 && (z - 8.0).abs() < 1e-6, "tp coordinates: x={} z={}", x, z);
    let text = chat_text(&mut alice, 5000).await;
    assert!(text.contains("Teleported Bob"), "{}", text);

    // ---- Access list persistence ----
    alice.skipped.clear();
    alice.command("whitelist add Friend").await;
    let text = chat_text(&mut alice, 5000).await;
    assert!(text.contains("Friend added to the whitelist"), "{}", text);
    let access_text = std::fs::read_to_string(world.join("access.json")).expect("access.json written after whitelist change");
    assert!(access_text.contains("friend") && access_text.contains("tester"), "access file: {}", access_text);
    alice.skipped.clear();
    alice.command("whitelist add Friend").await;
    let text = chat_text(&mut alice, 5000).await;
    assert!(text.contains("already on the whitelist"), "duplicate whitelist add: {}", text);

    // ---- Gravity: sand falls to the ground ----
    // Use the landing surface of the column (highest solid or passable block + 1).
    let (sand_x, sand_z) = (32, 32);
    let ground = aether_world::terrain_landing_y(12345, sand_x, sand_z);
    let sand_start_y = ground + 12;
    let sand_state = data::block_default("minecraft:sand").unwrap() as i32;
    alice.skipped.clear();
    alice.command(&format!("setblock {} {} {} sand", sand_x, sand_start_y, sand_z)).await;
    let (mut saw_sand_at_start, mut sand_landed) = (false, false);
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline && !sand_landed {
        let remaining = deadline.saturating_duration_since(Instant::now());
        let Some((id, body)) = alice.next_raw(remaining.as_millis().min(500) as u64).await else { continue };
        if id == ids::play_clientbound::BLOCK_UPDATE {
            let (pos, state) = block_update_info(&body);
            if pos == (sand_x, sand_start_y, sand_z) && state == sand_state {
                saw_sand_at_start = true;
            }
            if pos == (sand_x, ground, sand_z) && state == sand_state {
                sand_landed = true;
                break;
            }
        }
        alice.skipped.push((id, body));
    }
    assert!(saw_sand_at_start, "setblock sand at y={} should broadcast", sand_start_y);
    assert!(sand_landed, "sand should fall to the ground at y={}", ground);

    // ---- Gravity blocks sink through water instead of resting on it ----
    let (sink_x, sink_z) = (16, 16);
    let sink_ground = aether_world::terrain_landing_y(12345, sink_x, sink_z);
    let sink_water_y = sink_ground + 6;
    let sink_sand_y = sink_ground + 7;
    alice.skipped.clear();
    alice.command(&format!("setblock {} {} {} water", sink_x, sink_water_y, sink_z)).await;
    alice.command(&format!("setblock {} {} {} sand", sink_x, sink_sand_y, sink_z)).await;
    let mut sank = false;
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline && !sank {
        let remaining = deadline.saturating_duration_since(Instant::now());
        let Some((id, body)) = alice.next_raw(remaining.as_millis().min(500) as u64).await else { continue };
        if id == ids::play_clientbound::BLOCK_UPDATE {
            let (pos, state) = block_update_info(&body);
            if pos == (sink_x, sink_ground, sink_z) && state == sand_state {
                sank = true;
                break;
            }
        }
        alice.skipped.push((id, body));
    }
    assert!(sank, "sand should sink through water to y={}", sink_ground);

    // ---- Water: source spreads sideways and falls straight down ----
    let water_source = data::block_default("minecraft:water").unwrap() as i32;
    let water_level_1 = data::block_state("minecraft:water", &[("level", "1")]).unwrap() as i32;
    let water_falling = data::block_state("minecraft:water", &[("level", "8")]).unwrap() as i32;
    let water_y = 280;
    alice.skipped.clear();
    alice.command(&format!("setblock 10 {} 10 water", water_y)).await;
    let (mut saw_source, mut saw_side, mut saw_fall) = (false, false, false);
    let deadline = Instant::now() + Duration::from_secs(4);
    while Instant::now() < deadline && !(saw_source && saw_side && saw_fall) {
        let remaining = deadline.saturating_duration_since(Instant::now());
        let Some((id, body)) = alice.next_raw(remaining.as_millis().min(300) as u64).await else { continue };
        if id == ids::play_clientbound::BLOCK_UPDATE {
            let (pos, state) = block_update_info(&body);
            if pos == (10, water_y, 10) && state == water_source {
                saw_source = true;
            }
            if pos == (11, water_y, 10) && state == water_level_1 {
                saw_side = true;
            }
            if pos == (10, water_y - 1, 10) && state == water_falling {
                saw_fall = true;
            }
        }
        alice.skipped.push((id, body));
    }
    assert!(saw_source && saw_side && saw_fall, "water source={} side={} falling={}", saw_source, saw_side, saw_fall);

    // Rain with a duration survives a restart together with its remaining timer.
    alice.skipped.clear();
    alice.command("weather rain 120").await;
    let text = chat_text(&mut alice, 5000).await;
    assert!(text.contains("Set the weather to rain for 120 seconds"), "weather response: {}", text);

    // ---- Stop and check persisted level data ----
    alice.skipped.clear();
    alice.command("stop").await;
    let _ = alice.wait_for(ids::play_clientbound::DISCONNECT, 8000).await.expect("disconnect on stop");
    let status = server.stop_and_wait(Duration::from_secs(10)).expect("gameplay server exits");
    assert!(status.success(), "server exit status: {:?}", status);
    let root = aether_storage::read_gzip_nbt(&world.join("level.dat")).unwrap();
    let level = aether_storage::level_data(&root).unwrap();
    let rules = level.get_compound("GameRules").expect("GameRules saved in level.dat");
    assert_eq!(rules.get_str("keepInventory"), Some("true"));
    assert_eq!(rules.get_str("doMobSpawning"), Some("false"));
    assert_eq!(level.get_i32("DataVersion"), Some(5023));
    assert_eq!(level.get_bool("raining"), Some(true));
    assert_eq!(level.get_bool("thundering"), Some(false));
    let saved_timer = level.get_i64("weather_timer").expect("weather timer saved in level.dat");
    assert!(saved_timer > 2000 && saved_timer <= 2400, "saved weather timer: {}", saved_timer);

    // ---- Restart: rain state and remaining timer are loaded from level.dat ----
    let mut server = spawn_server(&dir, config);
    assert!(wait_for_port(port).await, "server did not restart: {}", log_tail(&server));
    let mut alice = Client::join(port, "Tester").await;
    let (mut saw_rain_start, mut saw_rain_level) = (false, false);
    for (id, body) in &alice.skipped {
        if *id == ids::play_clientbound::GAME_EVENT {
            let (event, value) = game_event_info(body);
            if event == 2 {
                saw_rain_start = true;
            }
            if event == 7 && (value - 1.0).abs() < 0.01 {
                saw_rain_level = true;
            }
        }
    }
    assert!(saw_rain_start && saw_rain_level, "rain state synced at join after restart: start={} level={}", saw_rain_start, saw_rain_level);
    alice.skipped.clear();
    alice.command("stop").await;
    let _ = alice.wait_for(ids::play_clientbound::DISCONNECT, 8000).await.expect("disconnect on second stop");
    let status = server.stop_and_wait(Duration::from_secs(10)).expect("gameplay server exits again");
    assert!(status.success(), "second server exit status: {:?}", status);
    let root = aether_storage::read_gzip_nbt(&world.join("level.dat")).unwrap();
    let level = aether_storage::level_data(&root).unwrap();
    let after_timer = level.get_i64("weather_timer").expect("weather timer saved after restart");
    assert!(
        after_timer > 0 && after_timer < saved_timer,
        "weather timer should keep counting down after restart: before={} after={}",
        saved_timer,
        after_timer
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn containers_crafting_chest_furnace_and_persistence() {
    let dir = temp_dir("containers");
    let port = free_port();
    let world = dir.join("world");
    let config = write_config(&dir, port, &world, &["Tester"]);
    let mut server = spawn_server(&dir, config.clone());
    assert!(wait_for_port(port).await, "server did not start: {}", log_tail(&server));

    let mut alice = Client::join(port, "Tester").await;
    alice.move_to(0.5, -60.0, 0.5).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    alice.skipped.clear();

    let log = data::item_id("minecraft:oak_log").unwrap();
    let planks = data::item_id("minecraft:oak_planks").unwrap();
    let raw_iron = data::item_id("minecraft:raw_iron").unwrap();
    let coal = data::item_id("minecraft:coal").unwrap();
    let iron_ingot = data::item_id("minecraft:iron_ingot").unwrap();

    // ---- 2×2 inventory crafting: logs -> planks ----
    alice.command("give oak_log 2").await;
    let _ = alice.wait_content(0, 5000).await;
    // Hotbar slot 0 is window slot 36: pick up the two logs.
    alice.container_click(0, 0, 36, 0, 0).await;
    let c = alice.wait_content(0, 5000).await;
    assert_eq!(c.carried, (log, 2), "logs on the cursor");
    assert_eq!(c.slots[36], (0, 0));
    // Drop them into the first crafting grid slot (slot 1).
    alice.container_click(0, c.state, 1, 0, 0).await;
    let c = alice.wait_content(0, 5000).await;
    assert_eq!(c.slots[1], (log, 2));
    assert_eq!(c.slots[0], (planks, 4), "crafting result preview");
    // Take the result twice: each click consumes one log and gives 4 planks.
    alice.container_click(0, c.state, 0, 0, 0).await;
    let c = alice.wait_content(0, 5000).await;
    assert_eq!(c.carried, (planks, 4));
    assert_eq!(c.slots[1], (log, 1));
    assert_eq!(c.slots[0], (planks, 4));
    alice.container_click(0, c.state, 0, 0, 0).await;
    let c = alice.wait_content(0, 5000).await;
    assert_eq!(c.carried, (planks, 8));
    assert_eq!(c.slots[1], (0, 0));
    assert_eq!(c.slots[0], (0, 0));
    // Put the planks into hotbar slot 0 and close the inventory screen.
    alice.container_click(0, c.state, 36, 0, 0).await;
    let c = alice.wait_content(0, 5000).await;
    assert_eq!(c.slots[36], (planks, 8));
    alice.close_container(0).await;
    let c = alice.wait_content(0, 5000).await;
    assert_eq!(c.slots[36], (planks, 8), "planks kept after closing");

    // ---- Place a chest, open it, store the planks ----
    alice.command("give chest 1").await;
    let _ = alice.wait_content(0, 5000).await;
    let mut w = Writer::new();
    w.write_i16(1); // select hotbar slot 1 (chest)
    alice.send(ids::play_serverbound::SET_CARRIED_ITEM, &w.into_inner()).await;
    let chest_state = data::block_default("minecraft:chest").unwrap();
    alice.skipped.clear();
    alice.use_item_on(2, -61, 2, 1, 21).await;
    let update = alice.wait_for(ids::play_clientbound::BLOCK_UPDATE, 5000).await.expect("chest place");
    assert_eq!(block_update_info(&update), ((2, -60, 2), chest_state as i32));
    // Interact with the chest block: open_screen + initial (empty) content.
    alice.skipped.clear();
    alice.use_item_on(2, -60, 2, 1, 23).await;
    let open = alice.wait_for(ids::play_clientbound::OPEN_SCREEN, 5000).await.expect("open chest screen");
    let mut r = Reader::new(&open);
    assert_eq!(r.read_varint().unwrap(), 1, "chest window id");
    assert_eq!(r.read_varint().unwrap(), 2, "generic 9x3 menu");
    let _title = r.read_nbt().unwrap();
    let c = alice.wait_content(1, 5000).await;
    assert_eq!(c.slots.len(), 63, "chest menu slots");
    assert!(c.slots[..27].iter().all(|s| *s == (0, 0)), "chest starts empty");
    assert_eq!(c.slots[54], (planks, 8), "hotbar shown in chest menu");
    // Move the 8 planks from hotbar slot 0 (window slot 54) to chest slot 0.
    alice.container_click(1, c.state, 54, 0, 0).await;
    let c = alice.wait_content(1, 5000).await;
    assert_eq!(c.carried, (planks, 8));
    alice.container_click(1, c.state, 0, 0, 0).await;
    let c = alice.wait_content(1, 5000).await;
    assert_eq!(c.slots[0], (planks, 8), "planks stored in chest");
    assert_eq!(c.slots[54], (0, 0));
    assert_eq!(c.carried, (0, 0));
    alice.close_container(1).await;
    alice.skipped.clear();
    alice.command("save").await;
    let _ = alice.wait_for(ids::play_clientbound::SYSTEM_CHAT, 5000).await;

    // ---- Place a furnace, smelt raw iron ----
    alice.skipped.clear();
    alice.command("give furnace 1").await;
    let c = alice.wait_content(0, 5000).await;
    assert_eq!(c.slots[36], (data::item_id("minecraft:furnace").unwrap(), 1), "furnace in hotbar slot 0: {:?}", &c.slots[36..40]);
    let mut w = Writer::new();
    w.write_i16(0); // select hotbar slot 0 (furnace)
    alice.send(ids::play_serverbound::SET_CARRIED_ITEM, &w.into_inner()).await;
    alice.skipped.clear();
    alice.use_item_on(3, -61, 2, 1, 31).await;
    let update = alice.wait_for(ids::play_clientbound::BLOCK_UPDATE, 5000).await.expect("furnace place");
    assert_eq!(block_update_info(&update).0, (3, -60, 2));
    alice.skipped.clear();
    alice.use_item_on(3, -60, 2, 1, 33).await;
    let open = alice.wait_for(ids::play_clientbound::OPEN_SCREEN, 5000).await.expect("open furnace screen");
    let mut r = Reader::new(&open);
    assert_eq!(r.read_varint().unwrap(), 1);
    assert_eq!(r.read_varint().unwrap(), 14, "furnace menu");
    let _title = r.read_nbt().unwrap();
    let c = alice.wait_content(1, 5000).await;
    assert_eq!(c.slots.len(), 39, "furnace menu slots");
    // Give raw iron (hotbar 0 -> window 30) and coal (hotbar 1 -> window 31).
    // While the furnace window is open the update arrives on window 1.
    alice.command("give raw_iron 1").await;
    let c = alice.wait_content(1, 5000).await;
    assert_eq!(c.slots[30], (raw_iron, 1), "raw iron appears in the open furnace window hotbar");
    alice.command("give coal 1").await;
    let c = alice.wait_content(1, 5000).await;
    assert_eq!(c.slots[31], (coal, 1), "coal appears in the open furnace window hotbar");
    alice.container_click(1, 0, 30, 0, 0).await;
    let c = alice.wait_content(1, 5000).await;
    assert_eq!(c.carried, (raw_iron, 1));
    alice.container_click(1, c.state, 0, 0, 0).await;
    let c = alice.wait_content(1, 5000).await;
    assert_eq!(c.slots[0], (raw_iron, 1), "input slot accepts raw iron");
    alice.container_click(1, c.state, 31, 0, 0).await;
    let c = alice.wait_content(1, 5000).await;
    assert_eq!(c.carried, (coal, 1));
    alice.container_click(1, c.state, 1, 0, 0).await;
    let c = alice.wait_content(1, 5000).await;
    assert_eq!(c.slots[1], (coal, 1), "fuel slot accepts coal");
    assert!(alice.skipped.iter().any(|(id, _)| *id == ids::play_clientbound::CONTAINER_SET_DATA), "furnace properties sent");
    // Wait for the furnace to smelt (200 ticks = 10 s at 20 TPS).
    let mut smelted = false;
    let deadline = Instant::now() + Duration::from_secs(16);
    while Instant::now() < deadline {
        let remaining = deadline.saturating_duration_since(Instant::now());
        let (id, body) = match alice.next_raw(remaining.as_millis().min(1000) as u64).await {
            Some(pair) => pair,
            None => continue,
        };
        if id == ids::play_clientbound::CONTAINER_SET_CONTENT {
            let mut r = Reader::new(&body);
            if r.read_varint().ok() == Some(1) {
                let content = parse_menu_content(&body);
                if content.slots.get(2) == Some(&(iron_ingot, 1)) {
                    assert_eq!(content.slots[0], (0, 0), "raw iron consumed");
                    smelted = true;
                    break;
                }
            }
        }
        alice.skipped.push((id, body));
    }
    assert!(smelted, "furnace should smelt raw iron into an iron ingot; log: {}", log_tail(&server));
    let saw_lit = alice.skipped.iter().any(|(id, body)| {
        *id == ids::play_clientbound::BLOCK_UPDATE && {
            let (_, state) = block_update_info(body);
            aether_data::block_state_info(state as u32)
                .map(|(name, props)| name == "minecraft:furnace" && props.contains("lit=true"))
                .unwrap_or(false)
        }
    });
    assert!(saw_lit, "furnace block turned lit");
    alice.close_container(1).await;
    tokio::time::sleep(Duration::from_millis(150)).await;

    // ---- Restart and verify block entities persisted ----
    alice.skipped.clear();
    alice.command("stop").await;
    let _ = alice.wait_for(ids::play_clientbound::DISCONNECT, 8000).await.expect("disconnect on stop");
    let status = server.stop_and_wait(Duration::from_secs(10)).expect("server exits");
    assert!(status.success());

    let mut server2 = spawn_server(&dir, config);
    assert!(wait_for_port(port).await, "server did not restart: {}", log_tail(&server2));
    let mut bob = Client::join(port, "Tester").await;
    bob.skipped.clear();
    bob.use_item_on(2, -60, 2, 1, 41).await;
    let open = bob.wait_for(ids::play_clientbound::OPEN_SCREEN, 5000).await.expect("reopen chest");
    let mut r = Reader::new(&open);
    assert_eq!(r.read_varint().unwrap(), 1);
    assert_eq!(r.read_varint().unwrap(), 2);
    let c = bob.wait_content(1, 5000).await;
    assert_eq!(c.slots[0], (planks, 8), "chest content survived restart");
    bob.close_container(1).await;
    bob.skipped.clear();
    bob.use_item_on(3, -60, 2, 1, 43).await;
    let open = bob.wait_for(ids::play_clientbound::OPEN_SCREEN, 5000).await.expect("reopen furnace");
    let mut r = Reader::new(&open);
    assert_eq!(r.read_varint().unwrap(), 1);
    assert_eq!(r.read_varint().unwrap(), 14);
    let c = bob.wait_content(1, 5000).await;
    assert_eq!(c.slots[2], (iron_ingot, 1), "furnace output survived restart");
    assert_eq!(c.slots[0], (0, 0));
    bob.close_container(1).await;
    tokio::time::sleep(Duration::from_millis(150)).await;

    // ---- Breaking the chest drops its contents ----
    bob.skipped.clear();
    bob.dig(2, -60, 2, 0, 51).await;
    let mut dropped_items = 0;
    let mut saw_air = false;
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline && (dropped_items < 2 || !saw_air) {
        let Some((id, body)) = bob.next_raw(500).await else { continue };
        match id {
            ids::play_clientbound::BLOCK_UPDATE => {
                let (pos, state) = block_update_info(&body);
                if pos == (2, -60, 2) && state == 0 {
                    saw_air = true;
                }
            }
            ids::play_clientbound::ADD_ENTITY => {
                let (_eid, entity_type) = add_entity_info(&body);
                if entity_type == data::entity_type_id("minecraft:item").unwrap() {
                    dropped_items += 1;
                }
            }
            _ => {}
        }
    }
    assert!(saw_air, "chest block removed");
    assert_eq!(dropped_items, 2, "chest item and stored planks dropped");

    bob.skipped.clear();
    bob.command("stop").await;
    let _ = bob.wait_for(ids::play_clientbound::DISCONNECT, 8000).await.expect("disconnect on final stop");
    let status = server2.stop_and_wait(Duration::from_secs(10)).expect("second server exits");
    assert!(status.success());
    let _ = std::fs::remove_dir_all(&dir);
}

async fn wait_block_update(
    client: &mut Client,
    timeout_ms: u64,
    pred: impl Fn((i32, i32, i32), i32) -> bool,
) -> Option<((i32, i32, i32), i32)> {
    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    loop {
        if let Some(pos) = client.skipped.iter().position(|(id, body)| {
            *id == ids::play_clientbound::BLOCK_UPDATE && {
                let (p, s) = block_update_info(body);
                pred(p, s)
            }
        }) {
            let (_, body) = client.skipped.remove(pos);
            return Some(block_update_info(&body));
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return None;
        }
        let (id, body) = match client.next_raw(remaining.as_millis().min(200) as u64).await {
            Some(pair) => pair,
            None => continue,
        };
        if id == ids::play_clientbound::BLOCK_UPDATE {
            let (pos, state) = block_update_info(&body);
            if pred(pos, state) {
                return Some((pos, state));
            }
        }
        client.skipped.push((id, body));
    }
}

fn wire_state(power: u8, north: &str, south: &str, east: &str, west: &str) -> i32 {
    let power = power.to_string();
    data::block_state(
        "minecraft:redstone_wire",
        &[("north", north), ("south", south), ("east", east), ("west", west), ("power", power.as_str())],
    )
    .unwrap() as i32
}

fn water_state(level: u8) -> i32 {
    let level = level.to_string();
    data::block_state("minecraft:water", &[("level", level.as_str())]).unwrap() as i32
}

#[tokio::test]
async fn fluids_and_redstone_lite() {
    let dir = temp_dir("fluids");
    let port = free_port();
    let world = dir.join("world");
    let config = write_config(&dir, port, &world, &["Tester"]);
    let mut server = spawn_server(&dir, config);
    assert!(wait_for_port(port).await, "server did not start: {}", log_tail(&server));

    let mut alice = Client::join(port, "Tester").await;
    alice.move_to(0.5, -60.0, 0.5).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    alice.skipped.clear();

    // ---- Redstone: wire from a redstone block powers a lamp ----
    let lamp_lit = data::block_state("minecraft:redstone_lamp", &[("lit", "true")]).unwrap() as i32;
    let lamp_unlit = data::block_state("minecraft:redstone_lamp", &[("lit", "false")]).unwrap() as i32;
    let obsidian = data::block_default("minecraft:obsidian").unwrap() as i32;
    alice.command("setblock 1 -60 0 redstone_wire").await;
    let got = wait_block_update(&mut alice, 5000, |p, s| p == (1, -60, 0) && s == wire_state(0, "none", "none", "none", "none")).await;
    assert!(got.is_some(), "wire placed unpowered; log: {}", log_tail(&server));
    alice.command("setblock 2 -60 0 redstone_wire").await;
    let got = wait_block_update(&mut alice, 5000, |p, s| p == (1, -60, 0) && s == wire_state(0, "none", "none", "side", "none")).await;
    assert!(got.is_some(), "wire connects to adjacent wire");
    alice.command("setblock 3 -60 0 redstone_lamp").await;
    let got = wait_block_update(&mut alice, 5000, |p, s| {
        p == (2, -60, 0) && s == wire_state(0, "none", "none", "side", "side")
    })
    .await;
    assert!(got.is_some(), "wire connects to lamp");
    alice.skipped.clear();
    alice.command("setblock 0 -60 0 redstone_block").await;
    let got = wait_block_update(&mut alice, 5000, |p, s| p == (1, -60, 0) && s == wire_state(15, "none", "none", "side", "side")).await;
    assert!(got.is_some(), "wire next to redstone block gets power 15: {:?}", alice.skipped);
    let got = wait_block_update(&mut alice, 5000, |p, s| p == (2, -60, 0) && s == wire_state(14, "none", "none", "side", "side")).await;
    assert!(got.is_some(), "second wire gets power 14");
    let got = wait_block_update(&mut alice, 5000, |p, s| p == (3, -60, 0) && s == lamp_lit).await;
    assert!(got.is_some(), "lamp lights up from powered wire");
    alice.command("setblock 0 -60 0 air").await;
    let got = wait_block_update(&mut alice, 5000, |p, s| p == (1, -60, 0) && s == wire_state(0, "none", "none", "side", "none")).await;
    assert!(got.is_some(), "removing the source unpowers the wire");
    let got = wait_block_update(&mut alice, 5000, |p, s| p == (3, -60, 0) && s == lamp_unlit).await;
    assert!(got.is_some(), "lamp turns off without power");

    // ---- Lever toggling ----
    let lever_off = data::block_state("minecraft:lever", &[("face", "floor"), ("facing", "north"), ("powered", "false")]).unwrap() as i32;
    alice.command("setblock 0 -60 1 lever[face=floor,facing=north,powered=false]").await;
    let got = wait_block_update(&mut alice, 5000, |p, s| p == (0, -60, 1) && s == lever_off).await;
    assert!(got.is_some(), "lever placed off");
    alice.command("setblock 1 -60 1 redstone_wire").await;
    let got = wait_block_update(&mut alice, 5000, |p, s| p == (1, -60, 1) && s == wire_state(0, "side", "none", "none", "side")).await;
    assert!(got.is_some(), "lever wire placed (links north wire and lever)");
    alice.command("setblock 2 -60 1 redstone_lamp").await;
    let _ = wait_block_update(&mut alice, 5000, |p, s| p == (2, -60, 1) && s == lamp_unlit).await;
    alice.skipped.clear();
    alice.use_item_on(0, -60, 1, 1, 71).await;
    let lever_on = data::block_state("minecraft:lever", &[("face", "floor"), ("facing", "north"), ("powered", "true")]).unwrap() as i32;
    let got = wait_block_update(&mut alice, 5000, |p, s| p == (0, -60, 1) && s == lever_on).await;
    assert!(got.is_some(), "lever toggles on");
    let got = wait_block_update(&mut alice, 5000, |p, s| p == (1, -60, 1) && s == wire_state(15, "side", "none", "side", "side")).await;
    assert!(got.is_some(), "powered lever powers wire");
    let got = wait_block_update(&mut alice, 5000, |p, s| p == (2, -60, 1) && s == lamp_lit).await;
    assert!(got.is_some(), "powered lever lights lamp");
    alice.use_item_on(0, -60, 1, 1, 73).await;
    let got = wait_block_update(&mut alice, 5000, |p, s| p == (1, -60, 1) && s == wire_state(0, "side", "none", "side", "side")).await;
    let seen: Vec<_> = alice
        .skipped
        .iter()
        .filter(|(id, _)| *id == ids::play_clientbound::BLOCK_UPDATE)
        .map(|(_, body)| block_update_info(body))
        .collect();
    assert!(got.is_some(), "toggling lever off unpowers wire; seen updates: {:?}", seen);

    // ---- Water spread, drying and infinite source ----
    alice.skipped.clear();
    alice.command("setblock 5 -60 5 water[level=0]").await;
    let got = wait_block_update(&mut alice, 5000, |p, s| p == (5, -60, 5) && s == water_state(0)).await;
    assert!(got.is_some(), "water source placed");
    let deadline = Instant::now() + Duration::from_secs(25);
    let mut reached_far = false;
    while Instant::now() < deadline && !reached_far {
        if let Some(((px, _, pz), _state)) = wait_block_update(&mut alice, 1000, |p, s| {
            p == (12, -60, 5) && s == water_state(7)
        })
        .await
        {
            reached_far = px == 12 && pz == 5;
        }
    }
    let water_seen: Vec<_> = alice
        .skipped
        .iter()
        .filter(|(id, _)| *id == ids::play_clientbound::BLOCK_UPDATE)
        .map(|(_, body)| block_update_info(body))
        .filter(|((_, y, z), s)| *y == -60 && *z == 5 && aether_data::block_name(*s as u32) == Some("minecraft:water"))
        .collect();
    assert!(reached_far, "water flows 7 blocks; water updates: {:?}", water_seen);
    // White-box: no water may appear at distance 8.
    let drain = Instant::now() + Duration::from_millis(700);
    while Instant::now() < drain {
        let remaining = drain.saturating_duration_since(Instant::now());
        if let Some((id, body)) = alice.next_raw(remaining.as_millis().min(150) as u64).await {
            alice.skipped.push((id, body));
        }
    }
    assert!(
        !alice.skipped.iter().any(|(id, body)| *id == ids::play_clientbound::BLOCK_UPDATE && matches!(block_update_info(body), ((13, -60, 5), s) if aether_data::block_name(s as u32) == Some("minecraft:water"))),
        "water must not flow more than 7 blocks"
    );
    // Remove the source: the first flowing block dries up.
    alice.command("setblock 5 -60 5 air").await;
    let got = wait_block_update(&mut alice, 20000, |p, s| p == (6, -60, 5) && s == 0).await;
    assert!(got.is_some(), "flowing water dries up after its source is removed");
    // Two sources with one gap and solid ground under it create a new source.
    alice.command("setblock 8 -60 8 water[level=0]").await;
    alice.command("setblock 10 -60 8 water[level=0]").await;
    let got = wait_block_update(&mut alice, 20000, |p, s| p == (9, -60, 8) && s == water_state(0)).await;
    assert!(got.is_some(), "two adjacent sources regenerate a source between them");

    // ---- Lava spreads at most 3 blocks and hardens next to water ----
    alice.skipped.clear();
    alice.command("setblock -6 -60 5 lava[level=0]").await;
    let got = wait_block_update(&mut alice, 20000, |p, s| {
        p == (-6, -60, 5)
            && data::block_state_info(s as u32)
                .map(|(name, props)| name == "minecraft:lava" && props == "level=0")
                .unwrap_or(false)
    })
    .await;
    assert!(got.is_some(), "lava source placed");
    let got = wait_block_update(&mut alice, 30000, |p, s| {
        p == (-3, -60, 5)
            && data::block_state_info(s as u32)
                .map(|(name, props)| name == "minecraft:lava" && props == "level=3")
                .unwrap_or(false)
    })
    .await;
    let lava_seen: Vec<_> = alice
        .skipped
        .iter()
        .filter(|(id, _)| *id == ids::play_clientbound::BLOCK_UPDATE)
        .map(|(_, body)| block_update_info(body))
        .filter(|((_, y, z), s)| *y == -60 && *z == 5 && aether_data::block_name(*s as u32) == Some("minecraft:lava"))
        .collect();
    assert!(got.is_some(), "lava flows three blocks; lava updates: {:?}", lava_seen);
    let drain = Instant::now() + Duration::from_millis(1500);
    while Instant::now() < drain {
        let remaining = drain.saturating_duration_since(Instant::now());
        if let Some((id, body)) = alice.next_raw(remaining.as_millis().min(200) as u64).await {
            alice.skipped.push((id, body));
        }
    }
    assert!(
        !alice.skipped.iter().any(|(id, body)| *id == ids::play_clientbound::BLOCK_UPDATE && matches!(block_update_info(body), ((x, y, z), s) if x == -2 && y == -60 && z == 5 && aether_data::block_name(s as u32) == Some("minecraft:lava"))),
        "lava must not spread past three blocks"
    );
    // A water source next to a lava source turns the lava into obsidian.
    // Fresh spot: water is placed first, then lava, so water ticks first.
    alice.skipped.clear();
    alice.command("setblock -6 -60 12 water[level=0]").await;
    let got = wait_block_update(&mut alice, 20000, |p, s| p == (-6, -60, 12) && s == water_state(0)).await;
    assert!(got.is_some(), "water source placed for hardening");
    alice.command("setblock -5 -60 12 lava[level=0]").await;
    let got = wait_block_update(&mut alice, 20000, |p, s| p == (-5, -60, 12) && s == obsidian).await;
    assert!(got.is_some(), "water flowing into a lava source makes obsidian");
    // Water above a lava source also hardens it.
    alice.skipped.clear();
    alice.command("setblock 6 -60 11 lava[level=0]").await;
    let _ = wait_block_update(&mut alice, 20000, |p, s| p == (6, -60, 11) && aether_data::block_name(s as u32) == Some("minecraft:lava")).await;
    alice.command("setblock 6 -59 11 water[level=0]").await;
    let got = wait_block_update(&mut alice, 20000, |p, s| p == (6, -60, 11) && s == obsidian).await;
    assert!(got.is_some(), "water falling onto a lava source makes obsidian");

    alice.skipped.clear();
    alice.command("stop").await;
    let _ = alice.wait_for(ids::play_clientbound::DISCONNECT, 8000).await.expect("disconnect on stop");
    let status = server.stop_and_wait(Duration::from_secs(10)).expect("server exits");
    assert!(status.success());
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn hostile_mobs_ai_arrows_explosions_and_persistence() {
    let dir = temp_dir("aether-hostile");
    let port = free_port();
    let world = dir.join("world");
    let config = write_config(&dir, port, &world, &["Tester"]);
    let mut server = spawn_server(&dir, config.clone());
    assert!(wait_for_port(port).await, "server did not start: {}", log_tail(&server));

    let mut alice = Client::join(port, "Tester").await;
    alice.skipped.clear();
    let zombie_type = data::entity_type_id("minecraft:zombie").unwrap();
    let arrow_type = data::entity_type_id("minecraft:arrow").unwrap();
    let mut health = 20.0f32;

    // ---- Zombie: notices the player two blocks away, walks up and attacks ----
    alice.command("summon zombie ~2 ~ ~").await;
    let mut zombie: Option<i32> = None;
    let deadline = Instant::now() + Duration::from_secs(6);
    while Instant::now() < deadline && zombie.is_none() {
        let Some((id, body)) = alice.next_raw(500).await else { continue };
        if id == ids::play_clientbound::ADD_ENTITY {
            let (eid, etype) = add_entity_info(&body);
            if etype == zombie_type {
                zombie = Some(eid);
                break;
            }
        }
        alice.skipped.push((id, body));
    }
    let zombie = zombie.unwrap_or_else(|| panic!("summoned zombie AddEntity; log: {}", log_tail(&server)));
    let mut hit = false;
    let deadline = Instant::now() + Duration::from_secs(8);
    while Instant::now() < deadline && !hit {
        let Some((id, body)) = alice.next_raw(500).await else { continue };
        match id {
            ids::play_clientbound::SET_HEALTH => {
                let mut r = Reader::new(&body);
                let h = r.read_f32().unwrap();
                if h < health - 2.0 {
                    health = h;
                    hit = true;
                    break;
                }
            }
            ids::play_clientbound::TELEPORT_ENTITY
            | ids::play_clientbound::SET_ENTITY_DATA
            | ids::play_clientbound::ENTITY_EVENT => {}
            _ => alice.skipped.push((id, body)),
        }
    }
    assert!(hit, "the zombie should walk to the player and hit them; log: {}", log_tail(&server));
    assert!(health > 0.0 && health <= 17.05, "zombie melee damage on normal: {}", health);

    // Kill the zombie with melee hits (4 health each).
    for _ in 0..6 {
        alice.attack(zombie).await;
    }
    let mut zombie_gone = false;
    let deadline = Instant::now() + Duration::from_secs(4);
    while Instant::now() < deadline && !zombie_gone {
        let Some((id, body)) = alice.next_raw(500).await else { continue };
        if id == ids::play_clientbound::REMOVE_ENTITIES && remove_entities_info(&body).contains(&zombie) {
            zombie_gone = true;
            break;
        }
        alice.skipped.push((id, body));
    }
    assert!(zombie_gone, "zombie removed after melee hits; log: {}", log_tail(&server));

    // ---- Creeper: walks in, burns its fuse and explodes ----
    alice.skipped.clear();
    alice.command("summon creeper ~2 ~ ~").await;
    let mut exploded = false;
    let deadline = Instant::now() + Duration::from_secs(6);
    while Instant::now() < deadline && !exploded {
        let Some((id, body)) = alice.next_raw(500).await else { continue };
        if id == ids::play_clientbound::SET_HEALTH {
            let mut r = Reader::new(&body);
            let h = r.read_f32().unwrap();
            if h < health - 5.0 {
                health = h;
                exploded = true;
                break;
            }
        }
        if id != ids::play_clientbound::BLOCK_UPDATE && id != ids::play_clientbound::ADD_ENTITY {
            alice.skipped.push((id, body));
        }
    }
    assert!(exploded, "creeper explosion damages the nearby player; log: {}", log_tail(&server));
    assert!(health > 0.0, "player survives one creeper blast from this distance: {}", health);

    // ---- Skeleton: shoots an arrow that hurts the player ----
    alice.skipped.clear();
    let health_before_skeleton = health;
    alice.command("summon skeleton ~2 ~ ~").await;
    let mut skeleton: Option<i32> = None;
    let mut saw_arrow = false;
    let mut hurt_by_arrow = false;
    let deadline = Instant::now() + Duration::from_secs(6);
    while Instant::now() < deadline && !(hurt_by_arrow && skeleton.is_some()) {
        let Some((id, body)) = alice.next_raw(500).await else { continue };
        match id {
            ids::play_clientbound::ADD_ENTITY => {
                let (eid, etype) = add_entity_info(&body);
                if etype == arrow_type {
                    saw_arrow = true;
                } else if etype == data::entity_type_id("minecraft:skeleton").unwrap() {
                    skeleton = Some(eid);
                }
                alice.skipped.push((id, body));
            }
            ids::play_clientbound::SET_HEALTH => {
                let mut r = Reader::new(&body);
                let h = r.read_f32().unwrap();
                if h < health_before_skeleton - 2.0 {
                    health = h;
                    hurt_by_arrow = true;
                }
            }
            _ => alice.skipped.push((id, body)),
        }
    }
    assert!(saw_arrow, "skeleton fires an arrow entity; log: {}", log_tail(&server));
    assert!(hurt_by_arrow, "the arrow hits the player (health {} -> {}); log: {}", health_before_skeleton, health, log_tail(&server));
    let skeleton = skeleton.unwrap_or_else(|| panic!("skeleton AddEntity; log: {}", log_tail(&server)));
    for _ in 0..6 {
        alice.attack(skeleton).await;
    }
    let mut skeleton_gone = false;
    let deadline = Instant::now() + Duration::from_secs(4);
    while Instant::now() < deadline && !skeleton_gone {
        let Some((id, body)) = alice.next_raw(500).await else { continue };
        if id == ids::play_clientbound::REMOVE_ENTITIES && remove_entities_info(&body).contains(&skeleton) {
            skeleton_gone = true;
            break;
        }
        alice.skipped.push((id, body));
    }
    assert!(skeleton_gone, "skeleton removed after melee hits; log: {}", log_tail(&server));

    // ---- A far zombie waits while the world is saved and reloaded ----
    alice.skipped.clear();
    alice.command("summon zombie ~30 ~ ~").await;
    let mut far_zombie: Option<i32> = None;
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline && far_zombie.is_none() {
        let Some((id, body)) = alice.next_raw(500).await else { continue };
        if id == ids::play_clientbound::ADD_ENTITY {
            let (eid, etype) = add_entity_info(&body);
            if etype == zombie_type {
                far_zombie = Some(eid);
                break;
            }
        }
        alice.skipped.push((id, body));
    }
    assert!(far_zombie.is_some(), "far zombie summoned; log: {}", log_tail(&server));

    alice.skipped.clear();
    alice.command("stop").await;
    let _ = alice.wait_for(ids::play_clientbound::DISCONNECT, 8000).await.expect("disconnect on stop");
    let status = server.stop_and_wait(Duration::from_secs(10)).expect("server exits");
    assert!(status.success());

    let port2 = free_port();
    let config2 = write_config(&dir, port2, &world, &["Tester"]);
    let mut server2 = spawn_server(&dir, config2);
    assert!(wait_for_port(port2).await, "restarted server did not start: {}", log_tail(&server2));
    let mut alice2 = Client::join(port2, "Tester").await;
    let mut reloaded = alice2.skipped.iter().any(|(id, body)| {
        *id == ids::play_clientbound::ADD_ENTITY && add_entity_info(body).1 == zombie_type
    });
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline && !reloaded {
        let Some((id, body)) = alice2.next_raw(500).await else { continue };
        if id == ids::play_clientbound::ADD_ENTITY && add_entity_info(&body).1 == zombie_type {
            reloaded = true;
            break;
        }
    }
    assert!(reloaded, "saved zombie reloads from the chunk entities list; log: {}", log_tail(&server2));

    alice2.skipped.clear();
    alice2.command("stop").await;
    let _ = alice2.wait_for(ids::play_clientbound::DISCONNECT, 8000).await;
    let status = server2.stop_and_wait(Duration::from_secs(10)).expect("second server exits");
    assert!(status.success());
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn mechanical_blocks_redstone_devices_and_tnt() {
    let dir = temp_dir("aether-mechanical");
    let port = free_port();
    let world = dir.join("world");
    let config = write_config(&dir, port, &world, &["Tester"]);
    let mut server = spawn_server(&dir, config);
    assert!(wait_for_port(port).await, "server did not start: {}", log_tail(&server));

    let mut alice = Client::join(port, "Tester").await;
    alice.move_to(0.5, -60.0, 0.5).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    alice.skipped.clear();

    let lamp_lit = data::block_state("minecraft:redstone_lamp", &[("lit", "true")]).unwrap() as i32;
    let lamp_unlit = data::block_state("minecraft:redstone_lamp", &[("lit", "false")]).unwrap() as i32;
    let repeater = |powered: &str| {
        data::block_state(
            "minecraft:repeater",
            &[("delay", "2"), ("facing", "east"), ("locked", "false"), ("powered", powered)],
        )
        .unwrap() as i32
    };

    // ---- Repeater: delay and directional output ----
    alice.command("setblock 1 -60 0 repeater[delay=2,facing=east,locked=false,powered=false]").await;
    let got = wait_block_update(&mut alice, 5000, |p, s| p == (1, -60, 0) && s == repeater("false")).await;
    assert!(got.is_some(), "repeater placed off; log: {}", log_tail(&server));
    alice.command("setblock 2 -60 0 redstone_wire").await;
    let got = wait_block_update(&mut alice, 5000, |p, s| p == (2, -60, 0) && s == wire_state(0, "none", "none", "none", "side")).await;
    assert!(got.is_some(), "wire placed in front of the repeater");
    alice.command("setblock 3 -60 0 redstone_lamp").await;
    assert!(wait_block_update(&mut alice, 5000, |p, s| p == (3, -60, 0) && s == lamp_unlit).await.is_some());
    alice.skipped.clear();
    alice.command("setblock 0 -60 0 redstone_block").await;
    let got = wait_block_update(&mut alice, 5000, |p, s| p == (1, -60, 0) && s == repeater("true")).await;
    assert!(got.is_some(), "repeater powers from the block behind it");
    let got = wait_block_update(&mut alice, 5000, |p, s| p == (2, -60, 0) && s == wire_state(15, "none", "none", "side", "side")).await;
    assert!(got.is_some(), "repeater drives the wire in front of it");
    assert!(wait_block_update(&mut alice, 5000, |p, s| p == (3, -60, 0) && s == lamp_lit).await.is_some(), "lamp lights from repeater-driven wire");
    alice.command("setblock 1 -60 1 redstone_wire").await;
    let got = wait_block_update(&mut alice, 5000, |p, s| p == (1, -60, 1) && s == wire_state(0, "side", "none", "none", "none")).await;
    assert!(got.is_some(), "a wire on the side of a powered repeater stays unpowered");
    alice.command("setblock 0 -60 0 air").await;
    assert!(wait_block_update(&mut alice, 5000, |p, s| p == (1, -60, 0) && s == repeater("false")).await.is_some(), "repeater turns off after losing input");
    assert!(wait_block_update(&mut alice, 5000, |p, s| p == (2, -60, 0) && s == wire_state(0, "none", "none", "side", "side")).await.is_some());
    assert!(wait_block_update(&mut alice, 5000, |p, s| p == (3, -60, 0) && s == lamp_unlit).await.is_some());

    // ---- Button: press powers, release after its press time ----
    let button_off = data::block_state("minecraft:stone_button", &[("face", "floor"), ("facing", "north"), ("powered", "false")]).unwrap() as i32;
    let button_on = data::block_state("minecraft:stone_button", &[("face", "floor"), ("facing", "north"), ("powered", "true")]).unwrap() as i32;
    alice.command("setblock 5 -60 0 stone_button[face=floor,facing=north,powered=false]").await;
    assert!(wait_block_update(&mut alice, 5000, |p, s| p == (5, -60, 0) && s == button_off).await.is_some(), "button placed off");
    alice.command("setblock 6 -60 0 redstone_lamp").await;
    assert!(wait_block_update(&mut alice, 5000, |p, s| p == (6, -60, 0) && s == lamp_unlit).await.is_some());
    alice.skipped.clear();
    alice.use_item_on(5, -60, 0, 1, 901).await;
    assert!(wait_block_update(&mut alice, 5000, |p, s| p == (5, -60, 0) && s == button_on).await.is_some(), "pressing the button powers it");
    assert!(wait_block_update(&mut alice, 5000, |p, s| p == (6, -60, 0) && s == lamp_lit).await.is_some(), "powered button lights the lamp");
    assert!(wait_block_update(&mut alice, 5000, |p, s| p == (5, -60, 0) && s == button_off).await.is_some(), "button releases after its press time");
    assert!(wait_block_update(&mut alice, 5000, |p, s| p == (6, -60, 0) && s == lamp_unlit).await.is_some(), "lamp turns off after button release");

    // ---- Pressure plate: follows the player standing on it ----
    let plate_off = data::block_state("minecraft:oak_pressure_plate", &[("powered", "false")]).unwrap() as i32;
    let plate_on = data::block_state("minecraft:oak_pressure_plate", &[("powered", "true")]).unwrap() as i32;
    alice.command("setblock 0 -60 2 oak_pressure_plate[powered=false]").await;
    assert!(wait_block_update(&mut alice, 5000, |p, s| p == (0, -60, 2) && s == plate_off).await.is_some(), "pressure plate placed off");
    alice.command("setblock 0 -60 3 redstone_lamp").await;
    assert!(wait_block_update(&mut alice, 5000, |p, s| p == (0, -60, 3) && s == lamp_unlit).await.is_some());
    alice.skipped.clear();
    alice.move_to(0.5, -60.0, 2.5).await;
    assert!(wait_block_update(&mut alice, 5000, |p, s| p == (0, -60, 2) && s == plate_on).await.is_some(), "plate powers when a player stands on it");
    assert!(wait_block_update(&mut alice, 5000, |p, s| p == (0, -60, 3) && s == lamp_lit).await.is_some(), "powered plate lights the lamp");
    alice.move_to(0.5, -60.0, 0.5).await;
    assert!(wait_block_update(&mut alice, 5000, |p, s| p == (0, -60, 2) && s == plate_off).await.is_some(), "plate releases when the player leaves");
    assert!(wait_block_update(&mut alice, 5000, |p, s| p == (0, -60, 3) && s == lamp_unlit).await.is_some(), "lamp turns off when the plate releases");

    // ---- Door: item places two halves, use toggles, redstone opens ----
    alice.move_to(4.5, -60.0, 6.5).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    let door_state = |half: &str, open: &str, powered: &str| {
        data::block_state(
            "minecraft:oak_door",
            &[("facing", "north"), ("half", half), ("hinge", "left"), ("open", open), ("powered", powered)],
        )
        .unwrap() as i32
    };
    alice.command("give oak_door 1").await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    alice.skipped.clear();
    alice.use_item_on(4, -61, 4, 1, 910).await;
    let got = wait_block_update(&mut alice, 5000, |p, s| p == (4, -60, 4) && s == door_state("lower", "false", "false")).await;
    assert!(got.is_some(), "door lower half placed; log: {}", log_tail(&server));
    let got = wait_block_update(&mut alice, 5000, |p, s| p == (4, -59, 4) && s == door_state("upper", "false", "false")).await;
    assert!(got.is_some(), "door upper half placed");
    alice.skipped.clear();
    alice.use_item_on(4, -60, 4, 1, 911).await;
    let got = wait_block_update(&mut alice, 5000, |p, s| p == (4, -60, 4) && s == door_state("lower", "true", "false")).await;
    assert!(got.is_some(), "using the door opens the lower half");
    let got = wait_block_update(&mut alice, 5000, |p, s| p == (4, -59, 4) && s == door_state("upper", "true", "false")).await;
    assert!(got.is_some(), "using the door opens the upper half");
    alice.command("setblock 5 -60 4 redstone_block").await;
    let got = wait_block_update(&mut alice, 5000, |p, s| p == (4, -60, 4) && s == door_state("lower", "true", "true")).await;
    assert!(got.is_some(), "redstone powers the door");
    let got = wait_block_update(&mut alice, 5000, |p, s| p == (4, -59, 4) && s == door_state("upper", "true", "true")).await;
    assert!(got.is_some(), "redstone powers the upper door half");
    alice.command("setblock 5 -60 4 air").await;
    let got = wait_block_update(&mut alice, 5000, |p, s| p == (4, -60, 4) && s == door_state("lower", "false", "false")).await;
    assert!(got.is_some(), "door closes without power");
    let got = wait_block_update(&mut alice, 5000, |p, s| p == (4, -59, 4) && s == door_state("upper", "false", "false")).await;
    assert!(got.is_some(), "upper door half closes without power");

    // ---- Trapdoor: use toggles, redstone opens and closes ----
    let trapdoor = |open: &str, powered: &str| {
        data::block_state(
            "minecraft:oak_trapdoor",
            &[("facing", "north"), ("half", "bottom"), ("open", open), ("powered", powered), ("waterlogged", "false")],
        )
        .unwrap() as i32
    };
    alice.command("setblock 6 -60 6 oak_trapdoor[facing=north,half=bottom,open=false,powered=false,waterlogged=false]").await;
    assert!(wait_block_update(&mut alice, 5000, |p, s| p == (6, -60, 6) && s == trapdoor("false", "false")).await.is_some(), "trapdoor placed closed");
    alice.use_item_on(6, -60, 6, 1, 912).await;
    assert!(wait_block_update(&mut alice, 5000, |p, s| p == (6, -60, 6) && s == trapdoor("true", "false")).await.is_some(), "using the trapdoor opens it");
    alice.command("setblock 7 -60 6 redstone_block").await;
    assert!(wait_block_update(&mut alice, 5000, |p, s| p == (6, -60, 6) && s == trapdoor("true", "true")).await.is_some(), "redstone powers the trapdoor");
    alice.command("setblock 7 -60 6 air").await;
    assert!(wait_block_update(&mut alice, 5000, |p, s| p == (6, -60, 6) && s == trapdoor("false", "false")).await.is_some(), "trapdoor closes without power");

    // ---- TNT: redstone ignites, the explosion chains to nearby TNT ----
    alice.skipped.clear();
    let stone = data::block_default("minecraft:stone").unwrap() as i32;
    let tnt = data::block_default("minecraft:tnt").unwrap() as i32;
    alice.command("setblock -4 -59 4 stone").await;
    assert!(wait_block_update(&mut alice, 5000, |p, s| p == (-4, -59, 4) && s == stone).await.is_some());
    // At (-4, -58, 8) the stone is outside the first blast (radius 4) but
    // inside the guaranteed core (radius - 1) of the chained TNT blast.
    alice.command("setblock -4 -58 8 stone").await;
    assert!(wait_block_update(&mut alice, 5000, |p, s| p == (-4, -58, 8) && s == stone).await.is_some());
    alice.command("setblock -4 -60 4 tnt").await;
    assert!(wait_block_update(&mut alice, 5000, |p, s| p == (-4, -60, 4) && s == tnt).await.is_some());
    alice.command("setblock -4 -60 6 tnt").await;
    assert!(wait_block_update(&mut alice, 5000, |p, s| p == (-4, -60, 6) && s == tnt).await.is_some());
    alice.skipped.clear();
    alice.command("setblock -5 -60 4 redstone_block").await;
    assert!(wait_block_update(&mut alice, 10000, |p, s| p == (-4, -60, 4) && s == 0).await.is_some(), "ignited TNT disappears after its fuse; log: {}", log_tail(&server));
    assert!(wait_block_update(&mut alice, 10000, |p, s| p == (-4, -59, 4) && s == 0).await.is_some(), "first explosion removes the stone above TNT");
    assert!(wait_block_update(&mut alice, 10000, |p, s| p == (-4, -58, 8) && s == 0).await.is_some(), "chained TNT explodes and removes the far stone; log: {}", log_tail(&server));

    alice.skipped.clear();
    alice.command("stop").await;
    let _ = alice.wait_for(ids::play_clientbound::DISCONNECT, 8000).await.expect("disconnect on stop");
    let status = server.stop_and_wait(Duration::from_secs(10)).expect("server exits");
    assert!(status.success());
    let _ = std::fs::remove_dir_all(&dir);
}

async fn rcon_exchange(stream: &mut TcpStream, id: i32, kind: i32, body: &str) -> (i32, i32, String) {
    let mut out = Vec::new();
    let len = (4 + 4 + body.len() + 2) as i32;
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(&id.to_le_bytes());
    out.extend_from_slice(&kind.to_le_bytes());
    out.extend_from_slice(body.as_bytes());
    out.extend_from_slice(&[0, 0]);
    stream.write_all(&out).await.unwrap();
    stream.flush().await.unwrap();
    let mut len_buf = [0u8; 4];
    tokio::time::timeout(Duration::from_secs(5), stream.read_exact(&mut len_buf))
        .await
        .expect("rcon response timeout")
        .expect("rcon response length");
    let len = i32::from_le_bytes(len_buf) as usize;
    let mut buf = vec![0u8; len];
    stream.read_exact(&mut buf).await.unwrap();
    let rid = i32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]);
    let rtype = i32::from_le_bytes([buf[4], buf[5], buf[6], buf[7]]);
    let text = String::from_utf8_lossy(&buf[8..buf.len() - 2]).to_string();
    (rid, rtype, text)
}

async fn http_get(port: u16, path: &str) -> String {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let request = format!("GET {} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n", path);
    stream.write_all(request.as_bytes()).await.unwrap();
    stream.flush().await.unwrap();
    let mut out = Vec::new();
    stream.read_to_end(&mut out).await.unwrap();
    String::from_utf8_lossy(&out).to_string()
}

#[tokio::test]
async fn ops_reload_rcon_and_http_metrics() {
    let dir = temp_dir("aether-ops");
    let port = free_port();
    let rcon_port = free_port();
    let http_port = free_port();
    let world = dir.join("world");
    let config_path = write_config(&dir, port, &world, &["Tester"]);
    let original = std::fs::read_to_string(&config_path).unwrap();
    let extra = format!(
        "rcon_enabled = true\nrcon_bind = \"127.0.0.1:{rcon_port}\"\nrcon_password = \"secret\"\nhttp_metrics_bind = \"127.0.0.1:{http_port}\"\n"
    );
    std::fs::write(&config_path, format!("{original}{extra}")).unwrap();
    let mut server = spawn_server(&dir, config_path.clone());
    assert!(wait_for_port(port).await, "server did not start: {}", log_tail(&server));
    assert!(wait_for_port(rcon_port).await, "rcon did not start: {}", log_tail(&server));
    assert!(wait_for_port(http_port).await, "http metrics did not start: {}", log_tail(&server));

    // RCON: wrong password is refused, correct password authenticates.
    let mut rcon = TcpStream::connect(("127.0.0.1", rcon_port)).await.unwrap();
    let (id, kind, _) = rcon_exchange(&mut rcon, 1, 3, "wrong").await;
    assert_eq!((id, kind), (-1, 2), "wrong RCON password must fail");
    let (id, kind, _) = rcon_exchange(&mut rcon, 2, 3, "secret").await;
    assert_eq!((id, kind), (2, 2), "RCON authentication");
    let (id, kind, text) = rcon_exchange(&mut rcon, 3, 2, "list").await;
    assert_eq!((id, kind), (3, 0));
    assert!(text.contains("maximum of 10 players"), "list output: {:?}", text);
    let (_, _, text) = rcon_exchange(&mut rcon, 4, 2, "bogus").await;
    assert!(text.contains("Unknown console command"), "unknown command reply: {:?}", text);

    // Live reload: edit the file, run "reload" over RCON.
    let edited = original
        .replace("motd = \"Aether Test Server\"", "motd = \"Reloaded MOTD\"")
        .replace("max_players = 10", "max_players = 12")
        .replace("difficulty = \"normal\"", "difficulty = \"hard\"");
    std::fs::write(&config_path, format!("{edited}{extra}")).unwrap();
    let (_, _, text) = rcon_exchange(&mut rcon, 5, 2, "reload").await;
    assert!(text.contains("Configuration reloaded"), "reload reply: {:?}", text);
    assert!(text.contains("max_players=12") && text.contains("difficulty=hard"), "reload reply: {:?}", text);
    let (_, _, text) = rcon_exchange(&mut rcon, 6, 2, "list").await;
    assert!(text.contains("maximum of 12 players"), "list after reload: {:?}", text);

    // Status ping shows the reloaded MOTD and capacity.
    let mut status = Client::connect(port).await;
    let mut w = Writer::new();
    w.write_varint(777);
    w.write_string("localhost");
    w.write_u16(port);
    w.write_varint(1);
    status.send(ids::handshake_serverbound::INTENTION, &w.into_inner()).await;
    status.send(ids::status_serverbound::STATUS_REQUEST, &[]).await;
    let body = status.wait_for(ids::status_clientbound::STATUS_RESPONSE, 5000).await.expect("status response");
    let mut r = Reader::new(&body);
    let json: serde_json::Value = serde_json::from_str(&r.read_string(32767).unwrap()).unwrap();
    assert_eq!(json["description"]["text"], "Reloaded MOTD");
    assert_eq!(json["players"]["max"], 12);
    drop(status);

    // HTTP metrics endpoint.
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut metrics = String::new();
    while Instant::now() < deadline {
        metrics = http_get(http_port, "/metrics").await;
        if metrics.contains("aether_tps") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    assert!(metrics.starts_with("HTTP/1.1 200 OK"), "metrics status line: {:?}", metrics.lines().next());
    assert!(metrics.contains("aether_tps ") && metrics.contains("aether_online "), "metrics body: {}", metrics);
    let not_found = http_get(http_port, "/nope").await;
    assert!(not_found.starts_with("HTTP/1.1 404"), "unknown path status line: {:?}", not_found.lines().next());

    // RCON "stop" shuts the server down cleanly.
    let body = "stop";
    let mut out = Vec::new();
    let len = (4 + 4 + body.len() + 2) as i32;
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(&7i32.to_le_bytes());
    out.extend_from_slice(&2i32.to_le_bytes());
    out.extend_from_slice(body.as_bytes());
    out.extend_from_slice(&[0, 0]);
    rcon.write_all(&out).await.unwrap();
    rcon.flush().await.unwrap();
    let mut reply = [0u8; 64];
    let _ = tokio::time::timeout(Duration::from_secs(2), rcon.read(&mut reply)).await;
    let status = server.stop_and_wait(Duration::from_secs(10)).expect("server exits after RCON stop");
    assert!(status.success());
    let _ = std::fs::remove_dir_all(&dir);
}
