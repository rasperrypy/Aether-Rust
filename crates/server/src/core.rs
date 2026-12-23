//! Authoritative game core: players, tick loop, play packets, commands, chat,
//! block changes and world saving.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

use aether_config::{difficulty_id, difficulty_name, gamemode_id, gamemode_name, Config};
use aether_data as data;
use aether_metrics::Metrics;
use aether_nbt::{Compound, Tag};
use aether_protocol::buf::Reader;
use aether_protocol::ids;
use aether_protocol::packets::play::{
    self, Clientbound, MetadataEntry, MetadataValue, PlayLogin, PlayerInfoEntry, WorldClock,
};
use aether_protocol::packets::{GameProfileProperty, ItemStack};
use aether_storage as storage;
use aether_tick::TickTimer;
use aether_util::Uuid;
use aether_world::{lighting, World, MAX_Y, MIN_Y};
use tokio::sync::{mpsc, watch};
use tracing::{debug, info, warn};

use crate::commands;
use crate::containers::{self, BlockEntity, BlockEntityKind, MenuKind, OpenMenu};
use crate::mobs::{self, MobKind};
use crate::recipes;
use crate::{CoreEvent, JoinRequest, Shared};

struct Player {
    entity_id: i32,
    uuid: Uuid,
    name: String,
    properties: Vec<GameProfileProperty>,
    tx: mpsc::Sender<Vec<u8>>,
    x: f64,
    y: f64,
    z: f64,
    yaw: f32,
    pitch: f32,
    on_ground: bool,
    gamemode: u8,
    flying: bool,
    inventory: Vec<ItemStack>,
    held: i16,
    health: f32,
    food: i32,
    saturation: f32,
    exp_bar: f32,
    exp_level: i32,
    exp_total: i32,
    teleport_id: i32,
    pending_keepalive: Option<(i64, Instant)>,
    sent_chunks: HashSet<(i32, i32)>,
    /// Chunks in view that are not sent yet (paced by chunk batch flow control).
    chunk_queue: VecDeque<(i32, i32)>,
    /// Chunks per tick reported by the client (`chunk_batch_received`).
    chunks_per_tick: f32,
    /// Chunk batches sent and not yet acknowledged by the client.
    unacked_batches: u32,
    /// Tick of the last chunk batch sent.
    last_batch_tick: u64,
    /// Passive mob entity ids currently spawned on this client.
    known_mobs: HashSet<i32>,
    center: (i32, i32),
    latency: i32,
    fall_distance: f32,
    dead: bool,
}

/// An encoded chunk packet cached for a chunk content version and block
/// entity version.
struct CachedChunkPacket {
    bytes: Vec<u8>,
    world_version: u64,
    be_version: u64,
}

/// A dropped item lying in the world (simple physics, pickup and despawn).
struct ItemEntity {
    item: ItemStack,
    x: f64,
    y: f64,
    z: f64,
    vx: f64,
    vy: f64,
    vz: f64,
    age: i32,
    pickup_delay: i32,
}

/// A passive or hostile mob with simple wandering/chasing AI and health.
struct Mob {
    entity_id: i32,
    kind: &'static MobKind,
    uuid: Uuid,
    x: f64,
    y: f64,
    z: f64,
    yaw: f32,
    target_yaw: f32,
    health: f32,
    walking: bool,
    ai_timer: i32,
    attack_cooldown: i32,
    /// Creeper fuse in ticks (-1 when not fusing).
    fuse: i32,
    /// Ticks until the next daylight burn damage.
    burn_timer: i32,
}

/// An arrow shot by a skeleton.
struct Arrow {
    x: f64,
    y: f64,
    z: f64,
    vx: f64,
    vy: f64,
    vz: f64,
    damage: f32,
    age: i32,
}

/// The game core.
pub struct Core {
    shared: Arc<Shared>,
    config: Config,
    world: World,
    world_dir: PathBuf,
    region_dir: PathBuf,
    legacy_dir: PathBuf,
    level_path: PathBuf,
    players: HashMap<u64, Player>,
    next_entity_id: i32,
    next_teleport_id: i32,
    container_state: i32,
    metrics: Metrics,
    difficulty: u8,
    commands_payload: Vec<u8>,
    kick_queue: Vec<(u64, String)>,
    tick_count: u64,
    last_keepalive: Instant,
    last_autosave: Instant,
    last_metrics_log: Instant,
    shutdown_now: bool,
    /// World spawn point used for new players, respawns and level.dat.
    spawn: (i32, i32, i32),
    entities: HashMap<i32, ItemEntity>,
    mobs: HashMap<i32, Mob>,
    arrows: HashMap<i32, Arrow>,
    /// Chunks whose saved entities were already handed to the simulation.
    entity_chunks_loaded: HashSet<(i32, i32)>,
    /// Chests, furnaces and other stored block entities by block position.
    block_entities: HashMap<(i32, i32, i32), BlockEntity>,
    /// Menus open per player (window 0 is created on demand).
    menus: HashMap<u64, OpenMenu>,
    /// Chunks whose saved block entities were already handed to the core.
    block_entity_chunks_loaded: HashSet<(i32, i32)>,
    /// Boolean game rules, persisted in level.dat.
    game_rules: HashMap<String, bool>,
    /// 0 = clear, 1 = rain, 2 = thunder.
    weather: u8,
    /// Ticks until the current rain/thunder ends (0 = no timer).
    weather_timer: u64,
    mob_spawn_timer: u64,
    hostile_spawn_timer: u64,
    /// Delayed block checks for gravity, water flow and plant support,
    /// ordered by due tick.
    delayed_blocks: BinaryHeap<Reverse<(u64, i32, i32, i32)>>,
    delayed_set: HashSet<(i32, i32, i32)>,
    /// Chunks whose light must be recomputed after block changes.
    pending_light: HashSet<(i32, i32)>,
    /// Encoded chunk packets keyed by chunk (see `CachedChunkPacket`).
    chunk_cache: HashMap<(i32, i32), CachedChunkPacket>,
    /// Latest block entity change version per chunk.
    chunk_be_versions: HashMap<(i32, i32), u64>,
    chunk_be_clock: u64,
    /// Path of the configuration file, used for live reload.
    config_path: PathBuf,
    /// Tick at which each pressed button releases.
    pending_button_off: HashMap<(i32, i32, i32), u64>,
    /// Tick at which each changed repeater takes its input state.
    pending_repeaters: HashMap<(i32, i32, i32), u64>,
    /// Tick at which each primed TNT explodes.
    primed_tnt: HashMap<(i32, i32, i32), u64>,
    /// Pressure plates that may need to release (powered plates and plates
    /// standing under an entity).
    active_pressure_plates: HashSet<(i32, i32, i32)>,
}

impl Core {
    pub fn new(
        shared: Arc<Shared>,
        config: Config,
        world: World,
        world_dir: PathBuf,
        region_dir: PathBuf,
        legacy_dir: PathBuf,
        level_path: PathBuf,
        spawn: (i32, i32, i32),
        config_path: PathBuf,
    ) -> Core {
        let difficulty = config.difficulty_id();
        let now = Instant::now();
        let mut game_rules: HashMap<String, bool> = commands::GAME_RULES
            .iter()
            .map(|name| (name.to_string(), *name != "keepInventory"))
            .collect();
        let mut weather = 0u8;
        let mut weather_timer = 0u64;
        let mut pending_button_off: HashMap<(i32, i32, i32), u64> = HashMap::new();
        let mut pending_repeaters: HashMap<(i32, i32, i32), u64> = HashMap::new();
        let mut primed_tnt: HashMap<(i32, i32, i32), u64> = HashMap::new();
        if let Ok(root) = storage::read_gzip_nbt(&level_path) {
            if let Some(data) = storage::level_data(&root) {
                if let Some(rules) = data.get_compound("GameRules") {
                    for (name, value) in rules.iter() {
                        if let (Some(slot), Some(text)) = (game_rules.get_mut(name), value.as_str()) {
                            *slot = text.eq_ignore_ascii_case("true");
                        }
                    }
                }
                if data.get_bool("raining").unwrap_or(false) {
                    weather = if data.get_bool("thundering").unwrap_or(false) { 2 } else { 1 };
                    weather_timer = data.get_i64("weather_timer").unwrap_or(0).max(0) as u64;
                }
                if let Some(timers) = data.get_compound("aether_redstone_timers") {
                    let lists = [
                        ("buttons", &mut pending_button_off),
                        ("repeaters", &mut pending_repeaters),
                        ("tnt", &mut primed_tnt),
                    ];
                    for (key, target) in lists {
                        let Some(list) = timers.get(key).and_then(|t| t.as_list()) else { continue };
                        for tag in list {
                            let Some(c) = tag.as_compound() else { continue };
                            let (Some(x), Some(y), Some(z)) = (c.get_i32("x"), c.get_i32("y"), c.get_i32("z")) else { continue };
                            let remaining = c.get_i64("t").unwrap_or(0).max(0) as u64;
                            target.insert((x, y, z), remaining);
                        }
                    }
                }
            }
        }
        Core {
            shared,
            config,
            world,
            world_dir,
            region_dir,
            legacy_dir,
            level_path,
            players: HashMap::new(),
            next_entity_id: 1,
            next_teleport_id: 0,
            container_state: 1,
            metrics: Metrics::new(),
            difficulty,
            commands_payload: commands::commands_payload(),
            kick_queue: Vec::new(),
            tick_count: 0,
            last_keepalive: now,
            last_autosave: now,
            last_metrics_log: now,
            shutdown_now: false,
            spawn,
            entities: HashMap::new(),
            mobs: HashMap::new(),
            arrows: HashMap::new(),
            entity_chunks_loaded: HashSet::new(),
            block_entities: HashMap::new(),
            menus: HashMap::new(),
            block_entity_chunks_loaded: HashSet::new(),
            game_rules,
            weather,
            weather_timer,
            mob_spawn_timer: 0,
            hostile_spawn_timer: 0,
            delayed_blocks: BinaryHeap::new(),
            delayed_set: HashSet::new(),
            pending_light: HashSet::new(),
            chunk_cache: HashMap::new(),
            chunk_be_versions: HashMap::new(),
            chunk_be_clock: 0,
            config_path,
            pending_button_off,
            pending_repeaters,
            primed_tnt,
            active_pressure_plates: HashSet::new(),
        }
    }

    /// Serializes pending button releases, repeater delays and TNT fuses as
    /// remaining ticks, for `level.dat` (`aether_redstone_timers`).
    fn timers_tag(&self) -> Tag {
        let now = self.tick_count;
        let encode = |map: &HashMap<(i32, i32, i32), u64>| -> Tag {
            let mut list = Vec::new();
            let mut entries: Vec<_> = map.iter().collect();
            entries.sort();
            for (&(x, y, z), &due) in entries {
                let mut c = Compound::new();
                c.insert("x", Tag::Int(x));
                c.insert("y", Tag::Int(y));
                c.insert("z", Tag::Int(z));
                c.insert("t", Tag::Long(due.saturating_sub(now) as i64));
                list.push(Tag::Compound(c));
            }
            Tag::List(list)
        };
        let mut root = Compound::new();
        root.insert("buttons", encode(&self.pending_button_off));
        root.insert("repeaters", encode(&self.pending_repeaters));
        root.insert("tnt", encode(&self.primed_tnt));
        Tag::Compound(root)
    }

    /// Main loop: handles events, ticks at 20 TPS and stops on shutdown.
    pub async fn run(mut self, mut events: mpsc::UnboundedReceiver<CoreEvent>, mut shutdown_rx: watch::Receiver<bool>) {
        let mut timer = TickTimer::new(20.0);
        loop {
            tokio::select! {
                biased;
                changed = shutdown_rx.changed() => {
                    if changed.is_err() || *shutdown_rx.borrow() {
                        break;
                    }
                }
                event = events.recv() => {
                    match event {
                        Some(ev) => self.handle_event(ev),
                        None => break,
                    }
                }
                _ = timer.wait() => {
                    let started = Instant::now();
                    self.tick();
                    self.metrics.record_tick(started.elapsed().as_secs_f64() * 1000.0);
                }
            }
            self.flush_light_updates();
            self.process_kicks();
            if self.shutdown_now {
                break;
            }
        }
        self.finish_shutdown();
    }

    fn handle_event(&mut self, event: CoreEvent) {
        match event {
            CoreEvent::Join(req) => self.handle_join(req),
            CoreEvent::Packet { conn, data } => self.handle_packet(conn, data),
            CoreEvent::ReaderClosed { conn } => self.remove_player(conn, "disconnected", true),
            CoreEvent::WriterFailed { conn } => self.remove_player(conn, "connection error", true),
            CoreEvent::Console(line) => {
                let response = self.handle_command_line(&line);
                if !response.is_empty() {
                    info!("console: {}", response);
                }
            }
            CoreEvent::Rcon { command, reply } => {
                let response = self.handle_command_line(&command);
                info!("rcon: {} -> {}", command.trim(), response);
                let _ = reply.send(response);
            }
        }
    }

    /// Runs a console/RCON command line and returns the response text.
    fn handle_command_line(&mut self, line: &str) -> String {
        let line = line.trim();
        if line.is_empty() {
            return String::new();
        }
        let mut parts = line.split_whitespace();
        let cmd = parts.next().unwrap_or("").to_ascii_lowercase();
        match cmd.as_str() {
            "stop" | "end" => {
                info!("stop requested from console");
                self.request_shutdown();
                "Stopping the server".to_string()
            }
            "save" => {
                let saved = self.save_world();
                format!("Saved {} dirty chunks", saved)
            }
            "list" => {
                let mut names: Vec<String> = self.players.values().map(|p| p.name.clone()).collect();
                names.sort();
                format!(
                    "There are {} of a maximum of {} players online: {}",
                    names.len(),
                    self.config.max_players,
                    names.join(", ")
                )
            }
            "metrics" => {
                let s = self.metrics.snapshot();
                format!(
                    "tps={:.2} mspt_avg={:.2} mspt_p95={:.2} mspt_max={:.2} worst_tick_ms={:.2} online={} total_ticks={} packets_in={} packets_out={} chunks_sent={} block_changes={} saves={}",
                    s.tps, s.mspt_avg, s.mspt_p95, s.mspt_max, s.worst_tick_ms, s.online, s.total_ticks,
                    s.packets_in, s.packets_out, s.chunks_sent, s.block_changes, s.saves
                )
            }
            "say" => {
                let rest = line[cmd.len()..].trim();
                if rest.is_empty() {
                    "Usage: say <message>".to_string()
                } else {
                    let pkt = Clientbound::SystemChat {
                        content: Tag::String(format!("[Server] {}", rest)),
                        overlay: false,
                    };
                    self.broadcast_packet(&pkt);
                    format!("Broadcast: {}", rest)
                }
            }
            "reload" => self.reload_config(),
            other => format!(
                "Unknown console command '{}'. Available: stop, save, list, metrics, say, reload",
                other
            ),
        }
    }

    /// Reloads the configuration file while running. Gameplay settings take
    /// effect immediately; settings that need a restart keep their old value.
    fn reload_config(&mut self) -> String {
        let mut new_config = match Config::load_or_create(&self.config_path) {
            Ok((config, _)) => config,
            Err(e) => return format!("Failed to load configuration: {}", e),
        };
        new_config.sanitize();
        let old = &self.config;
        let mut warned: Vec<&str> = Vec::new();
        macro_rules! keep {
            ($field:ident, $label:expr) => {
                if new_config.$field != old.$field {
                    warned.push($label);
                }
                new_config.$field = old.$field.clone();
            };
        }
        keep!(bind, "bind");
        keep!(view_distance, "view_distance");
        keep!(simulation_distance, "simulation_distance");
        keep!(online_mode, "online_mode");
        keep!(compression_threshold, "compression_threshold");
        keep!(world_dir, "world_dir");
        keep!(level_name, "level_name");
        keep!(seed, "seed");
        keep!(level_type, "level_type");
        keep!(rcon_enabled, "rcon_enabled");
        keep!(rcon_bind, "rcon_bind");
        keep!(rcon_password, "rcon_password");
        keep!(http_metrics_bind, "http_metrics_bind");
        keep!(ops, "ops (use /op and /deop)");
        keep!(whitelist, "whitelist (managed in access.json)");
        keep!(whitelist_enabled, "whitelist_enabled (use /whitelist)");
        if !warned.is_empty() {
            warn!("reload: restart-required settings kept unchanged: {}", warned.join(", "));
        }
        let new_difficulty = new_config.difficulty_id();
        self.config = new_config;
        if new_difficulty != self.difficulty {
            self.difficulty = new_difficulty;
            self.broadcast_packet(&Clientbound::ChangeDifficulty { difficulty: new_difficulty, locked: false });
        }
        *self.shared.config() = self.config.clone();
        format!(
            "Configuration reloaded (motd={:?}, max_players={}, difficulty={}, gamemode={}, autosave_seconds={}, keepalive_timeout_seconds={}, spawn_passive_mobs={})",
            self.config.motd,
            self.config.max_players,
            self.config.difficulty,
            self.config.gamemode,
            self.config.autosave_seconds,
            self.config.keepalive_timeout_seconds,
            self.config.spawn_passive_mobs
        )
    }

    fn request_shutdown(&mut self) {
        self.shutdown_now = true;
        let _ = self.shared.shutdown.send(true);
    }

    // -----------------------------------------------------------------------
    // Outbound helpers
    // -----------------------------------------------------------------------

    fn send_to(&mut self, conn: u64, bytes: Vec<u8>) {
        let result = match self.players.get(&conn) {
            Some(player) => Some(player.tx.try_send(bytes)),
            None => None,
        };
        match result {
            Some(Ok(())) => {
                self.metrics.packets_out += 1;
            }
            Some(Err(mpsc::error::TrySendError::Full(_))) => {
                self.kick_queue.push((conn, "Connection is too slow".into()));
            }
            Some(Err(mpsc::error::TrySendError::Closed(_))) => {
                self.kick_queue.push((conn, "Connection lost".into()));
            }
            None => {}
        }
    }

    fn queue_packet(&mut self, conn: u64, packet: &Clientbound) {
        let bytes = packet.encode();
        self.send_to(conn, bytes);
    }

    fn broadcast_packet(&mut self, packet: &Clientbound) {
        let bytes = packet.encode();
        let conns: Vec<u64> = self.players.keys().copied().collect();
        for conn in conns {
            self.send_to(conn, bytes.clone());
        }
    }

    fn send_system(&mut self, conn: u64, message: &str) {
        self.queue_packet(
            conn,
            &Clientbound::SystemChat { content: Tag::String(message.to_string()), overlay: false },
        );
    }

    fn broadcast_system(&mut self, message: &str) {
        self.broadcast_packet(&Clientbound::SystemChat {
            content: Tag::String(message.to_string()),
            overlay: false,
        });
    }

    fn broadcast_colored(&mut self, message: &str, color: &str) {
        self.broadcast_packet(&Clientbound::SystemChat {
            content: Tag::text_component(message, Some(color)),
            overlay: false,
        });
    }

    fn process_kicks(&mut self) {
        while !self.kick_queue.is_empty() {
            let queue = std::mem::take(&mut self.kick_queue);
            for (conn, reason) in queue {
                if let Some(player) = self.players.get(&conn) {
                    let packet = Clientbound::Disconnect { reason: Tag::String(reason.clone()) }.encode();
                    let _ = player.tx.try_send(packet);
                }
                self.remove_player(conn, &reason, true);
            }
        }
    }

    fn finish_shutdown(&mut self) {
        let disconnect = Clientbound::Disconnect { reason: Tag::String("Server closed".into()) }.encode();
        let conns: Vec<u64> = self.players.keys().copied().collect();
        for conn in &conns {
            if let Some(player) = self.players.get(conn) {
                let _ = player.tx.try_send(disconnect.clone());
            }
        }
        let saved = self.save_world();
        for conn in conns {
            self.remove_player(conn, "server stop", false);
        }
        let s = self.metrics.snapshot();
        info!(
            "final metrics: ticks={} tps={:.2} mspt_avg={:.2} mspt_p95={:.2} logins={} disconnects={} packets_in={} packets_out={} chunks_sent={} block_changes={} chat_messages={} commands={} saves={} (last save: {} chunks)",
            s.total_ticks, s.tps, s.mspt_avg, s.mspt_p95, s.logins_total, s.disconnects_total,
            s.packets_in, s.packets_out, s.chunks_sent, s.block_changes, s.chat_messages,
            s.commands_executed, s.saves, saved
        );
    }

    // -----------------------------------------------------------------------
    // Join / leave
    // -----------------------------------------------------------------------

    fn player_attributes(&self) -> Vec<(i32, f64)> {
        let ids = &self.world.ids;
        vec![
            (ids.attr_max_health, 20.0),
            (ids.attr_block_interaction_range, 4.5),
            (ids.attr_movement_speed, 0.1),
            (ids.attr_entity_interaction_range, 3.0),
        ]
    }

    fn abilities_flags(gamemode: u8, flying: bool) -> u8 {
        let mut flags = 0u8;
        if gamemode == 1 || gamemode == 3 {
            flags |= 0x01 | 0x04; // invulnerable + may fly
        }
        if gamemode == 1 {
            flags |= 0x08; // creative (instabuild)
        }
        if flying {
            flags |= 0x02;
        }
        flags
    }

    /// True when the named boolean game rule is enabled (unknown rules default
    /// to true).
    fn rule(&self, name: &str) -> bool {
        self.game_rules.get(name).copied().unwrap_or(true)
    }

    /// Weather packets that synchronise a joining client with the current state.
    fn weather_packets(&self) -> Vec<Clientbound> {
        let mut packets = Vec::new();
        if self.weather != 0 {
            packets.push(Clientbound::GameEvent { event: 2, value: 0.0 });
        }
        packets.push(Clientbound::GameEvent { event: 7, value: if self.weather >= 1 { 1.0 } else { 0.0 } });
        packets.push(Clientbound::GameEvent { event: 8, value: if self.weather == 2 { 1.0 } else { 0.0 } });
        packets
    }

    /// Sets the weather state and broadcasts the change to every player.
    fn set_weather(&mut self, state: u8, ticks: u64) {
        self.weather = state;
        self.weather_timer = if state == 0 { 0 } else { ticks };
        let packets = match state {
            0 => vec![
                Clientbound::GameEvent { event: 1, value: 0.0 },
                Clientbound::GameEvent { event: 7, value: 0.0 },
                Clientbound::GameEvent { event: 8, value: 0.0 },
            ],
            1 => vec![
                Clientbound::GameEvent { event: 2, value: 0.0 },
                Clientbound::GameEvent { event: 7, value: 1.0 },
                Clientbound::GameEvent { event: 8, value: 0.0 },
            ],
            _ => vec![
                Clientbound::GameEvent { event: 2, value: 0.0 },
                Clientbound::GameEvent { event: 7, value: 1.0 },
                Clientbound::GameEvent { event: 8, value: 1.0 },
            ],
        };
        for packet in packets {
            self.broadcast_packet(&packet);
        }
    }

    /// Marks the chunk of a changed block for a light update.
    fn mark_light_dirty(&mut self, x: i32, z: i32) {
        self.pending_light.insert((x >> 4, z >> 4));
    }

    /// Recomputes light for chunks touched by block changes and sends
    /// `light_update` packets to the players who see those chunks.
    fn flush_light_updates(&mut self) {
        if self.pending_light.is_empty() {
            return;
        }
        let pending: Vec<(i32, i32)> = self.pending_light.drain().collect();
        let mut changed: HashSet<(i32, i32)> = HashSet::new();
        for (cx, cz) in pending {
            for key in self.world.relight_area(cx, cz) {
                changed.insert(key);
            }
        }
        let mut changed: Vec<(i32, i32)> = changed.into_iter().collect();
        changed.sort_unstable();
        for (cx, cz) in changed {
            let Some(data) = self.world.chunk_light_data(cx, cz) else { continue };
            let conns: Vec<u64> = self
                .players
                .iter()
                .filter(|(_, p)| p.sent_chunks.contains(&(cx, cz)))
                .map(|(c, _)| *c)
                .collect();
            if conns.is_empty() {
                continue;
            }
            let packet = Clientbound::LightUpdate { x: cx, z: cz, data: bytes::Bytes::from(data) };
            for conn in conns {
                self.queue_packet(conn, &packet);
            }
        }
    }

    /// Writes the runtime access lists to `<world>/access.json`.
    fn persist_access(&self) {
        let result = {
            let access = self.shared.access();
            access.save(&self.world_dir)
        };
        if let Err(e) = result {
            warn!("saving access lists failed: {}", e);
        }
    }

    fn time_packet(&self) -> Clientbound {
        let age = self.world.time;
        let day_time = age.rem_euclid(24000);
        Clientbound::SetTime {
            world_age: age,
            clocks: vec![
                WorldClock { id: 0, time: day_time, fraction: 0.0, rate: 1.0 },
                WorldClock { id: 1, time: day_time, fraction: 0.0, rate: 1.0 },
            ],
        }
    }

    fn handle_join(&mut self, req: JoinRequest) {
        self.metrics.connections_total += 1;
        let JoinRequest { conn, profile, outbound, reply } = req;
        if self.players.values().any(|p| p.uuid == profile.uuid || p.name.eq_ignore_ascii_case(&profile.name)) {
            let _ = reply.send(Err(Tag::String("You are already connected to this server.".into())));
            return;
        }
        let entity_id = self.next_entity_id;
        self.next_entity_id = if self.next_entity_id == i32::MAX { 1 } else { self.next_entity_id + 1 };
        let mut player = Player {
            entity_id,
            uuid: profile.uuid,
            name: profile.name.clone(),
            properties: profile.properties.clone(),
            tx: outbound,
            x: self.spawn.0 as f64 + 0.5,
            y: self.spawn.1 as f64,
            z: self.spawn.2 as f64 + 0.5,
            yaw: 0.0,
            pitch: 0.0,
            on_ground: true,
            gamemode: self.config.gamemode_id(),
            flying: false,
            inventory: vec![ItemStack::EMPTY; 46],
            held: 0,
            health: 20.0,
            food: 20,
            saturation: 5.0,
            exp_bar: 0.0,
            exp_level: 0,
            exp_total: 0,
            teleport_id: 0,
            pending_keepalive: None,
            sent_chunks: HashSet::new(),
            chunk_queue: VecDeque::new(),
            chunks_per_tick: 7.0,
            unacked_batches: 0,
            last_batch_tick: 0,
            known_mobs: HashSet::new(),
            center: (0, 0),
            latency: 0,
            fall_distance: 0.0,
            dead: false,
        };
        self.load_player_data(&mut player);
        if !player.x.is_finite() || !player.y.is_finite() || !player.z.is_finite() {
            player.x = self.spawn.0 as f64 + 0.5;
            player.y = self.spawn.1 as f64;
            player.z = self.spawn.2 as f64 + 0.5;
        }
        let (cx, cz) = ((player.x.floor() as i32) >> 4, (player.z.floor() as i32) >> 4);
        player.center = (cx, cz);

        let seed = self.world.seed;
        let ids = self.world.ids.clone();
        self.players.insert(conn, player);
        self.shared.online.store(self.players.len(), Ordering::Relaxed);
        self.metrics.logins_total += 1;
        self.metrics.online = self.players.len();
        let _ = reply.send(Ok(entity_id));
        info!("{} joined the game (entity {}, uuid {})", profile.name, entity_id, profile.uuid);

        let (gamemode, health, x, y, z, yaw, pitch, held, inventory) = {
            let p = self.players.get(&conn).expect("just inserted");
            (p.gamemode, p.health, p.x, p.y, p.z, p.yaw, p.pitch, p.held, p.inventory.clone())
        };

        // Play login.
        let login = PlayLogin {
            entity_id,
            hardcore: false,
            dimension_names: vec![
                "minecraft:overworld".into(),
                "minecraft:the_end".into(),
                "minecraft:the_nether".into(),
            ],
            max_players: self.config.max_players as i32,
            view_distance: self.config.view_distance,
            simulation_distance: self.config.simulation_distance,
            reduced_debug_info: false,
            enable_respawn_screen: true,
            do_limited_crafting: false,
            dimension_type: 0,
            dimension_name: "minecraft:overworld".into(),
            hashed_seed: seed,
            game_mode: gamemode,
            previous_game_mode: 0,
            is_debug: false,
            is_flat: self.world.is_flat(),
            death_location: None,
            portal_cooldown: 0,
            sea_level: -63,
            online_mode: self.config.online_mode,
            enforces_secure_chat: false,
        };
        self.queue_packet(conn, &Clientbound::Login(Box::new(login)));
        self.queue_packet(conn, &Clientbound::ChangeDifficulty { difficulty: self.difficulty, locked: false });
        self.queue_packet(
            conn,
            &Clientbound::PlayerAbilities {
                flags: Self::abilities_flags(gamemode, false),
                flying_speed: 0.05,
                fov: 0.1,
            },
        );
        self.queue_packet(conn, &Clientbound::SetHeldSlot { slot: held as i32 });
        self.queue_packet(
            conn,
            &Clientbound::Raw {
                id: ids::play_clientbound::UPDATE_RECIPES,
                payload: bytes::Bytes::from_static(data::update_recipes_payload()),
            },
        );
        self.queue_packet(conn, &Clientbound::EntityEvent { entity_id, status: 24 });
        self.queue_packet(
            conn,
            &Clientbound::Raw {
                id: ids::play_clientbound::COMMANDS,
                payload: bytes::Bytes::from(self.commands_payload.clone()),
            },
        );
        self.queue_packet(
            conn,
            &Clientbound::Raw {
                id: ids::play_clientbound::RECIPE_BOOK_SETTINGS,
                payload: bytes::Bytes::from_static(data::recipe_book_settings_payload()),
            },
        );
        self.queue_packet(
            conn,
            &Clientbound::Raw {
                id: ids::play_clientbound::RECIPE_BOOK_ADD,
                payload: bytes::Bytes::from_static(data::recipe_book_add_payload()),
            },
        );
        self.next_teleport_id = self.next_teleport_id.wrapping_add(1);
        let teleport_id = self.next_teleport_id;
        if let Some(p) = self.players.get_mut(&conn) {
            p.teleport_id = teleport_id;
        }
        self.queue_packet(
            conn,
            &Clientbound::PlayerPosition { teleport_id, x, y, z, vx: 0.0, vy: 0.0, vz: 0.0, yaw, pitch, flags: 0 },
        );
        self.queue_packet(
            conn,
            &Clientbound::ServerData { motd: Tag::String(self.config.motd.clone()), icon_png: None },
        );
        let info_entries: Vec<PlayerInfoEntry> = self
            .players
            .values()
            .map(|p| PlayerInfoEntry::add(p.uuid, &p.name, p.properties.clone(), p.gamemode as i32, p.latency))
            .collect();
        self.queue_packet(conn, &Clientbound::PlayerInfoUpdate { entries: info_entries });
        self.queue_packet(
            conn,
            &Clientbound::InitializeBorder {
                center_x: 0.0,
                center_z: 0.0,
                old_diameter: 59_999_968.0,
                new_diameter: 59_999_968.0,
                lerp_time_ms: 0,
                portal_boundary: 29_999_984,
                warning_blocks: 5,
                warning_time: 300,
            },
        );
        self.queue_packet(conn, &self.time_packet());
        for packet in self.weather_packets() {
            self.queue_packet(conn, &packet);
        }
        self.queue_packet(
            conn,
            &Clientbound::SetDefaultSpawnPosition {
                dimension: "minecraft:overworld".into(),
                x: self.spawn.0,
                y: self.spawn.1,
                z: self.spawn.2,
                yaw: 0.0,
                pitch: 0.0,
            },
        );
        self.queue_packet(conn, &Clientbound::GameEvent { event: 13, value: 0.0 });
        self.queue_packet(conn, &Clientbound::SetTickingState { tick_rate: 20.0, frozen: false });
        self.queue_packet(conn, &Clientbound::SetTickingStep { step: 0 });
        self.queue_packet(conn, &Clientbound::PostEffects { effects: Vec::new() });
        self.queue_packet(
            conn,
            &Clientbound::ContainerSetContent { window_id: 0, state_id: self.container_state, items: inventory, carried: ItemStack::EMPTY },
        );
        self.queue_packet(
            conn,
            &Clientbound::SetEntityData { entity_id, metadata: vec![MetadataEntry::health(health)] },
        );
        self.queue_packet(conn, &Clientbound::UpdateAttributes { entity_id, attributes: self.player_attributes() });
        self.send_to(conn, data::update_advancements_packet().to_vec());
        let (food, saturation, exp_bar, exp_level, exp_total) = {
            let p = self.players.get(&conn).expect("player exists");
            (p.food, p.saturation, p.exp_bar, p.exp_level, p.exp_total)
        };
        self.queue_packet(conn, &Clientbound::SetHealth { health, food, saturation });
        self.queue_packet(conn, &Clientbound::SetExperience { experience_bar: exp_bar, level: exp_level, total_experience: exp_total });

        // Existing players' entities for the new player.
        let others: Vec<u64> = self.players.keys().copied().filter(|c| *c != conn).collect();
        for other in &others {
            let Some(p) = self.players.get(other) else { continue };
            let (uuid, eid, ox, oy, oz, oyaw, opitch, ohealth) = (p.uuid, p.entity_id, p.x, p.y, p.z, p.yaw, p.pitch, p.health);
            self.queue_packet(conn, &Clientbound::BundleDelimiter);
            self.queue_packet(
                conn,
                &Clientbound::AddEntity {
                    entity_id: eid,
                    uuid,
                    entity_type: ids.player_entity_type,
                    x: ox,
                    y: oy,
                    z: oz,
                    velocity: [0.0; 3],
                    yaw: oyaw,
                    pitch: opitch,
                    head_yaw: oyaw,
                    data: 0,
                },
            );
            self.queue_packet(conn, &Clientbound::SetEntityData { entity_id: eid, metadata: vec![MetadataEntry::health(ohealth)] });
            self.queue_packet(conn, &Clientbound::UpdateAttributes { entity_id: eid, attributes: self.player_attributes() });
            self.queue_packet(conn, &Clientbound::BundleDelimiter);
        }

        // Chunks around the player.
        self.send_view_chunks(conn, cx, cz, Some((cx, cz)));

        // Passive mobs already in the world (within entity view range).
        let (jx, jz) = self.players.get(&conn).map(|p| (p.x, p.z)).unwrap_or((0.0, 0.0));
        let mob_ids: Vec<i32> = self.mobs.keys().copied().collect();
        let mut joined_mobs: Vec<i32> = Vec::new();
        for eid in mob_ids {
            let packets = self.mobs.get(&eid).and_then(|mob| {
                if (mob.x - jx).powi(2) + (mob.z - jz).powi(2) <= 128.0 * 128.0 {
                    Some(self.mob_spawn_packets(mob))
                } else {
                    None
                }
            });
            if let Some(packets) = packets {
                for packet in packets {
                    self.queue_packet(conn, &packet);
                }
                joined_mobs.push(eid);
            }
        }
        if let Some(p) = self.players.get_mut(&conn) {
            p.known_mobs.extend(joined_mobs);
        }

        // Tell existing players about the new player.
        if !others.is_empty() {
            let info = Clientbound::PlayerInfoUpdate {
                entries: vec![PlayerInfoEntry::add(profile.uuid, &profile.name, profile.properties.clone(), gamemode as i32, 0)],
            };
            let add = Clientbound::AddEntity {
                entity_id,
                uuid: profile.uuid,
                entity_type: ids.player_entity_type,
                x,
                y,
                z,
                velocity: [0.0; 3],
                yaw,
                pitch,
                head_yaw: yaw,
                data: 0,
            };
            let data = Clientbound::SetEntityData { entity_id, metadata: vec![MetadataEntry::health(health)] };
            let attributes = self.player_attributes();
            for other in others.clone() {
                self.queue_packet(other, &info);
                self.queue_packet(other, &Clientbound::BundleDelimiter);
                self.queue_packet(other, &add);
                self.queue_packet(other, &data);
                self.queue_packet(other, &Clientbound::UpdateAttributes { entity_id, attributes: attributes.clone() });
                self.queue_packet(other, &Clientbound::BundleDelimiter);
            }
        }
        self.broadcast_colored(&format!("{} joined the game", profile.name), "yellow");
    }

    fn remove_player(&mut self, conn: u64, reason: &str, announce: bool) {
        if !self.players.contains_key(&conn) {
            return;
        }
        // Put items from an open crafting grid or cursor back before saving.
        if self.menus.contains_key(&conn) {
            self.return_menu_items(conn);
        }
        let Some(player) = self.players.remove(&conn) else { return };
        self.shared.online.store(self.players.len(), Ordering::Relaxed);
        self.metrics.online = self.players.len();
        self.metrics.disconnects_total += 1;
        self.save_player(&player);
        if announce {
            self.broadcast_packet(&Clientbound::PlayerInfoRemove { uuids: vec![player.uuid] });
            self.broadcast_packet(&Clientbound::RemoveEntities { entity_ids: vec![player.entity_id] });
            self.broadcast_colored(&format!("{} left the game", player.name), "yellow");
        }
        debug!("{} disconnected ({})", player.name, reason);
    }

    // -----------------------------------------------------------------------
    // Play packets
    // -----------------------------------------------------------------------

    fn handle_packet(&mut self, conn: u64, data: Vec<u8>) {
        if !self.players.contains_key(&conn) {
            return;
        }
        let mut r = Reader::new(&data);
        let Ok(id) = r.read_varint() else { return };
        let body = r.read_remaining();
        self.metrics.packets_in += 1;
        let decoded = match play::decode_serverbound(id, &mut Reader::new(&body)) {
            Ok(packet) => packet,
            Err(e) => {
                debug!("connection {} sent invalid packet {}: {}", conn, id, e);
                return;
            }
        };
        use play::Serverbound as S;
        match decoded {
            S::AcceptTeleportation { teleport_id, .. } => {
                if let Some(p) = self.players.get_mut(&conn) {
                    if p.teleport_id == teleport_id {
                        p.teleport_id = 0;
                    }
                }
            }
            S::Chat { message } => {
                let Some(name) = self.players.get(&conn).map(|p| p.name.clone()) else { return };
                self.metrics.chat_messages += 1;
                let line = format!("<{}> {}", name, message);
                debug!("chat: {}", line);
                let pkt = Clientbound::SystemChat {
                    content: Tag::String(line),
                    overlay: false,
                };
                self.broadcast_packet(&pkt);
            }
            S::ChatCommand { command } | S::ChatCommandSigned { command } => {
                self.handle_command(conn, &command);
            }
            S::KeepAlive { id } => {
                if let Some(p) = self.players.get_mut(&conn) {
                    if let Some((pending, _)) = p.pending_keepalive {
                        if pending == id {
                            p.pending_keepalive = None;
                        }
                    }
                }
            }
            S::PingRequest { id } => {
                self.queue_packet(conn, &Clientbound::Pong { id });
            }
            S::SetCarriedItem { slot } => {
                if (0..=8).contains(&slot) {
                    if let Some(p) = self.players.get_mut(&conn) {
                        p.held = slot;
                    }
                }
            }
            S::Attack { target } => self.handle_attack(conn, target),
            S::ClientCommand { action } => {
                if action == 0 {
                    self.respawn_player(conn);
                }
            }
            S::MovePlayerPos { x, y, z, flags } => self.handle_move(conn, Some((x, y, z)), None, Some(flags)),
            S::MovePlayerPosRot { x, y, z, yaw, pitch, flags } => {
                self.handle_move(conn, Some((x, y, z)), Some((yaw, pitch)), Some(flags))
            }
            S::MovePlayerRot { yaw, pitch, flags } => self.handle_move(conn, None, Some((yaw, pitch)), Some(flags)),
            S::MovePlayerStatusOnly { flags } => self.handle_move(conn, None, None, Some(flags)),
            S::PlayerAction { status, x, y, z, sequence, .. } => match status {
                0 | 2 => self.handle_break(conn, x, y, z, sequence),
                1 => {
                    self.queue_packet(conn, &Clientbound::BlockChangedAck { sequence });
                }
                3 | 4 => {
                    let mut dropped = ItemStack::EMPTY;
                    let mut drop_pos = (0.0, 0.0, 0.0);
                    let mut drop_yaw = 0.0f32;
                    if let Some(p) = self.players.get_mut(&conn) {
                        let slot = 36 + p.held.clamp(0, 8) as usize;
                        drop_pos = (p.x, p.y + 1.3, p.z);
                        drop_yaw = p.yaw;
                        if status == 3 {
                            if p.inventory[slot].count > 0 {
                                dropped = ItemStack::new(p.inventory[slot].item_id, 1);
                                p.inventory[slot].count -= 1;
                                if p.inventory[slot].count <= 0 {
                                    p.inventory[slot] = ItemStack::EMPTY;
                                }
                            }
                        } else {
                            dropped = std::mem::replace(&mut p.inventory[slot], ItemStack::EMPTY);
                        }
                    }
                    let slot = self.players.get(&conn).map(|p| 36 + p.held.clamp(0, 8) as usize).unwrap_or(36);
                    self.sync_slot(conn, slot);
                    if !dropped.is_empty() {
                        // Drop the item in front of the player (opposite of look yaw).
                        let yaw = (drop_yaw as f64).to_radians();
                        let vx = -yaw.sin() * 0.3;
                        let vz = yaw.cos() * 0.3;
                        self.spawn_item(dropped, drop_pos.0, drop_pos.1, drop_pos.2, vx, 0.2, vz);
                    }
                }
                6 => {
                    if let Some(p) = self.players.get_mut(&conn) {
                        let slot = 36 + p.held.clamp(0, 8) as usize;
                        p.inventory.swap(slot, 45);
                    }
                    let slot = self.players.get(&conn).map(|p| 36 + p.held.clamp(0, 8) as usize).unwrap_or(36);
                    self.sync_slot(conn, slot);
                    self.sync_slot(conn, 45);
                }
                _ => {}
            },
            S::UseItemOn { x, y, z, face, inside_block, sequence, .. } => {
                self.handle_use_item_on(conn, x, y, z, face, inside_block, sequence);
            }
            S::ContainerClick { window_id, slot, button, mode, .. } => {
                self.handle_container_click(conn, window_id, slot, button, mode);
            }
            S::ContainerClose { window_id } => self.handle_container_close(conn, window_id),
            S::ContainerButtonClick { .. } => {}
            S::ChunkBatchReceived { chunks_per_tick } => {
                if let Some(p) = self.players.get_mut(&conn) {
                    let rate = if chunks_per_tick.is_finite() && chunks_per_tick > 0.0 { chunks_per_tick } else { 7.0 };
                    p.chunks_per_tick = rate.clamp(1.0, 64.0);
                    p.unacked_batches = p.unacked_batches.saturating_sub(1);
                }
            }
            S::SetCreativeModeSlot { slot, item } => self.handle_creative_slot(conn, slot, item),
            S::PlaceRecipe { .. } => {
                // Recipe auto-fill is not implemented; resync the menu to
                // undo the client-side preview.
                if self.menus.contains_key(&conn) {
                    self.sync_menu(conn);
                }
            }
            S::CommandSuggestion { transaction_id, text } => {
                let names: Vec<String> = self.players.values().map(|p| p.name.clone()).collect();
                let (start, length, found) = commands::suggestions(&text, &names);
                let matches = found.into_iter().map(|m| (m, None)).collect();
                self.queue_packet(
                    conn,
                    &Clientbound::CommandSuggestions { transaction_id, start, length, matches },
                );
            }
            _ => {}
        }
    }

    fn handle_move(&mut self, conn: u64, pos: Option<(f64, f64, f64)>, rot: Option<(f32, f32)>, flags: Option<u8>) {
        if self.players.get(&conn).map(|p| p.dead).unwrap_or(true) {
            return;
        }
        let Some((cur_x, cur_y, cur_z, cur_yaw, cur_pitch, entity_id)) =
            self.players.get(&conn).map(|p| (p.x, p.y, p.z, p.yaw, p.pitch, p.entity_id))
        else {
            return;
        };
        let mut x = cur_x;
        let mut y = cur_y;
        let mut z = cur_z;
        let mut yaw = cur_yaw;
        let mut pitch = cur_pitch;
        if let Some((nx, ny, nz)) = pos {
            if !nx.is_finite() || !ny.is_finite() || !nz.is_finite() {
                self.kick_queue.push((conn, "Invalid move".into()));
                return;
            }
            let nx = nx.clamp(-3.0e7, 3.0e7);
            let ny = ny.clamp(-2.0e7, 2.0e7);
            let nz = nz.clamp(-3.0e7, 3.0e7);
            let dx = nx - cur_x;
            let dy = ny - cur_y;
            let dz = nz - cur_z;
            // Vanilla allows about 100 squared blocks between server-side moves
            // (10 blocks) for a single packet; larger jumps are sent back.
            if dx * dx + dy * dy + dz * dz > 100.0 {
                // Moved too quickly: send the player back to the server position.
                self.next_teleport_id = self.next_teleport_id.wrapping_add(1);
                let tid = self.next_teleport_id;
                if let Some(p) = self.players.get_mut(&conn) {
                    p.teleport_id = tid;
                    p.x = cur_x;
                    p.y = cur_y;
                    p.z = cur_z;
                }
                self.queue_packet(
                    conn,
                    &Clientbound::PlayerPosition {
                        teleport_id: tid,
                        x: cur_x,
                        y: cur_y,
                        z: cur_z,
                        vx: 0.0,
                        vy: 0.0,
                        vz: 0.0,
                        yaw: cur_yaw,
                        pitch: cur_pitch,
                        flags: 0,
                    },
                );
                return;
            }
            x = nx;
            y = ny;
            z = nz;
        }
        if let Some((nyaw, npitch)) = rot {
            if !nyaw.is_finite() || !npitch.is_finite() {
                self.kick_queue.push((conn, "Invalid move".into()));
                return;
            }
            yaw = nyaw.rem_euclid(360.0);
            pitch = npitch.clamp(-90.0, 90.0);
        }
        let on_ground = flags.map(|f| f & 0x01 != 0).unwrap_or(true);
        let (cx, cz) = ((x.floor() as i32) >> 4, (z.floor() as i32) >> 4);
        let mut landing_damage = 0.0f32;
        let old_center = match self.players.get_mut(&conn) {
            Some(p) => {
                if p.gamemode == 0 || p.gamemode == 2 {
                    let down = cur_y - y;
                    if down > 0.0 {
                        p.fall_distance += down as f32;
                    }
                    if on_ground {
                        if p.fall_distance > 3.0 {
                            landing_damage = p.fall_distance - 3.0;
                        }
                        p.fall_distance = 0.0;
                    }
                }
                p.x = x;
                p.y = y;
                p.z = z;
                p.yaw = yaw;
                p.pitch = pitch;
                p.on_ground = on_ground;
                p.center
            }
            None => return,
        };
        if landing_damage > 0.0 {
            self.damage_player(conn, landing_damage, "fell from a high place", false);
        }
        // Broadcast real movement (position or rotation change) to players
        // within 64 blocks. Vanilla clients resend the same position every 20
        // ticks when idle; those packets are not re-broadcast.
        let moved = (x - cur_x).abs() > 1e-6 || (y - cur_y).abs() > 1e-6 || (z - cur_z).abs() > 1e-6;
        let rotated = (yaw - cur_yaw).abs() > 1e-3 || (pitch - cur_pitch).abs() > 1e-3;
        if moved || rotated {
            let nearby: Vec<u64> = self
                .players
                .iter()
                .filter(|(c, p)| {
                    **c != conn && (p.x - x).powi(2) + (p.y - y).powi(2) + (p.z - z).powi(2) <= 64.0 * 64.0
                })
                .map(|(c, _)| *c)
                .collect();
            let packet = Clientbound::TeleportEntity { entity_id, x, y, z, yaw, pitch, on_ground };
            for other in nearby {
                self.queue_packet(other, &packet);
            }
        }
        if (cx, cz) != old_center {
            self.send_view_chunks(conn, cx, cz, Some((cx, cz)));
        }
        self.check_menu_distance(conn);
    }

    /// Sends the chunk center and all view chunks not yet sent to the player.
    fn send_view_chunks(&mut self, conn: u64, cx: i32, cz: i32, center: Option<(i32, i32)>) {
        let radius = self.config.view_distance;
        let Some(sent) = self.players.get(&conn).map(|p| p.sent_chunks.clone()) else { return };
        let mut needed: Vec<(i32, i32)> = Vec::new();
        for dz in -radius..=radius {
            for dx in -radius..=radius {
                let key = (cx + dx, cz + dz);
                if !sent.contains(&key) {
                    needed.push(key);
                }
            }
        }
        needed.sort_unstable();
        let mut to_generate: Vec<(i32, i32)> = Vec::new();
        for &(x, z) in &needed {
            if !self.world.load_chunk(&self.region_dir, &self.legacy_dir, x, z)
                && !self.world.is_chunk_loaded(x, z)
            {
                to_generate.push((x, z));
            }
        }
        if !to_generate.is_empty() {
            // Vanilla terrain generation is CPU-heavy: generate the missing view
            // chunks in parallel (the generator is deterministic and read-only).
            let world = &self.world;
            let generated: Vec<((i32, i32), _)> = if to_generate.len() > 1 {
                std::thread::scope(|scope| {
                    let handles: Vec<_> = to_generate
                        .iter()
                        .map(|&(x, z)| scope.spawn(move || ((x, z), world.generated_chunk(x, z))))
                        .collect();
                    handles
                        .into_iter()
                        .map(|h| h.join().expect("view chunk generator thread"))
                        .collect()
                })
            } else {
                to_generate
                    .iter()
                    .map(|&(x, z)| ((x, z), world.generated_chunk(x, z)))
                    .collect()
            };
            // Keep freshly generated view chunks in memory (clean) so block and
            // mob queries do not regenerate the whole chunk.
            for (key, chunk) in generated {
                if !self.world.chunks.contains_key(&key) {
                    self.world.chunks.insert(key, chunk);
                }
            }
        }
        // Light all newly loaded or generated chunks (and spread light across
        // their borders) before the chunk packets are encoded.
        self.world.ensure_light_loaded();
        for &(x, z) in &needed {
            self.load_chunk_block_entities(x, z);
        }
        if let Some((x, z)) = center {
            self.queue_packet(conn, &Clientbound::SetCenterChunk { x, z });
        }
        // Chunks that left the view are forgotten; chunks still queued for
        // sending are dropped from the queue with them. Needed chunks join
        // the send queue and are sent by `tick_chunk_sending` in batches.
        let mut forgotten: Vec<(i32, i32)> = Vec::new();
        if let Some(p) = self.players.get_mut(&conn) {
            p.center = (cx, cz);
            p.sent_chunks.retain(|&(x, z)| {
                let inside = (x - cx).abs() <= radius && (z - cz).abs() <= radius;
                if !inside {
                    forgotten.push((x, z));
                }
                inside
            });
            let sent = &p.sent_chunks;
            p.chunk_queue.retain(|key| sent.contains(key));
            for &key in &needed {
                p.sent_chunks.insert(key);
                p.chunk_queue.push_back(key);
            }
        }
        for (x, z) in forgotten {
            self.queue_packet(conn, &Clientbound::ForgetLevelChunk { x, z });
        }
    }

    /// Returns the encoded chunk packet for a chunk, reusing the cached bytes
    /// while neither the chunks blocks/light nor its block entities changed.
    fn cached_chunk_packet(&mut self, cx: i32, cz: i32) -> Vec<u8> {
        let world_version = self.world.chunk_version(cx, cz);
        let be_version = self.chunk_be_versions.get(&(cx, cz)).copied().unwrap_or(0);
        if let Some(cached) = self.chunk_cache.get(&(cx, cz)) {
            if cached.world_version == world_version && cached.be_version == be_version {
                return cached.bytes.clone();
            }
        }
        let blocks = self.chunk_block_entities(cx, cz);
        let bytes = self.world.chunk_packet_with_blocks(cx, cz, &blocks);
        if self.chunk_cache.len() >= 1024 {
            self.chunk_cache.clear();
        }
        self.chunk_cache.insert((cx, cz), CachedChunkPacket { bytes: bytes.clone(), world_version, be_version });
        bytes
    }

    /// Marks the cached chunk packets of a chunk as stale after a block
    /// entity change (items, furnace timers).
    fn bump_chunk_be_version(&mut self, x: i32, z: i32) {
        let key = (x >> 4, z >> 4);
        self.chunk_be_clock = self.chunk_be_clock.wrapping_add(1);
        self.chunk_be_versions.insert(key, self.chunk_be_clock);
        self.chunk_cache.remove(&key);
    }

    /// Chunk batch flow control: sends queued view chunks in `chunk_batch_start`
    /// / `chunk_batch_finished` batches, at most `chunks_per_tick` per batch
    /// (from the client's `chunk_batch_received`, 7 by default). At most 4
    /// batches stay unacknowledged; a client that never acknowledges batches
    /// still receives chunks after a timeout so it cannot stall forever.
    fn tick_chunk_sending(&mut self) {
        const MAX_UNACKED_BATCHES: u32 = 4;
        const BATCH_TIMEOUT_TICKS: u64 = 40;
        let conns: Vec<u64> = self.players.keys().copied().collect();
        for conn in conns {
            let (allowed, limit) = match self.players.get(&conn) {
                Some(p) if !p.chunk_queue.is_empty() => {
                    let allowed = p.unacked_batches < MAX_UNACKED_BATCHES
                        || self.tick_count.saturating_sub(p.last_batch_tick) >= BATCH_TIMEOUT_TICKS;
                    let rate = if p.chunks_per_tick.is_finite() && p.chunks_per_tick > 0.0 {
                        p.chunks_per_tick as f64
                    } else {
                        7.0
                    };
                    let limit = (rate.floor() as i64).clamp(1, 64) as usize;
                    (allowed, limit)
                }
                _ => continue,
            };
            if !allowed {
                continue;
            }
            let mut batch: Vec<(i32, i32)> = Vec::new();
            if let Some(p) = self.players.get_mut(&conn) {
                while batch.len() < limit {
                    let Some(key) = p.chunk_queue.pop_front() else { break };
                    if p.sent_chunks.contains(&key) {
                        batch.push(key);
                    }
                }
            }
            if batch.is_empty() {
                continue;
            }
            self.queue_packet(conn, &Clientbound::ChunkBatchStart);
            for &(x, z) in &batch {
                let packet = self.cached_chunk_packet(x, z);
                self.send_to(conn, packet);
                self.metrics.chunks_sent += 1;
            }
            self.queue_packet(conn, &Clientbound::ChunkBatchFinished { batch_size: batch.len() as i32 });
            if let Some(p) = self.players.get_mut(&conn) {
                p.unacked_batches = p.unacked_batches.saturating_add(1);
                p.last_batch_tick = self.tick_count;
            }
            // Bring saved mobs and item entities of the new chunks back to
            // life once their chunk packets are on the wire.
            for &(x, z) in &batch {
                self.load_chunk_entities(x, z);
            }
        }
    }

    fn sync_slot(&mut self, conn: u64, slot: usize) {
        // While a chest, furnace or crafting table is open, the client only
        // listens to its window (id 1): resync that menu instead of window 0.
        if self.menus.get(&conn).map(|m| m.window_id != 0).unwrap_or(false) {
            self.sync_menu(conn);
            return;
        }
        self.container_state = self.container_state.wrapping_add(1);
        let Some(item) = self.players.get(&conn).and_then(|p| p.inventory.get(slot).copied()) else { return };
        self.queue_packet(
            conn,
            &Clientbound::ContainerSetSlot { window_id: 0, state_id: self.container_state, slot: slot as i16, item },
        );
    }

    fn sync_inventory(&mut self, conn: u64) {
        if self.menus.get(&conn).map(|m| m.window_id != 0).unwrap_or(false) {
            self.sync_menu(conn);
            return;
        }
        self.container_state = self.container_state.wrapping_add(1);
        let Some(items) = self.players.get(&conn).map(|p| p.inventory.clone()) else { return };
        self.queue_packet(
            conn,
            &Clientbound::ContainerSetContent { window_id: 0, state_id: self.container_state, items, carried: ItemStack::EMPTY },
        );
    }

    // -----------------------------------------------------------------------
    // Block simulation: gravity, water flow and plant support
    // -----------------------------------------------------------------------

    /// Schedules a delayed check when the block at this position can react.
    fn schedule_check(&mut self, x: i32, y: i32, z: i32, delay: u64) {
        if !(MIN_Y..=MAX_Y).contains(&y) || !self.block_reactive(x, y, z) {
            return;
        }
        if self.delayed_set.insert((x, y, z)) {
            self.delayed_blocks.push(Reverse((self.tick_count + delay.max(1), x, y, z)));
        }
    }

    fn block_reactive(&self, x: i32, y: i32, z: i32) -> bool {
        let state = self.world.get_block(x, y, z);
        let Some(name) = data::block_name(state) else { return false };
        is_gravity_block(name) || name == "minecraft:water" || name == "minecraft:lava" || is_support_plant(name)
    }

    /// Schedules delayed checks for a changed block and its six neighbours.
    fn on_block_changed(&mut self, x: i32, y: i32, z: i32) {
        self.schedule_check(x, y, z, 2);
        for (dx, dy, dz) in [(1, 0, 0), (-1, 0, 0), (0, 1, 0), (0, -1, 0), (0, 0, 1), (0, 0, -1)] {
            self.schedule_check(x + dx, y + dy, z + dz, 2);
        }
        self.redstone_update_around(x, y, z);
    }

    /// Changes a block, broadcasts it and schedules neighbour checks.
    fn set_block_notify(&mut self, x: i32, y: i32, z: i32, state: u32) -> bool {
        let old = self.world.get_block(x, y, z);
        if !self.world.set_block(x, y, z, state) {
            return false;
        }
        self.metrics.block_changes += 1;
        self.broadcast_packet(&Clientbound::BlockUpdate { x, y, z, state: state as i32 });
        self.mark_light_dirty(x, z);
        self.on_block_changed(x, y, z);
        self.sync_block_entity(x, y, z, old);
        true
    }

    /// Buttons release, repeaters switch after their delay, primed TNT
    /// explodes and pressure plates follow the entities standing on them.
    fn tick_redstone_components(&mut self) {
        let now = self.tick_count;
        let due: Vec<(i32, i32, i32)> = self
            .pending_repeaters
            .iter()
            .filter(|(_, d)| **d <= now)
            .map(|(p, _)| *p)
            .collect();
        for (x, y, z) in due {
            self.pending_repeaters.remove(&(x, y, z));
            let state = self.world.get_block(x, y, z);
            if data::block_name(state) != Some("minecraft:repeater") {
                continue;
            }
            let input = self.repeater_input(x, y, z, state);
            let powered = prop_value(state, "powered") == Some("true");
            if input != powered {
                if let Some(new_state) = state_with_props(state, &[("powered", if input { "true" } else { "false" })]) {
                    self.set_block_notify(x, y, z, new_state);
                }
            }
        }
        let due: Vec<(i32, i32, i32)> = self
            .pending_button_off
            .iter()
            .filter(|(_, d)| **d <= now)
            .map(|(p, _)| *p)
            .collect();
        for (x, y, z) in due {
            self.pending_button_off.remove(&(x, y, z));
            let state = self.world.get_block(x, y, z);
            let Some(name) = data::block_name(state) else { continue };
            if !name.ends_with("_button") || prop_value(state, "powered") != Some("true") {
                continue;
            }
            if let Some(new_state) = state_with_props(state, &[("powered", "false")]) {
                self.set_block_notify(x, y, z, new_state);
            }
        }
        let due: Vec<(i32, i32, i32)> = self
            .primed_tnt
            .iter()
            .filter(|(_, d)| **d <= now)
            .map(|(p, _)| *p)
            .collect();
        for (x, y, z) in due {
            self.primed_tnt.remove(&(x, y, z));
            if data::block_name(self.world.get_block(x, y, z)) == Some("minecraft:tnt") {
                self.set_block_notify(x, y, z, self.world.ids.air);
                self.explode_at(x as f64 + 0.5, y as f64 + 0.5, z as f64 + 0.5, 4.0);
            }
        }
        self.tick_pressure_plates();
    }

    fn tick_pressure_plates(&mut self) {
        let mut entities: Vec<(f64, f64, f64)> = Vec::new();
        for p in self.players.values() {
            if !p.dead && p.gamemode != 3 {
                entities.push((p.x, p.y, p.z));
            }
        }
        for m in self.mobs.values() {
            entities.push((m.x, m.y, m.z));
        }
        if entities.is_empty() {
            return;
        }
        let mut candidates: HashSet<(i32, i32, i32)> = self.active_pressure_plates.clone();
        for &(ex, ey, ez) in &entities {
            let bx = ex.floor() as i32;
            let bz = ez.floor() as i32;
            let by = ey.floor() as i32;
            candidates.insert((bx, by - 1, bz));
            candidates.insert((bx, by, bz));
        }
        let mut updates: Vec<(i32, i32, i32, u32)> = Vec::new();
        let mut active: HashSet<(i32, i32, i32)> = HashSet::new();
        for (x, y, z) in candidates {
            let state = self.world.get_block(x, y, z);
            let Some(name) = data::block_name(state) else { continue };
            if !name.ends_with("_pressure_plate") {
                continue;
            }
            let on_plate = entities.iter().any(|&(ex, ey, ez)| {
                ex.floor() as i32 == x
                    && ez.floor() as i32 == z
                    && ey >= y as f64 - 0.05
                    && ey <= y as f64 + 1.05
            });
            let powered = prop_value(state, "powered") == Some("true");
            if on_plate || powered {
                active.insert((x, y, z));
            }
            if on_plate != powered {
                if let Some(new_state) = state_with_props(state, &[("powered", if on_plate { "true" } else { "false" })]) {
                    updates.push((x, y, z, new_state));
                }
            }
        }
        self.active_pressure_plates = active;
        for (x, y, z, state) in updates {
            self.set_block_notify(x, y, z, state);
        }
    }

    fn tick_scheduled(&mut self) {
        let mut processed = 0;
        while processed < 1024 {
            let Some(&Reverse((due, x, y, z))) = self.delayed_blocks.peek() else { break };
            if due > self.tick_count {
                break;
            }
            self.delayed_blocks.pop();
            self.delayed_set.remove(&(x, y, z));
            processed += 1;
            let state = self.world.get_block(x, y, z);
            let Some(name) = data::block_name(state) else { continue };
            if is_gravity_block(name) {
                self.tick_gravity(x, y, z, state);
            } else if name == "minecraft:water" {
                self.tick_water(x, y, z, state);
            } else if name == "minecraft:lava" {
                self.tick_lava(x, y, z, state);
            } else if is_support_plant(name) {
                let below = self.world.get_block(x, y - 1, z);
                if !is_plant_support(below) {
                    if let Some(drop) = block_drop(state) {
                        if self.world.set_block(x, y, z, self.world.ids.air) {
                            self.metrics.block_changes += 1;
                            self.broadcast_packet(&Clientbound::BlockUpdate { x, y, z, state: self.world.ids.air as i32 });
                            self.mark_light_dirty(x, z);
                            self.on_block_changed(x, y, z);
                            self.spawn_item(drop, x as f64 + 0.5, y as f64 + 0.25, z as f64 + 0.5, 0.0, 0.15, 0.0);
                        }
                    }
                }
            }
        }
    }

    /// Falling blocks (sand, gravel, concrete powder) drop one block every two
    /// ticks until they land. Vanilla uses a falling-block entity with smooth
    /// motion; Aether moves the block itself.
    fn tick_gravity(&mut self, x: i32, y: i32, z: i32, state: u32) {
        if y <= MIN_Y {
            return;
        }
        let below = self.world.get_block(x, y - 1, z);
        // Sand/gravel fall through air, water and plants (replacing them).
        if !Self::water_replaceable(below) && Self::water_level(below).is_none() {
            return;
        }
        if !self.world.set_block(x, y - 1, z, state) {
            return;
        }
        let air = self.world.ids.air;
        self.world.set_block(x, y, z, air);
        self.metrics.block_changes += 1;
        self.broadcast_packet(&Clientbound::BlockUpdate { x, y, z, state: air as i32 });
        self.broadcast_packet(&Clientbound::BlockUpdate { x, y: y - 1, z, state: state as i32 });
        self.mark_light_dirty(x, z);
        self.on_block_changed(x, y, z);
        self.on_block_changed(x, y - 1, z);
    }

    fn water_level(state: u32) -> Option<u8> {
        let (name, props) = data::block_state_info(state)?;
        if name != "minecraft:water" {
            return None;
        }
        props
            .split(',')
            .find_map(|pair| pair.strip_prefix("level=").and_then(|value| value.parse::<u8>().ok()))
    }

    fn water_state(level: u8) -> u32 {
        let text = level.to_string();
        data::block_state("minecraft:water", &[("level", text.as_str())])
            .or_else(|| data::block_default("minecraft:water"))
            .unwrap_or(0)
    }

    fn water_replaceable(state: u32) -> bool {
        matches!(
            data::block_name(state),
            Some(
                "minecraft:air"
                    | "minecraft:cave_air"
                    | "minecraft:void_air"
                    | "minecraft:short_grass"
                    | "minecraft:tall_grass"
                    | "minecraft:fern"
                    | "minecraft:large_fern"
                    | "minecraft:dead_bush"
                    | "minecraft:poppy"
                    | "minecraft:dandelion"
                    | "minecraft:oak_sapling"
                    | "minecraft:birch_sapling"
                    | "minecraft:snow"
                    | "minecraft:seagrass"
                    | "minecraft:tall_seagrass"
                    | "minecraft:fire"
                    | "minecraft:soul_fire"
            )
        )
    }

    /// Expected level of a flowing fluid block, found by a breadth-first
    /// search through neighbouring fluid cells: a source, a falling column or
    /// a cell with the same fluid above feeds the block, and each horizontal
    /// step adds one level up to `max_level`. Returns `None` when no feeder is
    /// reachable within `max_level` steps, so isolated flowing blocks dry up.
    fn fluid_expected_level(&self, x: i32, y: i32, z: i32, is_lava: bool, max_level: u8) -> Option<u8> {
        let level_at = |state: u32| if is_lava { Self::lava_level(state) } else { Self::water_level(state) };
        if level_at(self.world.get_block(x, y + 1, z)).is_some() {
            return Some(8);
        }
        let mut visited: HashSet<(i32, i32, i32)> = HashSet::new();
        visited.insert((x, y, z));
        let mut frontier: Vec<(i32, i32, i32)> = vec![(x, y, z)];
        for dist in 1..=max_level {
            let mut next = Vec::new();
            for (px, py, pz) in frontier {
                for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                    let n = (px + dx, py, pz + dz);
                    if !visited.insert(n) {
                        continue;
                    }
                    let Some(level) = level_at(self.world.get_block(n.0, n.1, n.2)) else { continue };
                    let fed_from_above = level_at(self.world.get_block(n.0, n.1 + 1, n.2)).is_some();
                    if level == 0 || level >= 8 || fed_from_above {
                        return Some(dist);
                    }
                    next.push(n);
                }
            }
            frontier = next;
            if frontier.is_empty() {
                break;
            }
        }
        None
    }

    /// Expected level of a flowing water block (see `fluid_expected_level`).
    fn water_expected_level(&self, x: i32, y: i32, z: i32) -> Option<u8> {
        self.fluid_expected_level(x, y, z, false, 7)
    }

    /// Simplified water flow: sources stay, flowing water spreads up to 7
    /// blocks and falling water (level 8) drops straight down. Flowing water
    /// dries up when it is no longer fed, renews a source when two horizontal
    /// sources sit on solid ground or a source (infinite water), and hardens
    /// lava into obsidian (source) or cobblestone (flowing).
    fn tick_water(&mut self, x: i32, y: i32, z: i32, state: u32) {
        let Some(level) = Self::water_level(state) else { return };
        if level != 0 {
            let mut sources = 0;
            for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                if Self::water_level(self.world.get_block(x + dx, y, z + dz)) == Some(0) {
                    sources += 1;
                }
            }
            let below_state = if y > MIN_Y { self.world.get_block(x, y - 1, z) } else { self.world.ids.air };
            let supported = Self::water_level(below_state) == Some(0)
                || (Self::water_level(below_state).is_none() && !Self::water_replaceable(below_state));
            if (1..=7).contains(&level) && sources >= 2 && supported {
                self.place_water(x, y, z, 0);
                return;
            }
            match self.water_expected_level(x, y, z) {
                None => {
                    self.remove_fluid(x, y, z);
                    return;
                }
                Some(want) if want != level => {
                    self.place_water(x, y, z, want);
                    return;
                }
                _ => {}
            }
        }
        let falling = level >= 8;
        if y > MIN_Y {
            let below = self.world.get_block(x, y - 1, z);
            if let Some(lava_level) = Self::lava_level(below) {
                self.harden_lava(x, y - 1, z, lava_level);
                if falling {
                    return;
                }
            } else if Self::water_replaceable(below) {
                self.place_water(x, y - 1, z, 8);
                if falling {
                    return;
                }
            } else if let Some(below_level) = Self::water_level(below) {
                if falling {
                    if below_level != 0 && below_level < 8 {
                        self.place_water(x, y - 1, z, 8);
                    }
                    return;
                }
                if below_level != 0 && below_level < 8 {
                    self.place_water(x, y - 1, z, 8);
                }
            }
        }
        let spread = if level == 0 || falling { 1 } else { level + 1 };
        if spread > 7 {
            return;
        }
        for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
            let (nx, nz) = (x + dx, z + dz);
            let neighbor = self.world.get_block(nx, y, nz);
            if let Some(lava_level) = Self::lava_level(neighbor) {
                self.harden_lava(nx, y, nz, lava_level);
                continue;
            }
            if Self::water_replaceable(neighbor) {
                self.place_water(nx, y, nz, spread);
            } else if let Some(existing) = Self::water_level(neighbor) {
                if existing != 0 && existing > spread && existing < 8 {
                    self.place_water(nx, y, nz, spread);
                }
            }
        }
    }

    fn place_water(&mut self, x: i32, y: i32, z: i32, level: u8) {
        let state = Self::water_state(level);
        if self.world.get_block(x, y, z) == state {
            return;
        }
        if self.world.set_block(x, y, z, state) {
            self.metrics.block_changes += 1;
            self.broadcast_packet(&Clientbound::BlockUpdate { x, y, z, state: state as i32 });
            self.mark_light_dirty(x, z);
            self.schedule_check(x, y, z, 5);
        }
    }

    fn lava_level(state: u32) -> Option<u8> {
        let (name, props) = data::block_state_info(state)?;
        if name != "minecraft:lava" {
            return None;
        }
        props.split(',').find_map(|pair| pair.strip_prefix("level=").and_then(|value| value.parse::<u8>().ok()))
    }

    fn lava_state(level: u8) -> u32 {
        let text = level.to_string();
        data::block_state("minecraft:lava", &[("level", text.as_str())])
            .or_else(|| data::block_default("minecraft:lava"))
            .unwrap_or(0)
    }

    /// Expected lava level: like water, but lava only spreads three blocks in
    /// the overworld (levels 1..3).
    fn lava_expected_level(&self, x: i32, y: i32, z: i32) -> Option<u8> {
        self.fluid_expected_level(x, y, z, true, 3)
    }

    /// Simplified lava flow: spreads three blocks horizontally, falls straight
    /// down (level 8), and turns into stone (source water) or cobblestone
    /// (flowing water) when it meets water. Lava does not ignite blocks or
    /// damage entities in Aether.
    fn tick_lava(&mut self, x: i32, y: i32, z: i32, state: u32) {
        let Some(level) = Self::lava_level(state) else { return };
        if level != 0 {
            match self.lava_expected_level(x, y, z) {
                None => {
                    self.remove_fluid(x, y, z);
                    return;
                }
                Some(want) if want != level => {
                    self.place_lava(x, y, z, want);
                    return;
                }
                _ => {}
            }
        }
        let falling = level >= 8;
        if y > MIN_Y {
            let below = self.world.get_block(x, y - 1, z);
            if let Some(water_level) = Self::water_level(below) {
                self.stone_from_lava(x, y - 1, z, water_level);
                if falling {
                    return;
                }
            } else if Self::water_replaceable(below) {
                self.place_lava(x, y - 1, z, 8);
                if falling {
                    return;
                }
            } else if let Some(below_level) = Self::lava_level(below) {
                if falling {
                    if below_level != 0 && below_level < 8 {
                        self.place_lava(x, y - 1, z, 8);
                    }
                    return;
                }
                if below_level != 0 && below_level < 8 {
                    self.place_lava(x, y - 1, z, 8);
                }
            }
        }
        let spread = if level == 0 || falling { 1 } else { level + 1 };
        if spread > 3 {
            return;
        }
        for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
            let (nx, nz) = (x + dx, z + dz);
            let neighbor = self.world.get_block(nx, y, nz);
            if let Some(water_level) = Self::water_level(neighbor) {
                self.stone_from_lava(nx, y, nz, water_level);
                continue;
            }
            if Self::water_replaceable(neighbor) {
                self.place_lava(nx, y, nz, spread);
            } else if let Some(existing) = Self::lava_level(neighbor) {
                if existing != 0 && existing > spread && existing < 8 {
                    self.place_lava(nx, y, nz, spread);
                }
            }
        }
    }

    fn place_lava(&mut self, x: i32, y: i32, z: i32, level: u8) {
        let state = Self::lava_state(level);
        if self.world.get_block(x, y, z) == state {
            return;
        }
        if self.world.set_block(x, y, z, state) {
            self.metrics.block_changes += 1;
            self.broadcast_packet(&Clientbound::BlockUpdate { x, y, z, state: state as i32 });
            self.mark_light_dirty(x, z);
            self.schedule_check(x, y, z, 20);
        }
    }

    /// Replaces a block, broadcasts it and notifies neighbours and redstone.
    fn replace_world_block(&mut self, x: i32, y: i32, z: i32, state: u32) {
        let old = self.world.get_block(x, y, z);
        if old == state || !self.world.set_block(x, y, z, state) {
            return;
        }
        self.metrics.block_changes += 1;
        self.broadcast_packet(&Clientbound::BlockUpdate { x, y, z, state: state as i32 });
        self.mark_light_dirty(x, z);
        self.on_block_changed(x, y, z);
    }

    fn remove_fluid(&mut self, x: i32, y: i32, z: i32) {
        let air = self.world.ids.air;
        self.replace_world_block(x, y, z, air);
    }

    /// Water meets lava: a lava source becomes obsidian, flowing lava becomes
    /// cobblestone.
    fn harden_lava(&mut self, x: i32, y: i32, z: i32, lava_level: u8) {
        let name = if lava_level == 0 { "minecraft:obsidian" } else { "minecraft:cobblestone" };
        if let Some(state) = data::block_default(name) {
            self.replace_world_block(x, y, z, state);
        }
    }

    /// Lava meets water: source water becomes stone, flowing water becomes
    /// cobblestone.
    fn stone_from_lava(&mut self, x: i32, y: i32, z: i32, water_level: u8) {
        let name = if water_level == 0 { "minecraft:stone" } else { "minecraft:cobblestone" };
        if let Some(state) = data::block_default(name) {
            self.replace_world_block(x, y, z, state);
        }
    }

    fn is_replaceable(&self, state: u32) -> bool {
        match data::block_name(state) {
            Some(name) => matches!(
                name,
                "minecraft:air"
                    | "minecraft:cave_air"
                    | "minecraft:void_air"
                    | "minecraft:short_grass"
                    | "minecraft:tall_grass"
                    | "minecraft:fern"
                    | "minecraft:large_fern"
                    | "minecraft:dead_bush"
                    | "minecraft:poppy"
                    | "minecraft:dandelion"
                    | "minecraft:oak_sapling"
                    | "minecraft:birch_sapling"
                    | "minecraft:seagrass"
                    | "minecraft:tall_seagrass"
                    | "minecraft:snow"
                    | "minecraft:fire"
                    | "minecraft:soul_fire"
                    | "minecraft:water"
                    | "minecraft:lava"
                    | "minecraft:vine"
                    | "minecraft:light"
                    | "minecraft:structure_void"
            ),
            None => false,
        }
    }

    /// Simplified block breaking: the block is removed as soon as the client
    /// starts digging (status 0) or finishes (status 2). See KNOWN_LIMITATIONS.
    fn handle_break(&mut self, conn: u64, x: i32, y: i32, z: i32, sequence: i32) {
        let Some((px, py, pz, gamemode)) = self.players.get(&conn).map(|p| (p.x, p.y, p.z, p.gamemode)) else { return };
        self.queue_packet(conn, &Clientbound::BlockChangedAck { sequence });
        if gamemode == 2 || gamemode == 3 {
            return; // adventure and spectator cannot break blocks in Aether
        }
        if !(MIN_Y..=MAX_Y).contains(&y) {
            return;
        }
        let dx = x as f64 + 0.5 - px;
        let dy = y as f64 + 0.5 - (py + 1.62);
        let dz = z as f64 + 0.5 - pz;
        let old = self.world.get_block(x, y, z);
        if dx * dx + dy * dy + dz * dz > 36.0 {
            self.queue_packet(conn, &Clientbound::BlockUpdate { x, y, z, state: old as i32 });
            return;
        }
        if old == self.world.ids.air {
            return;
        }
        if data::block_name(old) == Some("minecraft:bedrock") {
            self.queue_packet(conn, &Clientbound::BlockUpdate { x, y, z, state: old as i32 });
            return;
        }
        let air = self.world.ids.air;
        if !self.world.set_block(x, y, z, air) {
            return;
        }
        self.metrics.block_changes += 1;
        self.broadcast_packet(&Clientbound::BlockUpdate { x, y, z, state: air as i32 });
        self.mark_light_dirty(x, z);
        self.on_block_changed(x, y, z);
        self.sync_block_entity(x, y, z, old);
        if gamemode == 0 {
            if let Some(drop) = block_drop(old) {
                self.spawn_item(drop, x as f64 + 0.5, y as f64 + 0.25, z as f64 + 0.5, 0.0, 0.15, 0.0);
            }
        }
    }

    fn handle_use_item_on(&mut self, conn: u64, x: i32, y: i32, z: i32, face: i32, inside_block: bool, sequence: i32) {
        self.queue_packet(conn, &Clientbound::BlockChangedAck { sequence });
        let Some((px, py, pz, yaw, gamemode, held, item)) = self
            .players
            .get(&conn)
            .map(|p| {
                (
                    p.x,
                    p.y,
                    p.z,
                    p.yaw,
                    p.gamemode,
                    p.held.clamp(0, 8) as usize,
                    p.inventory[36 + p.held.clamp(0, 8) as usize],
                )
            })
        else {
            return;
        };
        if gamemode == 3 {
            return; // spectators cannot interact with blocks
        }
        // Interact with container and crafting blocks before item use.
        let (ix, iy, iz) = match face {
            0 => (0, -1, 0),
            1 => (0, 1, 0),
            2 => (0, 0, -1),
            3 => (0, 0, 1),
            4 => (-1, 0, 0),
            5 => (1, 0, 0),
            _ => (0, 1, 0),
        };
        let (bx, by, bz) = if inside_block { (x + ix, y + iy, z + iz) } else { (x, y, z) };
        let reach = (bx as f64 + 0.5 - px).powi(2)
            + (by as f64 + 0.5 - (py + 1.62)).powi(2)
            + (bz as f64 + 0.5 - pz).powi(2);
        if reach <= 36.0 && (MIN_Y..=MAX_Y).contains(&by) {
            let state = self.world.get_block(bx, by, bz);
            if data::block_name(state) == Some("minecraft:lever") {
                // Toggling a lever flips its powered property and updates redstone.
                if let Some((_, props)) = data::block_state_info(state) {
                    let powered = props.contains("powered=true");
                    let new_props: Vec<String> = props
                        .split(',')
                        .map(|pair| {
                            if pair.starts_with("powered=") {
                                format!("powered={}", if powered { "false" } else { "true" })
                            } else {
                                pair.to_string()
                            }
                        })
                        .collect();
                    if let Some(new_state) = data::block_state_with_prop_text("minecraft:lever", &new_props.join(",")) {
                        self.set_block_notify(bx, by, bz, new_state);
                    }
                }
                return;
            }
            if let Some(name) = data::block_name(state) {
                if name == "minecraft:tnt" && item.item_id == data::item_id("minecraft:flint_and_steel").unwrap_or(-1) {
                    self.prime_tnt(bx, by, bz);
                    return;
                }
                if name.ends_with("_button") {
                    self.press_button(bx, by, bz);
                    return;
                }
                if name.ends_with("_door") {
                    self.toggle_door_interact(bx, by, bz, state);
                    return;
                }
                if name.ends_with("_trapdoor") || name.ends_with("_fence_gate") {
                    self.toggle_open_block(bx, by, bz, state);
                    return;
                }
            }
            let menu_kind = match data::block_name(state) {
                Some("minecraft:chest") => Some(MenuKind::Chest),
                Some("minecraft:furnace") => Some(MenuKind::Furnace),
                Some("minecraft:crafting_table") => Some(MenuKind::CraftingTable),
                _ => None,
            };
            if let Some(kind) = menu_kind {
                let pos = if kind == MenuKind::CraftingTable { None } else { Some((bx, by, bz)) };
                self.open_menu(conn, kind, pos);
                return;
            }
        }
        if gamemode != 0 && gamemode != 1 {
            return; // only survival and creative can place blocks
        }
        if item.is_empty() {
            return;
        }
        let Some(item_name) = data::item_name(item.item_id) else { return };
        if item_name.ends_with("_door") && !item_name.ends_with("_trapdoor") {
            // Doors occupy two blocks: lower half at the target, upper half above.
            let (dx, dy, dz) = match face {
                0 => (0, -1, 0),
                1 => (0, 1, 0),
                2 => (0, 0, -1),
                3 => (0, 0, 1),
                4 => (-1, 0, 0),
                5 => (1, 0, 0),
                _ => (0, 1, 0),
            };
            let (tx, ty, tz) = if inside_block { (x, y, z) } else { (x + dx, y + dy, z + dz) };
            if !(MIN_Y..=MAX_Y - 1).contains(&ty) {
                return;
            }
            let ex = tx as f64 + 0.5 - px;
            let ey = ty as f64 + 0.5 - (py + 1.62);
            let ez = tz as f64 + 0.5 - pz;
            if ex * ex + ey * ey + ez * ez > 25.0 {
                return;
            }
            let facing = stairs_facing(yaw);
            let lower = data::block_state(
                item_name,
                &[("facing", facing), ("half", "lower"), ("hinge", "left"), ("open", "false"), ("powered", "false")],
            );
            let upper = data::block_state(
                item_name,
                &[("facing", facing), ("half", "upper"), ("hinge", "left"), ("open", "false"), ("powered", "false")],
            );
            let (Some(lower), Some(upper)) = (lower, upper) else { return };
            let lower_old = self.world.get_block(tx, ty, tz);
            let upper_old = self.world.get_block(tx, ty + 1, tz);
            if !self.is_replaceable(lower_old) || !self.is_replaceable(upper_old) {
                self.queue_packet(conn, &Clientbound::BlockUpdate { x: tx, y: ty, z: tz, state: lower_old as i32 });
                return;
            }
            self.set_block_notify(tx, ty, tz, lower);
            self.set_block_notify(tx, ty + 1, tz, upper);
            if gamemode == 0 {
                let slot = 36 + held;
                if let Some(p) = self.players.get_mut(&conn) {
                    p.inventory[slot].count -= 1;
                    if p.inventory[slot].count <= 0 {
                        p.inventory[slot] = ItemStack::EMPTY;
                    }
                }
                self.sync_slot(conn, slot);
            }
            return;
        }
        let Some(block_state) = placed_state_for(item_name, face, yaw) else { return };
        let (dx, dy, dz) = match face {
            0 => (0, -1, 0),
            1 => (0, 1, 0),
            2 => (0, 0, -1),
            3 => (0, 0, 1),
            4 => (-1, 0, 0),
            5 => (1, 0, 0),
            _ => (0, 1, 0),
        };
        let (tx, ty, tz) = if inside_block { (x, y, z) } else { (x + dx, y + dy, z + dz) };
        if !(MIN_Y..=MAX_Y).contains(&ty) {
            return;
        }
        let ex = tx as f64 + 0.5 - px;
        let ey = ty as f64 + 0.5 - (py + 1.62);
        let ez = tz as f64 + 0.5 - pz;
        let existing = self.world.get_block(tx, ty, tz);
        let too_far = ex * ex + ey * ey + ez * ez > 25.0;
        if too_far || !self.is_replaceable(existing) {
            if tx != x || ty != y || tz != z {
                self.queue_packet(conn, &Clientbound::BlockUpdate { x: tx, y: ty, z: tz, state: existing as i32 });
            }
            return;
        }
        if existing == block_state {
            return;
        }
        if !self.world.set_block(tx, ty, tz, block_state) {
            return;
        }
        self.metrics.block_changes += 1;
        self.broadcast_packet(&Clientbound::BlockUpdate { x: tx, y: ty, z: tz, state: block_state as i32 });
        self.mark_light_dirty(tx, tz);
        self.on_block_changed(tx, ty, tz);
        self.sync_block_entity(tx, ty, tz, existing);
        if gamemode == 0 {
            let slot = 36 + held;
            if let Some(p) = self.players.get_mut(&conn) {
                p.inventory[slot].count -= 1;
                if p.inventory[slot].count <= 0 {
                    p.inventory[slot] = ItemStack::EMPTY;
                }
            }
            self.sync_slot(conn, slot);
        }
    }

    // -----------------------------------------------------------------------
    // Containers and crafting
    // -----------------------------------------------------------------------

    /// Creates or replaces the player's menu, sends `open_screen` and the
    /// initial `container_set_content`.
    fn open_menu(&mut self, conn: u64, kind: MenuKind, pos: Option<(i32, i32, i32)>) {
        if self.menus.contains_key(&conn) {
            self.return_menu_items(conn);
            self.sync_inventory(conn);
        }
        if let Some((x, y, z)) = pos {
            let state = self.world.get_block(x, y, z);
            if let Some(be_kind) = data::block_name(state).and_then(BlockEntityKind::from_block_name) {
                self.block_entities.entry((x, y, z)).or_insert_with(|| BlockEntity::new(be_kind));
            }
        }
        let state = self.next_container_state();
        let menu = OpenMenu::new(kind, pos, state);
        self.menus.insert(conn, menu);
        let title = match kind {
            MenuKind::CraftingTable => "Crafting Table",
            MenuKind::Furnace => "Furnace",
            MenuKind::Chest => "Chest",
            MenuKind::Inventory => "Inventory",
        };
        self.queue_packet(
            conn,
            &Clientbound::OpenScreen {
                window_id: kind.window_id(),
                window_type: kind.window_type(),
                title: Tag::String(title.into()),
            },
        );
        self.sync_menu(conn);
        if kind == MenuKind::Furnace {
            if let Some(be) = pos.and_then(|p| self.block_entities.get(&p)) {
                let props = be.props();
                for (i, value) in props.iter().enumerate() {
                    self.queue_packet(conn, &Clientbound::ContainerSetProperty { window_id: 1, property: i as i16, value: *value });
                }
                if let Some(menu) = self.menus.get_mut(&conn) {
                    menu.props = props;
                }
            }
        }
    }

    fn next_container_state(&mut self) -> i32 {
        self.container_state = self.container_state.wrapping_add(1);
        self.container_state
    }

    /// Snapshot of all client-visible slots of the player's open menu.
    fn menu_slots(&self, conn: u64) -> Vec<ItemStack> {
        let Some(menu) = self.menus.get(&conn) else { return Vec::new() };
        let l = containers::layout(menu.kind);
        let mut slots = vec![ItemStack::EMPTY; l.total];
        match menu.kind {
            MenuKind::Inventory => {
                slots[1..5].copy_from_slice(&menu.grid[..4]);
                if let Some(p) = self.players.get(&conn) {
                    slots[5..46].copy_from_slice(&p.inventory[5..46]);
                }
            }
            MenuKind::Chest => {
                if let Some(be) = menu.pos.and_then(|p| self.block_entities.get(&p)) {
                    slots[..27].copy_from_slice(&be.slots[..27]);
                }
                if let Some(p) = self.players.get(&conn) {
                    slots[27..54].copy_from_slice(&p.inventory[9..36]);
                    slots[54..63].copy_from_slice(&p.inventory[36..45]);
                }
            }
            MenuKind::CraftingTable => {
                slots[1..10].copy_from_slice(&menu.grid[..9]);
                if let Some(p) = self.players.get(&conn) {
                    slots[10..37].copy_from_slice(&p.inventory[9..36]);
                    slots[37..46].copy_from_slice(&p.inventory[36..45]);
                }
            }
            MenuKind::Furnace => {
                if let Some(be) = menu.pos.and_then(|p| self.block_entities.get(&p)) {
                    slots[..3].copy_from_slice(&be.slots[..3]);
                }
                if let Some(p) = self.players.get(&conn) {
                    slots[3..30].copy_from_slice(&p.inventory[9..36]);
                    slots[30..39].copy_from_slice(&p.inventory[36..45]);
                }
            }
        }
        if let (Some(r), Some((start, width))) = (l.result, l.grid) {
            slots[r] = recipes::match_crafting(&slots[start..start + width * width], width);
        }
        slots
    }

    /// Writes a client-ordered slot snapshot back to the menu, block entity
    /// and player inventory.
    fn writeback_menu_slots(&mut self, conn: u64, slots: &[ItemStack]) {
        let Some((kind, pos)) = self.menus.get(&conn).map(|m| (m.kind, m.pos)) else { return };
        match kind {
            MenuKind::Inventory => {
                if let Some(menu) = self.menus.get_mut(&conn) {
                    menu.grid.copy_from_slice(&slots[1..5]);
                }
            }
            MenuKind::CraftingTable => {
                if let Some(menu) = self.menus.get_mut(&conn) {
                    menu.grid.copy_from_slice(&slots[1..10]);
                }
            }
            MenuKind::Chest => {
                if let Some(be) = pos.and_then(|p| self.block_entities.get_mut(&p)) {
                    be.slots.copy_from_slice(&slots[..27]);
                }
                if let Some((x, _, z)) = pos {
                    self.bump_chunk_be_version(x, z);
                }
            }
            MenuKind::Furnace => {
                if let Some(be) = pos.and_then(|p| self.block_entities.get_mut(&p)) {
                    be.slots.copy_from_slice(&slots[..3]);
                }
                if let Some((x, _, z)) = pos {
                    self.bump_chunk_be_version(x, z);
                }
            }
        }
        if let Some(p) = self.players.get_mut(&conn) {
            match kind {
                MenuKind::Inventory => p.inventory[5..46].copy_from_slice(&slots[5..46]),
                MenuKind::Chest => {
                    p.inventory[9..36].copy_from_slice(&slots[27..54]);
                    p.inventory[36..45].copy_from_slice(&slots[54..63]);
                }
                MenuKind::CraftingTable => {
                    p.inventory[9..36].copy_from_slice(&slots[10..37]);
                    p.inventory[36..45].copy_from_slice(&slots[37..46]);
                }
                MenuKind::Furnace => {
                    p.inventory[9..36].copy_from_slice(&slots[3..30]);
                    p.inventory[36..45].copy_from_slice(&slots[30..39]);
                }
            }
        }
    }

    /// Sends the full content and cursor stack of the player's open menu.
    fn sync_menu(&mut self, conn: u64) {
        if !self.menus.contains_key(&conn) {
            return;
        }
        let state = self.next_container_state();
        let Some((window_id, carried)) = self.menus.get_mut(&conn).map(|m| {
            m.state_id = state;
            (m.window_id, m.carried)
        }) else {
            return;
        };
        let items = self.menu_slots(conn);
        self.queue_packet(
            conn,
            &Clientbound::ContainerSetContent { window_id, state_id: state, items, carried },
        );
    }

    /// Removes the player's menu and returns grid and cursor items to the
    /// inventory (dropping what does not fit).
    fn return_menu_items(&mut self, conn: u64) {
        let Some(menu) = self.menus.remove(&conn) else { return };
        let mut leftover = Vec::new();
        for stack in menu.grid.into_iter().chain(std::iter::once(menu.carried)) {
            if stack.is_empty() {
                continue;
            }
            let rest = self.add_to_inventory(conn, stack);
            if !rest.is_empty() {
                leftover.push(rest);
            }
        }
        if let Some((x, y, z)) = self.players.get(&conn).map(|p| (p.x, p.y + 1.3, p.z)) {
            for rest in leftover {
                let vx = (rand::random::<f64>() - 0.5) * 0.2;
                let vz = (rand::random::<f64>() - 0.5) * 0.2;
                self.spawn_item(rest, x, y, z, vx, 0.2, vz);
            }
        }
    }

    /// Server-initiated close: returns items, tells the client to close the
    /// screen and resyncs the inventory window.
    fn close_menu(&mut self, conn: u64, send_close: bool) {
        let Some((window_id, has_items)) = self.menus.get(&conn).map(|m| {
            (m.window_id, m.carried.is_empty() && m.grid.iter().all(|s| s.is_empty()))
        }) else {
            return;
        };
        let _ = has_items;
        self.return_menu_items(conn);
        if send_close {
            if window_id != 0 {
                self.queue_packet(conn, &Clientbound::ContainerClose { window_id });
            }
            self.sync_inventory(conn);
        }
    }

    fn check_menu_distance(&mut self, conn: u64) {
        let Some((kind, pos, px, py, pz)) = self
            .menus
            .get(&conn)
            .map(|m| (m.kind, m.pos, 0.0, 0.0, 0.0))
            .map(|(kind, pos, _, _, _)| {
                let p = self.players.get(&conn).map(|p| (p.x, p.y, p.z)).unwrap_or((0.0, 0.0, 0.0));
                (kind, pos, p.0, p.1, p.2)
            })
        else {
            return;
        };
        if kind == MenuKind::Inventory {
            return;
        }
        let Some((bx, by, bz)) = pos else { return };
        let dx = bx as f64 + 0.5 - px;
        let dy = by as f64 + 0.5 - (py + 1.62);
        let dz = bz as f64 + 0.5 - pz;
        if dx * dx + dy * dy + dz * dz > 64.0 {
            self.close_menu(conn, true);
        }
    }

    fn handle_container_click(&mut self, conn: u64, window_id: i32, slot: i16, button: i8, mode: i32) {
        let (kind, menu_window) = match self.menus.get(&conn).map(|m| (m.kind, m.window_id)) {
            Some(pair) => pair,
            None => {
                if window_id != 0 {
                    return;
                }
                let state = self.next_container_state();
                self.menus.insert(conn, OpenMenu::new(MenuKind::Inventory, None, state));
                (MenuKind::Inventory, 0)
            }
        };
        if window_id != menu_window {
            self.sync_menu(conn);
            return;
        }
        let l = containers::layout(kind);
        let mut slots = self.menu_slots(conn);
        let mut carried = self.menus.get(&conn).map(|m| m.carried).unwrap_or(ItemStack::EMPTY);
        let creative = self.players.get(&conn).map(|p| p.gamemode == 1).unwrap_or(false);
        let dropped = containers::apply_click(&l, &mut slots, &mut carried, slot as i32, button, mode, creative);
        self.writeback_menu_slots(conn, &slots);
        if let Some(menu) = self.menus.get_mut(&conn) {
            menu.carried = carried;
        }
        if !dropped.is_empty() {
            if let Some((x, y, z, yaw)) = self.players.get(&conn).map(|p| (p.x, p.y + 1.3, p.z, p.yaw)) {
                let yaw = (yaw as f64).to_radians();
                let (vx, vz) = (-yaw.sin() * 0.3, yaw.cos() * 0.3);
                for item in dropped {
                    self.spawn_item(item, x, y, z, vx, 0.2, vz);
                }
            }
        }
        self.sync_menu(conn);
    }

    fn handle_container_close(&mut self, conn: u64, window_id: i32) {
        let Some(menu_window) = self.menus.get(&conn).map(|m| m.window_id) else { return };
        if window_id != menu_window && window_id != 0 {
            return;
        }
        self.return_menu_items(conn);
        self.sync_inventory(conn);
    }

    /// Handles `set_creative_mode_slot` (creative inventory edits).
    fn handle_creative_slot(&mut self, conn: u64, slot: i16, item: ItemStack) {
        let creative = self.players.get(&conn).map(|p| p.gamemode == 1).unwrap_or(false);
        if !creative || slot < 0 {
            return;
        }
        let slot = slot as usize;
        if (5..=45).contains(&slot) {
            if let Some(p) = self.players.get_mut(&conn) {
                p.inventory[slot] = item;
            }
        } else if (1..=4).contains(&slot) {
            if let Some(menu) = self.menus.get_mut(&conn) {
                if menu.kind == MenuKind::Inventory {
                    menu.grid[slot - 1] = item;
                }
            }
        }
        if self.menus.contains_key(&conn) {
            self.sync_menu(conn);
        } else {
            self.sync_inventory(conn);
        }
    }

    /// Keeps block entities in sync with block changes: removes and drops a
    /// chest/furnace when its block is replaced, and creates an empty one when
    /// a chest or furnace is placed.
    fn sync_block_entity(&mut self, x: i32, y: i32, z: i32, old_state: u32) {
        let new_state = self.world.get_block(x, y, z);
        let old_kind = data::block_name(old_state).and_then(BlockEntityKind::from_block_name);
        let new_kind = data::block_name(new_state).and_then(BlockEntityKind::from_block_name);
        if old_kind == new_kind {
            return;
        }
        if old_kind.is_some() {
            let viewers: Vec<u64> = self
                .menus
                .iter()
                .filter(|(_, m)| m.pos == Some((x, y, z)))
                .map(|(c, _)| *c)
                .collect();
            for conn in viewers {
                self.close_menu(conn, true);
            }
            if let Some(be) = self.block_entities.remove(&(x, y, z)) {
                for stack in be.slots {
                    if stack.is_empty() {
                        continue;
                    }
                    let vx = (rand::random::<f64>() - 0.5) * 0.2;
                    let vz = (rand::random::<f64>() - 0.5) * 0.2;
                    self.spawn_item(stack, x as f64 + 0.5, y as f64 + 0.5, z as f64 + 0.5, vx, 0.2, vz);
                }
            }
        }
        if let Some(kind) = new_kind {
            self.block_entities.insert((x, y, z), BlockEntity::new(kind));
        }
        self.bump_chunk_be_version(x, z);
    }

    /// Block entity list for a chunk packet (data without x/y/z).
    fn chunk_block_entities(&self, cx: i32, cz: i32) -> Vec<(u8, i16, i32, Tag)> {
        let mut out = Vec::new();
        for ((x, y, z), be) in &self.block_entities {
            if (x >> 4) == cx && (z >> 4) == cz {
                let packed = (((x & 15) << 4) | (z & 15)) as u8;
                out.push((packed, *y as i16, be.kind.type_id(), Tag::Compound(be.to_tag(None))));
            }
        }
        out.sort_by_key(|(xz, y, _, _)| (*y, *xz));
        out
    }

    /// Block entity tags grouped by chunk for world saving. Chunks whose
    /// block entities were handed to the simulation get an entry even when
    /// they hold none any more (so removed chests/furnaces are cleared on
    /// disk), while chunks never loaded keep their saved list untouched.
    fn block_entity_tags_by_chunk(&mut self) -> HashMap<(i32, i32), Vec<Tag>> {
        let mut live_keys: Vec<(i32, i32)> = self.block_entities.keys().map(|(x, _, z)| (x >> 4, z >> 4)).collect();
        live_keys.sort_unstable();
        live_keys.dedup();
        for key in live_keys {
            if !self.block_entity_chunks_loaded.contains(&key) && self.world.is_chunk_loaded(key.0, key.1) {
                self.load_chunk_block_entities(key.0, key.1);
            }
        }
        let mut map: HashMap<(i32, i32), Vec<Tag>> = HashMap::new();
        for &key in &self.block_entity_chunks_loaded {
            if self.world.is_chunk_loaded(key.0, key.1) {
                map.entry(key).or_default();
            }
        }
        for (&(x, y, z), be) in &self.block_entities {
            let key = (x >> 4, z >> 4);
            map.entry(key).or_default().push(Tag::Compound(be.to_tag(Some((x, y, z)))));
        }
        map
    }

    /// Restores saved block entities of a chunk the first time the chunk is
    /// sent to a player.
    fn load_chunk_block_entities(&mut self, cx: i32, cz: i32) {
        if !self.block_entity_chunks_loaded.insert((cx, cz)) {
            return;
        }
        let list = self.world.take_chunk_block_entities(cx, cz);
        if list.is_empty() {
            return;
        }
        for c in list {
            let Some(be) = BlockEntity::from_tag(&c) else { continue };
            let (Some(x), Some(y), Some(z)) = (c.get_i32("x"), c.get_i32("y"), c.get_i32("z")) else { continue };
            if (x >> 4) != cx || (z >> 4) != cz || !(MIN_Y..=MAX_Y).contains(&y) {
                continue;
            }
            let state = self.world.get_block(x, y, z);
            if data::block_name(state).and_then(BlockEntityKind::from_block_name) != Some(be.kind) {
                continue;
            }
            self.block_entities.insert((x, y, z), be);
        }
        self.bump_chunk_be_version(cx << 4, cz << 4);
    }

    /// Advances every loaded furnace and updates block state (lit) plus the
    /// screens of players that have the furnace open.
    fn tick_furnaces(&mut self) {
        let keys: Vec<(i32, i32, i32)> = self
            .block_entities
            .iter()
            .filter(|(_, be)| be.kind == BlockEntityKind::Furnace)
            .map(|(k, _)| *k)
            .collect();
        for key in keys {
            let Some(before) = self.block_entities.get(&key).cloned() else { continue };
            let Some(be) = self.block_entities.get_mut(&key) else { continue };
            be.tick_furnace();
            let after = be.clone();
            let slots_changed = before.slots != after.slots;
            let props = after.props();
            if slots_changed || before.props() != props {
                self.bump_chunk_be_version(key.0, key.2);
            }
            if (before.burn_time > 0) != (after.burn_time > 0) {
                self.set_furnace_lit(key.0, key.1, key.2, after.burn_time > 0);
            }
            let viewers: Vec<u64> = self.menus.iter().filter(|(_, m)| m.pos == Some(key)).map(|(c, _)| *c).collect();
            for conn in viewers {
                if slots_changed {
                    self.sync_menu(conn);
                }
                let old = self.menus.get(&conn).map(|m| m.props).unwrap_or([0; 4]);
                for (i, value) in props.iter().enumerate() {
                    if old[i] != *value {
                        self.queue_packet(conn, &Clientbound::ContainerSetProperty { window_id: 1, property: i as i16, value: *value });
                    }
                }
                if let Some(menu) = self.menus.get_mut(&conn) {
                    menu.props = props;
                }
            }
        }
    }

    /// Switches the furnace block between its lit and unlit state.
    fn set_furnace_lit(&mut self, x: i32, y: i32, z: i32, lit: bool) {
        let state = self.world.get_block(x, y, z);
        let Some((name, props)) = data::block_state_info(state) else { return };
        if name != "minecraft:furnace" {
            return;
        }
        let mut facing = "north";
        for pair in props.split(',') {
            if let Some(value) = pair.strip_prefix("facing=") {
                facing = value;
            }
        }
        let lit_text = if lit { "true" } else { "false" };
        let Some(new_state) = data::block_state("minecraft:furnace", &[("facing", facing), ("lit", lit_text)]) else { return };
        if new_state == state {
            return;
        }
        if self.world.set_block(x, y, z, new_state) {
            self.metrics.block_changes += 1;
            self.broadcast_packet(&Clientbound::BlockUpdate { x, y, z, state: new_state as i32 });
            self.mark_light_dirty(x, z);
        }
    }

    // -----------------------------------------------------------------------
    // Redstone (simplified: wire power, levers, redstone torches, blocks and lamps)
    // -----------------------------------------------------------------------

    /// Power supplied directly by a non-wire redstone source block.
    fn redstone_source_power(state: u32) -> u8 {
        let Some(name) = data::block_name(state) else { return 0 };
        let powered = prop_value(state, "powered") == Some("true");
        match name {
            "minecraft:redstone_block" => 15,
            "minecraft:redstone_torch" | "minecraft:redstone_wall_torch" => {
                if data::block_state_info(state).map(|(_, p)| p.contains("lit=true")).unwrap_or(true) {
                    15
                } else {
                    0
                }
            }
            "minecraft:lever" => {
                if powered {
                    15
                } else {
                    0
                }
            }
            _ if name.ends_with("_button") || name.ends_with("_pressure_plate") => {
                if powered {
                    15
                } else {
                    0
                }
            }
            _ => 0,
        }
    }

    /// Power that a source block at (sx, sy, sz) delivers to the adjacent
    /// position (tx, ty, tz). Like vanilla, a repeater only outputs to the
    /// block in front of it (its facing side).
    fn source_power_to(&self, sx: i32, sy: i32, sz: i32, tx: i32, ty: i32, tz: i32) -> u8 {
        let state = self.world.get_block(sx, sy, sz);
        let base = Self::redstone_source_power(state);
        if base > 0 {
            return base;
        }
        if data::block_name(state) == Some("minecraft:repeater") && prop_value(state, "powered") == Some("true") {
            let (dx, dz) = repeater_facing_delta(state);
            if ty == sy && tx == sx + dx && tz == sz + dz {
                return 15;
            }
        }
        0
    }

    /// True when a mechanical block at (x, y, z) receives power from any
    /// neighbour: a powered wire, a source block or a repeater pointing at it.
    fn position_powered(&self, x: i32, y: i32, z: i32) -> bool {
        for (dx, dy, dz) in [(1, 0, 0), (-1, 0, 0), (0, 1, 0), (0, -1, 0), (0, 0, 1), (0, 0, -1)] {
            let (nx, ny, nz) = (x + dx, y + dy, z + dz);
            if self.source_power_to(nx, ny, nz, x, y, z) > 0 {
                return true;
            }
            if self.wire_power_at(nx, ny, nz) > 0 {
                return true;
            }
        }
        false
    }

    /// Repeatedly scheduled state of a redstone repeater: true when the block
    /// behind it (opposite its facing) is a powered wire or a source pointing
    /// at the repeater.
    fn repeater_input(&self, x: i32, y: i32, z: i32, state: u32) -> bool {
        let (dx, dz) = repeater_facing_delta(state);
        let (bx, bz) = (x - dx, z - dz);
        if self.wire_power_at(bx, y, bz) > 0 {
            return true;
        }
        self.source_power_to(bx, y, bz, x, y, z) > 0
    }

    fn update_repeater(&mut self, x: i32, y: i32, z: i32) {
        let state = self.world.get_block(x, y, z);
        if data::block_name(state) != Some("minecraft:repeater") {
            return;
        }
        let input = self.repeater_input(x, y, z, state);
        let powered = prop_value(state, "powered") == Some("true");
        if input == powered {
            self.pending_repeaters.remove(&(x, y, z));
            return;
        }
        let delay = prop_value(state, "delay")
            .and_then(|d| d.parse::<u64>().ok())
            .unwrap_or(1)
            .clamp(1, 4);
        let due = self.tick_count + delay * 2;
        self.pending_repeaters.entry((x, y, z)).or_insert(due);
    }

    fn press_button(&mut self, x: i32, y: i32, z: i32) {
        let state = self.world.get_block(x, y, z);
        let Some(name) = data::block_name(state) else { return };
        if !name.ends_with("_button") || prop_value(state, "powered") == Some("true") {
            return;
        }
        let wood = [
            "oak", "spruce", "birch", "jungle", "acacia", "dark_oak", "mangrove", "cherry", "pale_oak", "bamboo",
            "crimson", "warped",
        ]
        .iter()
        .any(|kind| name.starts_with(&format!("minecraft:{}_button", kind)));
        let ticks = if wood { 30 } else { 20 };
        if let Some(new_state) = state_with_props(state, &[("powered", "true")]) {
            self.pending_button_off.insert((x, y, z), self.tick_count + ticks);
            self.set_block_notify(x, y, z, new_state);
        }
    }

    fn toggle_door_interact(&mut self, x: i32, y: i32, z: i32, state: u32) {
        let lower_y = if prop_value(state, "half") == Some("upper") { y - 1 } else { y };
        let lower = self.world.get_block(x, lower_y, z);
        if prop_value(lower, "powered") == Some("true") || data::block_name(lower) != data::block_name(state) {
            return;
        }
        let open = prop_value(state, "open") == Some("true");
        let new_open = if open { "false" } else { "true" };
        for py in [lower_y, lower_y + 1] {
            let s = self.world.get_block(x, py, z);
            if data::block_name(s) != data::block_name(state) {
                continue;
            }
            if let Some(new_state) = state_with_props(s, &[("open", new_open)]) {
                self.set_block_notify(x, py, z, new_state);
            }
        }
    }

    fn toggle_open_block(&mut self, x: i32, y: i32, z: i32, state: u32) {
        if prop_value(state, "powered") == Some("true") {
            return;
        }
        let open = prop_value(state, "open") == Some("true");
        if let Some(new_state) = state_with_props(state, &[("open", if open { "false" } else { "true" })]) {
            self.set_block_notify(x, y, z, new_state);
        }
    }

    fn prime_tnt(&mut self, x: i32, y: i32, z: i32) {
        if data::block_name(self.world.get_block(x, y, z)) != Some("minecraft:tnt") {
            return;
        }
        self.primed_tnt.entry((x, y, z)).or_insert(self.tick_count + 80);
    }

    /// Updates doors, trapdoors, fence gates, repeaters and primed TNT at the
    /// given positions after redstone power may have changed.
    fn update_mechanical_at(&mut self, positions: &HashSet<(i32, i32, i32)>) {
        let mut doors: HashSet<(i32, i32, i32)> = HashSet::new();
        let mut simple: Vec<(i32, i32, i32)> = Vec::new();
        let mut repeaters: Vec<(i32, i32, i32)> = Vec::new();
        let mut tnts: Vec<(i32, i32, i32)> = Vec::new();
        for &(px, py, pz) in positions {
            let state = self.world.get_block(px, py, pz);
            let Some(name) = data::block_name(state) else { continue };
            if name == "minecraft:repeater" {
                repeaters.push((px, py, pz));
            } else if name == "minecraft:tnt" {
                tnts.push((px, py, pz));
            } else if name.ends_with("_door") {
                let lower_y = if prop_value(state, "half") == Some("upper") { py - 1 } else { py };
                doors.insert((px, lower_y, pz));
            } else if name.ends_with("_trapdoor") || name.ends_with("_fence_gate") {
                simple.push((px, py, pz));
            }
        }
        for (x, y, z) in doors {
            self.update_door(x, y, z);
        }
        for (x, y, z) in simple {
            let state = self.world.get_block(x, y, z);
            let Some(name) = data::block_name(state) else { continue };
            if !name.ends_with("_trapdoor") && !name.ends_with("_fence_gate") {
                continue;
            }
            let powered = self.position_powered(x, y, z);
            let text = if powered { "true" } else { "false" };
            if prop_value(state, "open") != Some(text) || prop_value(state, "powered") != Some(text) {
                if let Some(new_state) = state_with_props(state, &[("open", text), ("powered", text)]) {
                    self.set_block_notify(x, y, z, new_state);
                }
            }
        }
        for (x, y, z) in repeaters {
            self.update_repeater(x, y, z);
        }
        for (x, y, z) in tnts {
            if self.position_powered(x, y, z) {
                self.prime_tnt(x, y, z);
            }
        }
    }

    /// Applies redstone power to the two halves of the door whose lower block
    /// is at (x, lower_y, z).
    fn update_door(&mut self, x: i32, lower_y: i32, z: i32) {
        let lower = self.world.get_block(x, lower_y, z);
        let Some(name) = data::block_name(lower) else { return };
        if !name.ends_with("_door") || prop_value(lower, "half") == Some("upper") {
            return;
        }
        let upper_y = lower_y + 1;
        let upper = self.world.get_block(x, upper_y, z);
        let powered = self.position_powered(x, lower_y, z) || self.position_powered(x, upper_y, z);
        let text = if powered { "true" } else { "false" };
        for (py, state) in [(lower_y, lower), (upper_y, upper)] {
            if data::block_name(state) != Some(name) {
                continue;
            }
            if prop_value(state, "open") == Some(text) && prop_value(state, "powered") == Some(text) {
                continue;
            }
            if let Some(new_state) = state_with_props(state, &[("open", text), ("powered", text)]) {
                self.set_block_notify(x, py, z, new_state);
            }
        }
    }

    /// Current `power` property of a redstone wire block (0 when not wire).
    fn wire_power_at(&self, x: i32, y: i32, z: i32) -> u8 {
        let state = self.world.get_block(x, y, z);
        let (Some(name), Some((_, props))) = (data::block_name(state), data::block_state_info(state)) else { return 0 };
        if name != "minecraft:redstone_wire" {
            return 0;
        }
        props
            .split(',')
            .find_map(|pair| pair.strip_prefix("power=").and_then(|value| value.parse::<u8>().ok()))
            .unwrap_or(0)
    }

    /// Redstone wire state with connections toward adjacent wires/components
    /// and the given power level.
    fn wire_state(&self, x: i32, y: i32, z: i32, power: u8) -> u32 {
        let links = |dx: i32, dz: i32| -> &'static str {
            let state = self.world.get_block(x + dx, y, z + dz);
            let Some(name) = data::block_name(state) else { return "none" };
            if name == "minecraft:redstone_wire" || self.source_power_to(x + dx, y, z + dz, x, y, z) > 0 {
                return "side";
            }
            if name.ends_with("_button") || name.ends_with("_pressure_plate") {
                return "side";
            }
            match name {
                "minecraft:redstone_lamp"
                | "minecraft:lever"
                | "minecraft:repeater"
                | "minecraft:comparator"
                | "minecraft:observer"
                | "minecraft:piston"
                | "minecraft:sticky_piston"
                | "minecraft:note_block"
                | "minecraft:tripwire_hook"
                | "minecraft:target"
                | "minecraft:daylight_detector"
                | "minecraft:dispenser"
                | "minecraft:dropper"
                | "minecraft:hopper"
                | "minecraft:powered_rail"
                | "minecraft:detector_rail"
                | "minecraft:activator_rail"
                | "minecraft:sculk_sensor"
                | "minecraft:calibrated_sculk_sensor"
                | "minecraft:crafter"
                | "minecraft:copper_bulb"
                | "minecraft:waxed_copper_bulb" => "side",
                _ => "none",
            }
        };
        let power_text = power.to_string();
        data::block_state(
            "minecraft:redstone_wire",
            &[
                ("north", links(0, -1)),
                ("south", links(0, 1)),
                ("west", links(-1, 0)),
                ("east", links(1, 0)),
                ("power", power_text.as_str()),
            ],
        )
        .unwrap_or_else(|| self.world.get_block(x, y, z))
    }

    /// Recomputes redstone wire power (connected component BFS) and redstone
    /// lamps around a block change.
    fn redstone_update_around(&mut self, x: i32, y: i32, z: i32) {
        let neighbors = [(1, 0, 0), (-1, 0, 0), (0, 1, 0), (0, -1, 0), (0, 0, 1), (0, 0, -1)];
        // Connected wire component(s) touching the changed position.
        let mut component: HashSet<(i32, i32, i32)> = HashSet::new();
        let mut stack: Vec<(i32, i32, i32)> = Vec::new();
        let consider = |sx: i32, sy: i32, sz: i32, stack: &mut Vec<(i32, i32, i32)>, component: &HashSet<(i32, i32, i32)>| {
            let p = (sx, sy, sz);
            if !component.contains(&p)
                && data::block_name(self.world.get_block(sx, sy, sz)) == Some("minecraft:redstone_wire")
            {
                stack.push(p);
            }
        };
        consider(x, y, z, &mut stack, &component);
        for (dx, dy, dz) in neighbors {
            consider(x + dx, y + dy, z + dz, &mut stack, &component);
        }
        while let Some(p) = stack.pop() {
            if !component.insert(p) {
                continue;
            }
            for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                let (nx, ny, nz) = (p.0 + dx, p.1, p.2 + dz);
                if !component.contains(&(nx, ny, nz))
                    && data::block_name(self.world.get_block(nx, ny, nz)) == Some("minecraft:redstone_wire")
                {
                    stack.push((nx, ny, nz));
                }
            }
        }
        // Lamps next to the changed block or next to any wire of the component.
        let mut lamps: HashSet<(i32, i32, i32)> = HashSet::new();
        let mut lamp_candidates = vec![(x, y, z)];
        for (dx, dy, dz) in neighbors {
            lamp_candidates.push((x + dx, y + dy, z + dz));
        }
        for &p in &component {
            for (dx, dy, dz) in neighbors {
                lamp_candidates.push((p.0 + dx, p.1 + dy, p.2 + dz));
            }
        }
        for p in lamp_candidates {
            if data::block_name(self.world.get_block(p.0, p.1, p.2)) == Some("minecraft:redstone_lamp") {
                lamps.insert(p);
            }
        }
        if !component.is_empty() {
            // Multi-source widest-path search: wire next to a power source gets
            // 15, every further wire loses one level down to 0.
            let mut power: HashMap<(i32, i32, i32), u8> = HashMap::new();
            let mut queue: BinaryHeap<(u8, i32, i32, i32)> = BinaryHeap::new();
            for &p in &component {
                let mut source = 0u8;
                for (dx, dy, dz) in neighbors {
                    source = source.max(self.source_power_to(p.0 + dx, p.1 + dy, p.2 + dz, p.0, p.1, p.2));
                }
                if source > 0 {
                    queue.push((source, p.0, p.1, p.2));
                }
            }
            while let Some((level, px, py, pz)) = queue.pop() {
                let p = (px, py, pz);
                if power.get(&p).map(|d| *d >= level).unwrap_or(false) {
                    continue;
                }
                power.insert(p, level);
                if level <= 1 {
                    continue;
                }
                for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                    let n = (px + dx, py, pz + dz);
                    if component.contains(&n) && power.get(&n).map(|d| *d < level - 1).unwrap_or(true) {
                        queue.push((level - 1, n.0, n.1, n.2));
                    }
                }
            }
            for &p in &component {
                let level = power.get(&p).copied().unwrap_or(0);
                let old_state = self.world.get_block(p.0, p.1, p.2);
                let new_state = self.wire_state(p.0, p.1, p.2, level);
                if new_state != old_state && self.world.set_block(p.0, p.1, p.2, new_state) {
                    self.metrics.block_changes += 1;
                    self.broadcast_packet(&Clientbound::BlockUpdate { x: p.0, y: p.1, z: p.2, state: new_state as i32 });
                }
            }
        }
        for &p in &lamps {
            let desired = self.redstone_lamp_powered(p.0, p.1, p.2);
            let old_state = self.world.get_block(p.0, p.1, p.2);
            let Some((name, props)) = data::block_state_info(old_state) else { continue };
            if name != "minecraft:redstone_lamp" || props.contains("lit=true") == desired {
                continue;
            }
            let lit = if desired { "true" } else { "false" };
            if let Some(new_state) = data::block_state("minecraft:redstone_lamp", &[("lit", lit)]) {
                if self.world.set_block(p.0, p.1, p.2, new_state) {
                    self.metrics.block_changes += 1;
                    self.broadcast_packet(&Clientbound::BlockUpdate { x: p.0, y: p.1, z: p.2, state: new_state as i32 });
                    self.mark_light_dirty(p.0, p.2);
                }
            }
        }
        // Mechanical blocks (doors, trapdoors, fence gates, repeaters, TNT)
        // next to the changed position, any wire of the component or a lamp.
        let mut affected: HashSet<(i32, i32, i32)> = HashSet::new();
        let mut add_around = |px: i32, py: i32, pz: i32| {
            affected.insert((px, py, pz));
            for (dx, dy, dz) in neighbors {
                affected.insert((px + dx, py + dy, pz + dz));
            }
        };
        add_around(x, y, z);
        for &p in &component {
            add_around(p.0, p.1, p.2);
        }
        for &p in &lamps {
            add_around(p.0, p.1, p.2);
        }
        drop(add_around);
        self.update_mechanical_at(&affected);
    }

    /// A redstone lamp lights when a neighbouring block is a power source or a
    /// wire with power > 0.
    fn redstone_lamp_powered(&self, x: i32, y: i32, z: i32) -> bool {
        for (dx, dy, dz) in [(1, 0, 0), (-1, 0, 0), (0, 1, 0), (0, -1, 0), (0, 0, 1), (0, 0, -1)] {
            let (nx, ny, nz) = (x + dx, y + dy, z + dz);
            if self.source_power_to(nx, ny, nz, x, y, z) > 0 {
                return true;
            }
            if self.wire_power_at(nx, ny, nz) > 0 {
                return true;
            }
        }
        false
    }

    // -----------------------------------------------------------------------
    // Commands
    // -----------------------------------------------------------------------

    // -----------------------------------------------------------------------
    // Combat, death, respawn and dropped items
    // -----------------------------------------------------------------------

    fn next_entity(&mut self) -> i32 {
        let id = self.next_entity_id;
        self.next_entity_id = if id == i32::MAX { 1 } else { id + 1 };
        id
    }

    /// Spawns a dropped item entity and sends it to every player.
    fn spawn_item(&mut self, item: ItemStack, x: f64, y: f64, z: f64, vx: f64, vy: f64, vz: f64) {
        if item.is_empty() {
            return;
        }
        let entity_id = self.next_entity();
        let uuid = Uuid::from_i128(rand::random());
        let entity = ItemEntity { item, x, y, z, vx, vy, vz, age: 0, pickup_delay: 5 };
        self.entities.insert(entity_id, entity);
        self.broadcast_item_add(entity_id, uuid, item, x, y, z, [vx, vy, vz]);
    }

    /// Announces an item entity to every client.
    fn broadcast_item_add(&mut self, entity_id: i32, uuid: Uuid, item: ItemStack, x: f64, y: f64, z: f64, velocity: [f64; 3]) {
        self.broadcast_packet(&Clientbound::BundleDelimiter);
        self.broadcast_packet(&Clientbound::AddEntity {
            entity_id,
            uuid,
            entity_type: data::entity_type_id("minecraft:item").unwrap_or(72),
            x,
            y,
            z,
            velocity,
            yaw: 0.0,
            pitch: 0.0,
            head_yaw: 0.0,
            data: 0,
        });
        self.broadcast_packet(&Clientbound::SetEntityData {
            entity_id,
            metadata: vec![MetadataEntry { index: 8, value: MetadataValue::Slot(item) }],
        });
        self.broadcast_packet(&Clientbound::BundleDelimiter);
    }

    fn is_night(&self) -> bool {
        (13000..=23000).contains(&self.day_time())
    }

    /// Damage dealt by a hostile mob on the current difficulty.
    fn hostile_damage(&self, base: f32) -> f32 {
        match self.difficulty {
            0 => 0.0,
            1 => (base * 0.66).max(1.0),
            3 => base * 1.5,
            _ => base,
        }
    }

    /// Serializes every live mob and item entity into chunk NBT compounds.
    /// Chunks whose saved entities were handed to the simulation get an entry
    /// even when they hold none any more (clearing dead entities on disk);
    /// chunks not loaded yet keep their saved list untouched. A chunk that
    /// received live entities before its saved ones were loaded is loaded
    /// first so both are merged.
    fn entity_tags_by_chunk(&mut self) -> HashMap<(i32, i32), Vec<Tag>> {
        let mut live_keys: Vec<(i32, i32)> = self
            .mobs
            .values()
            .map(|m| ((m.x.floor() as i32) >> 4, (m.z.floor() as i32) >> 4))
            .chain(self.entities.values().map(|e| ((e.x.floor() as i32) >> 4, (e.z.floor() as i32) >> 4)))
            .collect();
        live_keys.sort_unstable();
        live_keys.dedup();
        for key in live_keys {
            if !self.entity_chunks_loaded.contains(&key) && self.world.is_chunk_loaded(key.0, key.1) {
                self.load_chunk_entities(key.0, key.1);
            }
        }
        let mut map: HashMap<(i32, i32), Vec<Tag>> = HashMap::new();
        for &key in &self.entity_chunks_loaded {
            if self.world.is_chunk_loaded(key.0, key.1) {
                map.entry(key).or_default();
            }
        }
        for mob in self.mobs.values() {
            let key = ((mob.x.floor() as i32) >> 4, (mob.z.floor() as i32) >> 4);
            let mut c = Compound::new();
            c.insert("id", Tag::String(mob.kind.id.to_string()));
            c.insert("Pos", Tag::List(vec![Tag::Double(mob.x), Tag::Double(mob.y), Tag::Double(mob.z)]));
            c.insert("Motion", Tag::List(vec![Tag::Double(0.0), Tag::Double(0.0), Tag::Double(0.0)]));
            c.insert("Rotation", Tag::List(vec![Tag::Float(mob.yaw), Tag::Float(0.0)]));
            c.insert("Health", Tag::Float(mob.health));
            c.insert("UUID", uuid_tag(&mob.uuid));
            c.insert("OnGround", Tag::Byte(1));
            map.entry(key).or_default().push(Tag::Compound(c));
        }
        for e in self.entities.values() {
            let Some(name) = data::item_name(e.item.item_id) else { continue };
            let key = ((e.x.floor() as i32) >> 4, (e.z.floor() as i32) >> 4);
            let mut item = Compound::new();
            item.insert("id", Tag::String(name.to_string()));
            item.insert("count", Tag::Int(e.item.count));
            let mut c = Compound::new();
            c.insert("id", Tag::String("minecraft:item".into()));
            c.insert("Pos", Tag::List(vec![Tag::Double(e.x), Tag::Double(e.y), Tag::Double(e.z)]));
            c.insert("Motion", Tag::List(vec![Tag::Double(e.vx), Tag::Double(e.vy), Tag::Double(e.vz)]));
            c.insert("Rotation", Tag::List(vec![Tag::Float(0.0), Tag::Float(0.0)]));
            c.insert("Age", Tag::Short(e.age.clamp(0, i16::MAX as i32) as i16));
            c.insert("PickupDelay", Tag::Short(e.pickup_delay.clamp(0, i16::MAX as i32) as i16));
            c.insert("Item", Tag::Compound(item));
            map.entry(key).or_default().push(Tag::Compound(c));
        }
        map
    }

    fn handle_attack(&mut self, conn: u64, target_eid: i32) {
        let Some((ax, ay, az, attacker, gamemode)) = self.players.get(&conn).map(|p| (p.x, p.y, p.z, p.name.clone(), p.gamemode)) else { return };
        if gamemode == 3 {
            return;
        }
        // Player target.
        let target = self
            .players
            .iter()
            .find(|(_, p)| p.entity_id == target_eid && !p.dead)
            .map(|(c, p)| (*c, p.x, p.y, p.z));
        if let Some((tconn, tx, ty, tz)) = target {
            if tconn == conn || !self.rule("pvp") {
                return;
            }
            let d2 = (tx - ax).powi(2) + (ty - ay).powi(2) + (tz - az).powi(2);
            if d2 > 16.0 {
                return;
            }
            let cause = format!("was slain by {}", attacker);
            self.damage_player(tconn, 4.0, &cause, false);
            return;
        }
        // Passive mob target: fixed 2 hearts per hit.
        let Some((mx, my, mz, kind, health)) = self.mobs.get(&target_eid).map(|m| (m.x, m.y, m.z, m.kind, m.health)) else { return };
        let d2 = (mx - ax).powi(2) + (my - ay).powi(2) + (mz - az).powi(2);
        if d2 > 16.0 {
            return;
        }
        let new_health = health - 4.0;
        if new_health > 0.0 {
            if let Some(mob) = self.mobs.get_mut(&target_eid) {
                mob.health = new_health;
            }
            self.broadcast_packet(&Clientbound::SetEntityData {
                entity_id: target_eid,
                metadata: vec![MetadataEntry::health(new_health)],
            });
            self.broadcast_packet(&Clientbound::EntityEvent { entity_id: target_eid, status: 2 });
            return;
        }
        self.mobs.remove(&target_eid);
        self.broadcast_packet(&Clientbound::EntityEvent { entity_id: target_eid, status: 3 });
        self.remove_mob_entity(target_eid);
        for (item_name, count) in kind.drops {
            if let Some(item_id) = data::item_id(item_name) {
                let vx = (rand::random::<f64>() - 0.5) * 0.3;
                let vz = (rand::random::<f64>() - 0.5) * 0.3;
                self.spawn_item(ItemStack::new(item_id, *count), mx, my + 0.4, mz, vx, 0.2, vz);
            }
        }
    }

    /// Applies damage in survival/adventure. At zero health the player dies,
    /// drops the inventory as item entities and waits for a respawn request.
    fn damage_player(&mut self, conn: u64, amount: f32, cause: &str, force: bool) {
        let Some(p) = self.players.get(&conn) else { return };
        if p.dead || p.health <= 0.0 || (!force && (p.gamemode == 1 || p.gamemode == 3)) {
            return;
        }
        let (name, entity_id, x, y, z, health, food, saturation) =
            (p.name.clone(), p.entity_id, p.x, p.y, p.z, p.health, p.food, p.saturation);
        let new_health = (health - amount).max(0.0);
        if new_health > 0.0 {
            if let Some(p) = self.players.get_mut(&conn) {
                p.health = new_health;
            }
            self.queue_packet(conn, &Clientbound::SetHealth { health: new_health, food, saturation });
            self.broadcast_packet(&Clientbound::SetEntityData {
                entity_id,
                metadata: vec![MetadataEntry::health(new_health)],
            });
            self.broadcast_packet(&Clientbound::EntityEvent { entity_id, status: 2 });
            return;
        }
        let mut drops = Vec::new();
        if let Some(menu) = self.menus.remove(&conn) {
            if menu.kind != MenuKind::Inventory {
                self.queue_packet(conn, &Clientbound::ContainerClose { window_id: menu.window_id });
            }
            for stack in menu.grid.into_iter().chain(std::iter::once(menu.carried)) {
                if !stack.is_empty() {
                    drops.push(stack);
                }
            }
        }
        let keep_inventory = self.rule("keepInventory");
        if let Some(p) = self.players.get_mut(&conn) {
            p.health = 0.0;
            p.dead = true;
            p.fall_distance = 0.0;
            if p.gamemode == 0 {
                if !keep_inventory {
                    for slot in 0..p.inventory.len() {
                        let item = std::mem::replace(&mut p.inventory[slot], ItemStack::EMPTY);
                        if !item.is_empty() {
                            drops.push(item);
                        }
                    }
                }
            } else if !keep_inventory {
                for slot in 0..p.inventory.len() {
                    p.inventory[slot] = ItemStack::EMPTY;
                }
            }
        }
        self.sync_inventory(conn);
        self.queue_packet(conn, &Clientbound::SetHealth { health: 0.0, food: 0, saturation: 0.0 });
        self.broadcast_packet(&Clientbound::EntityEvent { entity_id, status: 3 });
        self.broadcast_packet(&Clientbound::SetEntityData {
            entity_id,
            metadata: vec![MetadataEntry::health(0.0)],
        });
        let text = format!("{} {}", name, cause);
        self.queue_packet(conn, &Clientbound::PlayerCombatKill { player_id: entity_id, message: Tag::String(text.clone()) });
        self.broadcast_system(&text);
        for (i, item) in drops.into_iter().enumerate() {
            let vx = (rand::random::<f64>() - 0.5) * 0.3;
            let vz = (rand::random::<f64>() - 0.5) * 0.3;
            self.spawn_item(item, x + (i as f64 % 3.0 - 1.0) * 0.15, y + 0.5, z, vx, 0.2, vz);
        }
    }

    /// Handles `Client Command` action 0 (perform respawn).
    fn respawn_player(&mut self, conn: u64) {
        let Some((entity_id, gamemode, dead)) = self.players.get(&conn).map(|p| (p.entity_id, p.gamemode, p.dead)) else { return };
        if !dead {
            return; // only dead players may respawn (blocks Client Command abuse)
        }
        let (sx, sy, sz) = (self.spawn.0 as f64 + 0.5, self.spawn.1 as f64, self.spawn.2 as f64 + 0.5);
        let (scx, scz) = ((sx.floor() as i32) >> 4, (sz.floor() as i32) >> 4);
        if let Some(p) = self.players.get_mut(&conn) {
            p.dead = false;
            p.health = 20.0;
            p.food = 20;
            p.saturation = 5.0;
            p.fall_distance = 0.0;
            p.x = sx;
            p.y = sy;
            p.z = sz;
            p.on_ground = true;
            p.sent_chunks.clear();
            p.chunk_queue.clear();
            p.unacked_batches = 0;
            p.known_mobs.clear();
            p.center = (scx, scz);
        }
        self.queue_packet(
            conn,
            &Clientbound::Respawn {
                dimension_type: 0,
                dimension: "minecraft:overworld".into(),
                hashed_seed: self.world.seed,
                gamemode,
                previous_gamemode: None,
                is_debug: false,
                is_flat: self.world.is_flat(),
                death_location: None,
                portal_cooldown: 0,
                sea_level: -63,
                data_kept: 0x03,
            },
        );
        self.queue_packet(
            conn,
            &Clientbound::SetDefaultSpawnPosition {
                dimension: "minecraft:overworld".into(),
                x: self.spawn.0,
                y: self.spawn.1,
                z: self.spawn.2,
                yaw: 0.0,
                pitch: 0.0,
            },
        );
        self.queue_packet(
            conn,
            &Clientbound::PlayerAbilities {
                flags: Self::abilities_flags(gamemode, false),
                flying_speed: 0.05,
                fov: 0.1,
            },
        );
        self.next_teleport_id = self.next_teleport_id.wrapping_add(1);
        let teleport_id = self.next_teleport_id;
        if let Some(p) = self.players.get_mut(&conn) {
            p.teleport_id = teleport_id;
        }
        self.queue_packet(
            conn,
            &Clientbound::PlayerPosition { teleport_id, x: sx, y: sy, z: sz, vx: 0.0, vy: 0.0, vz: 0.0, yaw: 0.0, pitch: 0.0, flags: 0 },
        );
        self.queue_packet(conn, &Clientbound::SetHealth { health: 20.0, food: 20, saturation: 5.0 });
        self.sync_inventory(conn);
        self.queue_packet(conn, &Clientbound::SetEntityData {
            entity_id,
            metadata: vec![MetadataEntry::health(20.0)],
        });
        self.queue_packet(conn, &Clientbound::UpdateAttributes { entity_id, attributes: self.player_attributes() });
        // Other players must see the respawned player at the spawn point and
        // at full health even if the respawned player does not move.
        let others: Vec<u64> = self.players.keys().copied().filter(|c| *c != conn).collect();
        for other in others {
            self.queue_packet(other, &Clientbound::TeleportEntity { entity_id, x: sx, y: sy, z: sz, yaw: 0.0, pitch: 0.0, on_ground: true });
            self.queue_packet(other, &Clientbound::SetEntityData {
                entity_id,
                metadata: vec![MetadataEntry::health(20.0)],
            });
        }
        self.send_view_chunks(conn, scx, scz, Some((scx, scz)));
        self.resend_entities_to(conn);
    }

    /// Re-sends nearby entities to a respawned player: the client resets its
    /// level on `Respawn`, so other players, mobs and dropped items must be
    /// announced again (the known mob set is rebuilt at the same time).
    fn resend_entities_to(&mut self, conn: u64) {
        let ids = self.world.ids.clone();
        let others: Vec<u64> = self.players.keys().copied().filter(|c| *c != conn).collect();
        for other in others {
            let Some(p) = self.players.get(&other) else { continue };
            let (uuid, eid, ox, oy, oz, oyaw, opitch, ohealth) = (p.uuid, p.entity_id, p.x, p.y, p.z, p.yaw, p.pitch, p.health);
            self.queue_packet(conn, &Clientbound::BundleDelimiter);
            self.queue_packet(
                conn,
                &Clientbound::AddEntity {
                    entity_id: eid,
                    uuid,
                    entity_type: ids.player_entity_type,
                    x: ox,
                    y: oy,
                    z: oz,
                    velocity: [0.0; 3],
                    yaw: oyaw,
                    pitch: opitch,
                    head_yaw: oyaw,
                    data: 0,
                },
            );
            self.queue_packet(conn, &Clientbound::SetEntityData { entity_id: eid, metadata: vec![MetadataEntry::health(ohealth)] });
            self.queue_packet(conn, &Clientbound::UpdateAttributes { entity_id: eid, attributes: self.player_attributes() });
            self.queue_packet(conn, &Clientbound::BundleDelimiter);
        }
        let Some((px, pz)) = self.players.get(&conn).map(|p| (p.x, p.z)) else { return };
        let mob_ids: Vec<i32> = self.mobs.keys().copied().collect();
        let mut known: HashSet<i32> = HashSet::new();
        for eid in mob_ids {
            let packets = self.mobs.get(&eid).and_then(|mob| {
                if (mob.x - px).powi(2) + (mob.z - pz).powi(2) <= 128.0 * 128.0 {
                    Some(self.mob_spawn_packets(mob))
                } else {
                    None
                }
            });
            if let Some(packets) = packets {
                for packet in packets {
                    self.queue_packet(conn, &packet);
                }
                known.insert(eid);
            }
        }
        if let Some(p) = self.players.get_mut(&conn) {
            p.known_mobs = known;
        }
        let near_items: Vec<(i32, Uuid, ItemStack, f64, f64, f64, [f64; 3])> = self
            .entities
            .iter()
            .filter(|(_, e)| (e.x - px).powi(2) + (e.z - pz).powi(2) <= 128.0 * 128.0)
            .map(|(eid, e)| (*eid, Uuid::from_i128(rand::random()), e.item, e.x, e.y, e.z, [e.vx, e.vy, e.vz]))
            .collect();
        let item_type = data::entity_type_id("minecraft:item").unwrap_or(72);
        for (eid, uuid, item, x, y, z, velocity) in near_items {
            self.queue_packet(conn, &Clientbound::BundleDelimiter);
            self.queue_packet(
                conn,
                &Clientbound::AddEntity {
                    entity_id: eid,
                    uuid,
                    entity_type: item_type,
                    x,
                    y,
                    z,
                    velocity,
                    yaw: 0.0,
                    pitch: 0.0,
                    head_yaw: 0.0,
                    data: 0,
                },
            );
            self.queue_packet(
                conn,
                &Clientbound::SetEntityData {
                    entity_id: eid,
                    metadata: vec![MetadataEntry { index: 8, value: MetadataValue::Slot(item) }],
                },
            );
            self.queue_packet(conn, &Clientbound::BundleDelimiter);
        }
    }

    /// Maximum stack size for an item (simplified: 64 for blocks and
    /// materials, 16 for throwables, 1 for tools, armour and containers).
    fn max_stack_size(item_id: i32) -> i32 {
        containers::max_stack_size(item_id)
    }

    /// Adds items to a player's inventory (hotbar first, then main inventory).
    /// Returns the part that did not fit.
    fn add_to_inventory(&mut self, conn: u64, mut item: ItemStack) -> ItemStack {
        if item.is_empty() {
            return item;
        }
        let Some(p) = self.players.get_mut(&conn) else { return item };
        let max = Self::max_stack_size(item.item_id);
        let mut order: Vec<usize> = (36..45).collect();
        order.extend(9..36);
        order.extend(0..9);
        for &slot in &order {
            let stack = &mut p.inventory[slot];
            if stack.item_id == item.item_id && stack.count < max {
                let add = (max - stack.count).min(item.count);
                stack.count += add;
                item.count -= add;
                if item.count <= 0 {
                    return ItemStack::EMPTY;
                }
            }
        }
        for &slot in &order {
            let stack = &mut p.inventory[slot];
            if stack.is_empty() && item.count > 0 {
                let add = max.min(item.count);
                *stack = ItemStack::new(item.item_id, add);
                item.count -= add;
                if item.count <= 0 {
                    return ItemStack::EMPTY;
                }
            }
        }
        item
    }

    // -----------------------------------------------------------------------
    // Passive mobs
    // -----------------------------------------------------------------------

    fn mob_attributes(&self, kind: &MobKind) -> Vec<(i32, f64)> {
        let ids = &self.world.ids;
        vec![(ids.attr_max_health, kind.health as f64), (ids.attr_movement_speed, 0.2)]
    }

    fn mob_spawn_packets(&self, mob: &Mob) -> Vec<Clientbound> {
        let entity_type = data::entity_type_id(mob.kind.id).unwrap_or(0);
        vec![
            Clientbound::BundleDelimiter,
            Clientbound::AddEntity {
                entity_id: mob.entity_id,
                uuid: mob.uuid,
                entity_type,
                x: mob.x,
                y: mob.y,
                z: mob.z,
                velocity: [0.0; 3],
                yaw: mob.yaw,
                pitch: 0.0,
                head_yaw: mob.yaw,
                data: 0,
            },
            Clientbound::SetEntityData { entity_id: mob.entity_id, metadata: vec![MetadataEntry::health(mob.health)] },
            Clientbound::UpdateAttributes { entity_id: mob.entity_id, attributes: self.mob_attributes(mob.kind) },
            Clientbound::BundleDelimiter,
        ]
    }

    /// Adds a mob and announces it to players within 128 blocks.
    fn spawn_mob(&mut self, kind: &'static MobKind, x: f64, y: f64, z: f64) -> i32 {
        let uuid = Uuid::from_i128(rand::random());
        self.spawn_mob_full(kind, x, y, z, rand::random::<f32>() * 360.0, kind.health, uuid)
    }

    /// Adds a mob with explicit position, yaw, health and UUID (used by
    /// natural spawning, `/summon` and loading saved entities).
    fn spawn_mob_full(
        &mut self,
        kind: &'static MobKind,
        x: f64,
        y: f64,
        z: f64,
        yaw: f32,
        health: f32,
        uuid: Uuid,
    ) -> i32 {
        let entity_id = self.next_entity();
        let mob = Mob {
            entity_id,
            kind,
            uuid,
            x,
            y,
            z,
            yaw,
            target_yaw: 0.0,
            health,
            walking: false,
            ai_timer: 20 + (rand::random::<u32>() % 60) as i32,
            attack_cooldown: 0,
            fuse: -1,
            burn_timer: 20,
        };
        let packets = self.mob_spawn_packets(&mob);
        let (mx, mz) = (mob.x, mob.z);
        self.mobs.insert(entity_id, mob);
        let viewers: Vec<u64> = self
            .players
            .iter()
            .filter(|(_, p)| (p.x - mx).powi(2) + (p.z - mz).powi(2) <= 128.0 * 128.0)
            .map(|(c, _)| *c)
            .collect();
        for viewer in viewers {
            for packet in &packets {
                self.queue_packet(viewer, packet);
            }
            if let Some(p) = self.players.get_mut(&viewer) {
                p.known_mobs.insert(entity_id);
            }
        }
        entity_id
    }

    /// Drops a dead mob's fixed loot at a position.
    fn drop_mob_drops(&mut self, kind: &'static MobKind, x: f64, y: f64, z: f64) {
        for (item_name, count) in kind.drops {
            if let Some(item_id) = data::item_id(item_name) {
                let vx = (rand::random::<f64>() - 0.5) * 0.3;
                let vz = (rand::random::<f64>() - 0.5) * 0.3;
                self.spawn_item(ItemStack::new(item_id, *count), x, y + 0.4, z, vx, 0.2, vz);
            }
        }
    }

    /// Turns the saved `entities` list of a loaded chunk into live mobs and
    /// item entities. Runs once per chunk load, before its entities are
    /// removed from memory again on chunk eviction.
    fn load_chunk_entities(&mut self, cx: i32, cz: i32) {
        if !self.world.is_chunk_loaded(cx, cz) || !self.entity_chunks_loaded.insert((cx, cz)) {
            return;
        }
        let list = self.world.take_chunk_entities(cx, cz);
        for c in list {
            let Some(id) = c.get_str("id").map(|s| s.to_string()) else { continue };
            let (mut x, mut y, mut z) = (0.0, 0.0, 0.0);
            if let Some(pos) = c.get("Pos").and_then(|t| t.as_list()) {
                if pos.len() == 3 {
                    x = tag_f64(&pos[0]).unwrap_or(0.0);
                    y = tag_f64(&pos[1]).unwrap_or(0.0);
                    z = tag_f64(&pos[2]).unwrap_or(0.0);
                }
            }
            if !x.is_finite() || !y.is_finite() || !z.is_finite() {
                continue;
            }
            let yaw = c
                .get("Rotation")
                .and_then(|t| t.as_list())
                .and_then(|l| l.first().and_then(tag_f32))
                .unwrap_or(0.0);
            let uuid = c.get("UUID").and_then(tag_uuid).unwrap_or_else(|| Uuid::from_i128(rand::random()));
            if id == "minecraft:item" {
                let Some(stack) = c.get_compound("Item") else { continue };
                let item_id = match stack.get("id") {
                    Some(Tag::String(name)) => data::item_id(name).unwrap_or(0),
                    Some(Tag::Int(id)) => *id,
                    _ => 0,
                };
                let count = stack.get_i32("count").or_else(|| stack.get_i32("Count")).unwrap_or(1);
                if item_id <= 0 || count <= 0 {
                    continue;
                }
                let age = c.get_i32("Age").unwrap_or(0).max(0);
                let pickup_delay = c.get_i32("PickupDelay").unwrap_or(0).max(0);
                let motion = c.get("Motion").and_then(|t| t.as_list());
                let (vx, vy, vz) = match motion {
                    Some(m) if m.len() == 3 => (
                        tag_f64(&m[0]).unwrap_or(0.0).clamp(-1.0, 1.0),
                        tag_f64(&m[1]).unwrap_or(0.0).clamp(-1.0, 1.0),
                        tag_f64(&m[2]).unwrap_or(0.0).clamp(-1.0, 1.0),
                    ),
                    _ => (0.0, 0.0, 0.0),
                };
                let eid = self.next_entity();
                let item = ItemStack::new(item_id, count.min(64));
                self.entities.insert(
                    eid,
                    ItemEntity { item, x, y, z, vx, vy, vz, age, pickup_delay },
                );
                self.broadcast_item_add(eid, uuid, item, x, y, z, [vx, vy, vz]);
                continue;
            }
            let Some(kind) = mobs::find_by_id(&id) else { continue };
            let health = c
                .get("Health")
                .and_then(tag_f32)
                .filter(|h| h.is_finite() && *h > 0.0)
                .unwrap_or(kind.health)
                .min(kind.health);
            self.spawn_mob_full(kind, x, y, z, yaw, health, uuid);
        }
    }

    /// Tells every player to forget a removed mob entity.
    fn remove_mob_entity(&mut self, eid: i32) {
        self.broadcast_packet(&Clientbound::RemoveEntities { entity_ids: vec![eid] });
        for p in self.players.values_mut() {
            p.known_mobs.remove(&eid);
        }
    }

    /// Sends spawn bundles for nearby mobs a player does not know yet (for
    /// example after walking toward a mob that was out of range at join) and
    /// removes mobs that moved far away.
    fn refresh_mob_visibility(&mut self) {
        let conns: Vec<u64> = self.players.keys().copied().collect();
        for conn in conns {
            let Some((px, pz)) = self.players.get(&conn).map(|p| (p.x, p.z)) else { continue };
            let known: HashSet<i32> = self.players.get(&conn).map(|p| p.known_mobs.clone()).unwrap_or_default();
            let mut to_add: Vec<i32> = Vec::new();
            let mut to_remove: Vec<i32> = Vec::new();
            for (eid, mob) in &self.mobs {
                let d2 = (mob.x - px).powi(2) + (mob.z - pz).powi(2);
                if !known.contains(eid) && d2 <= 128.0 * 128.0 {
                    to_add.push(*eid);
                } else if known.contains(eid) && d2 > 140.0 * 140.0 {
                    to_remove.push(*eid);
                }
            }
            for eid in &to_add {
                if let Some(mob) = self.mobs.get(eid) {
                    let packets = self.mob_spawn_packets(mob);
                    for packet in packets {
                        self.queue_packet(conn, &packet);
                    }
                }
            }
            if !to_remove.is_empty() {
                self.queue_packet(conn, &Clientbound::RemoveEntities { entity_ids: to_remove.clone() });
            }
            if let Some(p) = self.players.get_mut(&conn) {
                for eid in to_add {
                    p.known_mobs.insert(eid);
                }
                for eid in &to_remove {
                    p.known_mobs.remove(eid);
                }
            }
        }
    }

    fn tick_mobs(&mut self) {
        if self.difficulty == 0 {
            // Peaceful difficulty removes hostile mobs.
            let hostiles: Vec<i32> = self.mobs.iter().filter(|(_, m)| m.kind.hostile).map(|(id, _)| *id).collect();
            for eid in hostiles {
                self.mobs.remove(&eid);
                self.remove_mob_entity(eid);
            }
        }
        if self.config.spawn_passive_mobs && self.rule("doMobSpawning") && !self.players.is_empty() {
            self.mob_spawn_timer += 1;
            if self.mob_spawn_timer >= 60 {
                self.mob_spawn_timer = 0;
                self.try_spawn_passive_mob();
            }
        }
        if self.rule("doMobSpawning") && self.difficulty != 0 && !self.players.is_empty() {
            self.hostile_spawn_timer += 1;
            if self.hostile_spawn_timer >= 20 {
                self.hostile_spawn_timer = 0;
                self.try_spawn_hostile_mob();
            }
        }
        let ids: Vec<i32> = self.mobs.keys().copied().collect();
        for eid in ids {
            self.tick_mob(eid);
        }
        self.tick_arrows();
    }

    fn solid_spawn_ground(state: u32) -> bool {
        match data::block_name(state) {
            Some(name) => {
                !matches!(
                    name,
                    "minecraft:water"
                        | "minecraft:lava"
                        | "minecraft:ice"
                        | "minecraft:packed_ice"
                        | "minecraft:glass"
                        | "minecraft:glass_pane"
                        | "minecraft:barrier"
                ) && !name.ends_with("_leaves")
                    && lighting::opacity(state) >= 15
            }
            None => false,
        }
    }

    fn walkable_ground(state: u32) -> bool {
        matches!(
            data::block_name(state),
            Some(
                "minecraft:grass_block"
                    | "minecraft:dirt"
                    | "minecraft:coarse_dirt"
                    | "minecraft:rooted_dirt"
                    | "minecraft:podzol"
                    | "minecraft:sand"
                    | "minecraft:red_sand"
                    | "minecraft:gravel"
                    | "minecraft:stone"
                    | "minecraft:granite"
                    | "minecraft:diorite"
                    | "minecraft:andesite"
                    | "minecraft:tuff"
                    | "minecraft:deepslate"
                    | "minecraft:cobblestone"
                    | "minecraft:cobbled_deepslate"
                    | "minecraft:calcite"
                    | "minecraft:sandstone"
                    | "minecraft:oak_log"
                    | "minecraft:birch_log"
                    | "minecraft:spruce_log"
                    | "minecraft:oak_planks"
                    | "minecraft:snow_block"
                    | "minecraft:moss_block"
                    | "minecraft:mud"
                    | "minecraft:farmland"
                    | "minecraft:terracotta"
            )
        )
    }

    /// Tries to place one hostile mob on solid ground in darkness 24..48
    /// blocks from a random player (caves in the day, surface at night).
    fn try_spawn_hostile_mob(&mut self) {
        let hostiles = self.mobs.values().filter(|m| m.kind.hostile).count();
        if hostiles >= 20 {
            return;
        }
        let players: Vec<u64> = self
            .players
            .iter()
            .filter(|(_, p)| !p.dead && p.gamemode != 3)
            .map(|(c, _)| *c)
            .collect();
        if players.is_empty() {
            return;
        }
        for _ in 0..4 {
            let Some(p) = self.players.get(&players[rand::random::<usize>() % players.len()]) else { continue };
            let (px, py, pz) = (p.x, p.y, p.z);
            let angle = rand::random::<f64>() * std::f64::consts::TAU;
            let dist = 24.0 + rand::random::<f64>() * 24.0;
            let x = (px + angle.cos() * dist).floor() as i32;
            let z = (pz + angle.sin() * dist).floor() as i32;
            let y_start = (py + (rand::random::<f64>() - 0.5) * 48.0)
                .clamp(MIN_Y as f64 + 2.0, MAX_Y as f64 - 2.0) as i32;
            let Some((gy, ground)) = self.world.ground_below(x, z, y_start) else { continue };
            if gy <= MIN_Y || gy >= MAX_Y - 2 || !Self::solid_spawn_ground(ground) {
                continue;
            }
            let above = self.world.get_block(x, gy + 1, z);
            let above2 = self.world.get_block(x, gy + 2, z);
            if lighting::opacity(above) >= 15 || lighting::opacity(above2) >= 15 {
                continue;
            }
            let (sky, block) = self.world.light_levels(x, gy + 1, z);
            let day_sky = if self.is_night() { 0 } else { sky };
            if block > 7 || day_sky > 7 {
                continue;
            }
            let roll = rand::random::<u32>() % 100;
            let kind = if roll < 35 {
                &mobs::ZOMBIE
            } else if roll < 60 {
                &mobs::SKELETON
            } else if roll < 85 {
                &mobs::CREEPER
            } else {
                &mobs::SPIDER
            };
            self.spawn_mob(kind, x as f64 + 0.5, gy as f64 + 1.0, z as f64 + 0.5);
            return;
        }
    }

    /// Nearest living, non-spectator player within `range` blocks.
    fn nearest_player(&self, x: f64, y: f64, z: f64, range: f64) -> Option<(u64, f64, f64, f64)> {
        self.players
            .iter()
            .filter(|(_, p)| !p.dead && p.gamemode != 3)
            .filter_map(|(c, p)| {
                let d2 = (p.x - x).powi(2) + (p.y - y).powi(2) + (p.z - z).powi(2);
                if d2 <= range * range {
                    Some((*c, d2, p.x, p.y, p.z))
                } else {
                    None
                }
            })
            .min_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
            .map(|(c, _, x, y, z)| (c, x, y, z))
    }

    /// True when no opaque block lies between two points (stepped ray).
    fn has_line_of_sight(&self, from: (f64, f64, f64), to: (f64, f64, f64)) -> bool {
        let (dx, dy, dz) = (to.0 - from.0, to.1 - from.1, to.2 - from.2);
        let dist = (dx * dx + dy * dy + dz * dz).sqrt();
        if dist < 0.5 {
            return true;
        }
        let steps = (dist / 0.35).ceil() as i32;
        for i in 1..steps {
            let t = i as f64 / steps as f64;
            let x = (from.0 + dx * t).floor() as i32;
            let y = (from.1 + dy * t).floor() as i32;
            let z = (from.2 + dz * t).floor() as i32;
            if lighting::opacity(self.world.get_block(x, y, z)) >= 15 {
                return false;
            }
        }
        true
    }

    /// Gravity snapping for a mob: settles on the ground below it.
    fn move_mob_ground(&self, m: &mut Mob) {
        if let Some((gy, _)) = self.world.ground_below(m.x.floor() as i32, m.z.floor() as i32, m.y.ceil() as i32 + 1) {
            let ground = gy as f64 + 1.0;
            if m.y > ground + 1e-4 {
                m.y = (m.y - 0.35).max(ground);
            } else if m.y < ground {
                m.y = (m.y + 0.35).min(ground);
            }
        } else {
            m.y -= 0.35;
        }
    }

    /// Steps a mob horizontally toward `(dir_x, dir_z)` when the destination
    /// is walkable ground at most about one block above or below. Returns
    /// false when blocked (wall, water or drop).
    fn step_mob(&self, m: &mut Mob, dir_x: f64, dir_z: f64, speed: f64) -> bool {
        let len = (dir_x * dir_x + dir_z * dir_z).sqrt();
        if len < 1e-6 {
            return false;
        }
        let nx = m.x + dir_x / len * speed;
        let nz = m.z + dir_z / len * speed;
        let (bx, bz) = (nx.floor() as i32, nz.floor() as i32);
        match self.world.ground_below(bx, bz, m.y.ceil() as i32 + 2) {
            Some((gy, state)) => {
                let above = self.world.get_block(bx, gy + 1, bz);
                let wet = matches!(data::block_name(above), Some("minecraft:water") | Some("minecraft:lava"));
                let dy = (gy as f64 + 1.0) - m.y;
                if !Self::walkable_ground(state) || wet || dy.abs() > 1.2 {
                    false
                } else {
                    m.x = nx;
                    m.z = nz;
                    m.y = gy as f64 + 1.0;
                    true
                }
            }
            None => false,
        }
    }

    /// Fires an arrow from a skeleton toward a target.
    fn shoot_arrow(&mut self, from: (f64, f64, f64), to: (f64, f64, f64), base_damage: f32) {
        let dx = to.0 - from.0;
        let dy = (to.1 - 0.2) - from.1;
        let dz = to.2 - from.2;
        let dist = (dx * dx + dy * dy + dz * dz).sqrt().max(0.1);
        let speed = 0.85;
        let vx = dx / dist * speed + (rand::random::<f64>() - 0.5) * 0.02;
        let vy = dy / dist * speed + (rand::random::<f64>() - 0.5) * 0.02;
        let vz = dz / dist * speed + (rand::random::<f64>() - 0.5) * 0.02;
        let eid = self.next_entity();
        let uuid = Uuid::from_i128(rand::random());
        let damage = self.hostile_damage(base_damage);
        self.arrows.insert(
            eid,
            Arrow { x: from.0, y: from.1, z: from.2, vx, vy, vz, damage, age: 0 },
        );
        let arrow_type = data::entity_type_id("minecraft:arrow").unwrap_or(0);
        let yaw = (-dx).atan2(dz).to_degrees() as f32;
        let pitch = (-dy).atan2((dx * dx + dz * dz).sqrt()).to_degrees() as f32;
        self.broadcast_packet(&Clientbound::BundleDelimiter);
        self.broadcast_packet(&Clientbound::AddEntity {
            entity_id: eid,
            uuid,
            entity_type: arrow_type,
            x: from.0,
            y: from.1,
            z: from.2,
            velocity: [vx, vy, vz],
            yaw,
            pitch,
            head_yaw: yaw,
            data: 0,
        });
        self.broadcast_packet(&Clientbound::BundleDelimiter);
    }

    /// Per-tick arrow physics and player hit checks.
    fn tick_arrows(&mut self) {
        let ids: Vec<i32> = self.arrows.keys().copied().collect();
        for eid in ids {
            let Some(mut a) = self.arrows.remove(&eid) else { continue };
            a.age += 1;
            a.vy -= 0.05;
            a.x += a.vx;
            a.y += a.vy;
            a.z += a.vz;
            let mut remove = a.age > 200 || a.y < MIN_Y as f64 - 10.0;
            if !remove {
                let state = self.world.get_block(a.x.floor() as i32, a.y.floor() as i32, a.z.floor() as i32);
                let passable = matches!(
                    data::block_name(state),
                    Some(
                        "minecraft:air"
                            | "minecraft:cave_air"
                            | "minecraft:void_air"
                            | "minecraft:water"
                            | "minecraft:short_grass"
                            | "minecraft:tall_grass"
                            | "minecraft:fern"
                            | "minecraft:large_fern"
                            | "minecraft:dead_bush"
                            | "minecraft:seagrass"
                            | "minecraft:poppy"
                            | "minecraft:dandelion"
                    )
                );
                if !passable {
                    remove = true;
                }
            }
            if !remove {
                let conns: Vec<u64> = self.players.keys().copied().collect();
                for conn in conns {
                    let Some(p) = self.players.get(&conn) else { continue };
                    if p.dead || p.gamemode == 3 {
                        continue;
                    }
                    let d2 = (p.x - a.x).powi(2) + (p.y + 1.0 - a.y).powi(2) + (p.z - a.z).powi(2);
                    if d2 <= 0.6 * 0.6 {
                        self.damage_player(conn, a.damage, "was shot by Skeleton", false);
                        remove = true;
                        break;
                    }
                }
            }
            self.broadcast_packet(&Clientbound::TeleportEntity {
                entity_id: eid,
                x: a.x,
                y: a.y,
                z: a.z,
                yaw: 0.0,
                pitch: 0.0,
                on_ground: false,
            });
            if remove {
                self.broadcast_packet(&Clientbound::RemoveEntities { entity_ids: vec![eid] });
            } else {
                self.arrows.insert(eid, a);
            }
        }
    }

    /// Creeper explosion: breaks weak blocks in a radius, drops some items
    /// and damages nearby players with distance falloff.
    fn explode_at(&mut self, cx: f64, cy: f64, cz: f64, radius: f64) {
        let (bx, by, bz) = (cx.floor() as i32, cy.floor() as i32, cz.floor() as i32);
        let r = radius.ceil() as i32;
        let air = self.world.ids.air;
        let mut broken = Vec::new();
        for dy in -r..=r {
            for dz in -r..=r {
                for dx in -r..=r {
                    let x = bx + dx;
                    let y = by + dy;
                    let z = bz + dz;
                    if !(MIN_Y..=MAX_Y).contains(&y) {
                        continue;
                    }
                    let d2 = (dx * dx + dy * dy + dz * dz) as f64;
                    if d2 > radius * radius {
                        continue;
                    }
                    let state = self.world.get_block(x, y, z);
                    let Some(name) = data::block_name(state) else { continue };
                    if matches!(
                        name,
                        "minecraft:air"
                            | "minecraft:cave_air"
                            | "minecraft:void_air"
                            | "minecraft:water"
                            | "minecraft:lava"
                            | "minecraft:bedrock"
                            | "minecraft:obsidian"
                            | "minecraft:crying_obsidian"
                            | "minecraft:barrier"
                            | "minecraft:end_portal_frame"
                    ) {
                        continue;
                    }
                    if d2 > (radius - 1.0).powi(2) && rand::random::<f32>() < 0.35 {
                        continue;
                    }
                    broken.push((x, y, z, state));
                }
            }
        }
        let mut chain_tnt: Vec<(i32, i32, i32)> = Vec::new();
        for (x, y, z, old) in broken {
            if data::block_name(old) == Some("minecraft:tnt") {
                // TNT caught in an explosion is primed instead of dropped.
                chain_tnt.push((x, y, z));
                continue;
            }
            if self.set_block_notify(x, y, z, air) && rand::random::<f32>() < 0.3 {
                if let Some(drop) = block_drop(old) {
                    let vx = (rand::random::<f64>() - 0.5) * 0.3;
                    let vz = (rand::random::<f64>() - 0.5) * 0.3;
                    self.spawn_item(drop, x as f64 + 0.5, y as f64 + 0.25, z as f64 + 0.5, vx, 0.2, vz);
                }
            }
        }
        for (x, y, z) in chain_tnt {
            let fuse = 10 + (rand::random::<u32>() % 20) as u64;
            self.primed_tnt.entry((x, y, z)).or_insert(self.tick_count + fuse);
        }
        let conns: Vec<u64> = self.players.keys().copied().collect();
        for conn in conns {
            let Some(p) = self.players.get(&conn) else { continue };
            if p.dead {
                continue;
            }
            let d = ((p.x - cx).powi(2) + (p.y + 1.0 - cy).powi(2) + (p.z - cz).powi(2)).sqrt();
            if d > 6.0 {
                continue;
            }
            let base = match self.difficulty {
                1 => 8.0,
                2 => 14.0,
                3 => 20.0,
                _ => 0.0,
            };
            let damage = (base * (1.0 - d / 6.0)) as f32;
            if damage > 0.0 {
                self.damage_player(conn, damage, "was blown up by Creeper", false);
            }
        }
    }

    /// Tries to place one passive mob on grass 12..32 blocks from a random player.
    fn try_spawn_passive_mob(&mut self) {
        if self.mobs.len() >= 24 {
            return;
        }
        let players: Vec<(f64, f64)> = self.players.values().filter(|p| !p.dead).map(|p| (p.x, p.z)).collect();
        if players.is_empty() {
            return;
        }
        for _ in 0..12 {
            let (px, pz) = players[rand::random::<usize>() % players.len()];
            let angle = rand::random::<f64>() * std::f64::consts::TAU;
            let dist = 12.0 + rand::random::<f64>() * 20.0;
            let x = (px + angle.cos() * dist).floor() as i32;
            let z = (pz + angle.sin() * dist).floor() as i32;
            let Some((top, state)) = self.world.column_top(x, z) else { continue };
            if data::block_name(state) != Some("minecraft:grass_block") || top + 2 > MAX_Y {
                continue;
            }
            if self.world.get_block(x, top + 1, z) != self.world.ids.air
                || self.world.get_block(x, top + 2, z) != self.world.ids.air
            {
                continue;
            }
            let kind = &mobs::PASSIVE_MOBS[rand::random::<usize>() % mobs::PASSIVE_MOBS.len()];
            self.spawn_mob(kind, x as f64 + 0.5, top as f64 + 1.0, z as f64 + 0.5);
            return;
        }
    }

    fn tick_mob(&mut self, eid: i32) {
        let Some(mut m) = self.mobs.remove(&eid) else { return };
        let speed = m.kind.speed;
        let despawn = if m.kind.hostile { 128.0 } else { 96.0 };
        let seen = self
            .players
            .values()
            .any(|p| (p.x - m.x).powi(2) + (p.z - m.z).powi(2) <= despawn * despawn);
        if !seen || m.y < MIN_Y as f64 - 16.0 || (m.kind.hostile && self.difficulty == 0) {
            self.remove_mob_entity(eid);
            return;
        }
        if m.attack_cooldown > 0 {
            m.attack_cooldown -= 1;
        }
        // Zombies and skeletons burn under the open daytime sky.
        if m.kind.burns_in_daylight && !self.is_night() {
            let (sky, block) =
                self.world.light_levels(m.x.floor() as i32, m.y.ceil() as i32, m.z.floor() as i32);
            if sky >= 15 && block >= 14 {
                m.burn_timer -= 1;
                if m.burn_timer <= 0 {
                    m.burn_timer = 20;
                    m.health -= 1.0;
                    if m.health <= 0.0 {
                        self.remove_mob_entity(eid);
                        self.drop_mob_drops(m.kind, m.x, m.y, m.z);
                        return;
                    }
                    self.broadcast_packet(&Clientbound::SetEntityData {
                        entity_id: eid,
                        metadata: vec![MetadataEntry::health(m.health)],
                    });
                }
            } else {
                m.burn_timer = 20;
            }
        }
        let target = if m.kind.hostile {
            self.nearest_player(m.x, m.y, m.z, m.kind.follow_range)
        } else {
            None
        };
        let old = (m.x, m.y, m.z, m.yaw);
        if let Some((tconn, tx, ty, tz)) = target {
            let dx = tx - m.x;
            let dz = tz - m.z;
            let dy = ty - m.y;
            let dist = (dx * dx + dy * dy + dz * dz).sqrt();
            let desired = (-dx).atan2(dz).to_degrees() as f32;
            let diff = (desired - m.yaw + 540.0).rem_euclid(360.0) - 180.0;
            m.yaw = (m.yaw + diff.clamp(-20.0, 20.0)).rem_euclid(360.0);
            let mut exploded = false;
            if m.kind.explodes {
                if dist <= 3.0 || (m.fuse >= 0 && dist <= 6.0) {
                    if m.fuse < 0 {
                        m.fuse = 30;
                    }
                    m.fuse -= 1;
                    if m.fuse <= 0 {
                        exploded = true;
                    }
                } else if m.fuse >= 0 {
                    m.fuse -= 1;
                    if m.fuse <= 0 {
                        exploded = true;
                    }
                }
            }
            if exploded {
                self.remove_mob_entity(eid);
                self.explode_at(m.x, m.y + 0.5, m.z, 3.0);
                return;
            }
            if m.kind.explodes && m.fuse >= 0 {
                // Stand still while the fuse burns.
            } else if m.kind.ranged {
                let eye = (m.x, m.y + 1.5, m.z);
                let target_eye = (tx, ty + 1.62, tz);
                let sight = self.has_line_of_sight(eye, target_eye);
                if dist <= 12.0 && m.attack_cooldown == 0 && sight {
                    self.shoot_arrow(eye, target_eye, m.kind.attack_damage);
                    m.attack_cooldown = m.kind.attack_interval;
                } else if dist > 7.0 || !sight {
                    self.move_mob_ground(&mut m);
                    self.step_mob(&mut m, dx, dz, speed);
                }
            } else if dist <= 1.9 {
                if m.attack_cooldown == 0 {
                    let damage = self.hostile_damage(m.kind.attack_damage);
                    if damage > 0.0 {
                        let cause = format!("was slain by {}", mobs::display_name(m.kind));
                        self.damage_player(tconn, damage, &cause, false);
                    }
                    m.attack_cooldown = m.kind.attack_interval;
                }
            } else {
                self.move_mob_ground(&mut m);
                self.step_mob(&mut m, dx, dz, speed);
            }
        } else {
            // Wandering AI (passive mobs and hostile mobs without a target).
            m.ai_timer -= 1;
            if m.ai_timer <= 0 {
                if rand::random::<f32>() < 0.6 {
                    m.walking = true;
                    m.target_yaw = rand::random::<f32>() * 360.0;
                    m.ai_timer = 30 + (rand::random::<u32>() % 60) as i32;
                } else {
                    m.walking = false;
                    m.ai_timer = 20 + (rand::random::<u32>() % 50) as i32;
                }
            }
            self.move_mob_ground(&mut m);
            if m.walking {
                let diff = (m.target_yaw - m.yaw + 540.0).rem_euclid(360.0) - 180.0;
                m.yaw = (m.yaw + diff.clamp(-15.0, 15.0)).rem_euclid(360.0);
                let rad = (m.yaw as f64).to_radians();
                if !self.step_mob(&mut m, -rad.sin(), rad.cos(), speed) {
                    m.target_yaw = (m.yaw + 90.0 + rand::random::<f32>() * 180.0).rem_euclid(360.0);
                    m.ai_timer = m.ai_timer.min(10);
                }
            }
        }
        let moved = (m.x - old.0).abs() > 1e-6
            || (m.y - old.1).abs() > 1e-6
            || (m.z - old.2).abs() > 1e-6
            || (m.yaw - old.3).abs() > 1e-3;
        let packet = Clientbound::TeleportEntity {
            entity_id: eid,
            x: m.x,
            y: m.y,
            z: m.z,
            yaw: m.yaw,
            pitch: 0.0,
            on_ground: true,
        };
        let (mx, my, mz) = (m.x, m.y, m.z);
        self.mobs.insert(eid, m);
        if moved {
            let viewers: Vec<u64> = self
                .players
                .iter()
                .filter(|(_, p)| {
                    p.known_mobs.contains(&eid)
                        && (p.x - mx).powi(2) + (p.y - my).powi(2) + (p.z - mz).powi(2) <= 64.0 * 64.0
                })
                .map(|(c, _)| *c)
                .collect();
            for viewer in viewers {
                self.queue_packet(viewer, &packet);
            }
        }
    }

    /// Per-tick item physics, pickup and despawn.
    fn tick_items(&mut self) {
        let ids: Vec<i32> = self.entities.keys().copied().collect();
        for eid in ids {
            let Some(mut e) = self.entities.remove(&eid) else { continue };
            e.vy -= 0.04;
            e.x += e.vx;
            e.y += e.vy;
            e.z += e.vz;
            let (bx, by, bz) = (e.x.floor() as i32, e.y.floor() as i32, e.z.floor() as i32);
            let below = self.world.get_block(bx, by, bz);
            let solid = below != self.world.ids.air && data::block_name(below) != Some("minecraft:water");
            if solid {
                if e.vy < 0.0 {
                    e.y = (by + 1) as f64;
                    e.vy = 0.0;
                    e.vx *= 0.6;
                    e.vz *= 0.6;
                } else {
                    e.vx = 0.0;
                    e.vz = 0.0;
                }
            }
            e.vx *= 0.98;
            e.vz *= 0.98;
            e.age += 1;
            e.pickup_delay = (e.pickup_delay - 1).max(0);
            if e.y < -100.0 || e.age > 6000 {
                self.broadcast_packet(&Clientbound::RemoveEntities { entity_ids: vec![eid] });
                continue;
            }
            let mut added_back = false;
            if e.pickup_delay == 0 {
                let conns: Vec<u64> = self.players.keys().copied().collect();
                for conn in conns {
                    let Some(p) = self.players.get(&conn) else { continue };
                    if p.dead || p.gamemode == 3 {
                        continue;
                    }
                    let d2 = (p.x - e.x).powi(2) + (p.y + 0.5 - e.y).powi(2) + (p.z - e.z).powi(2);
                    if d2 > 2.25 {
                        continue;
                    }
                    let left = self.add_to_inventory(conn, e.item);
                    if left.is_empty() {
                        self.broadcast_packet(&Clientbound::RemoveEntities { entity_ids: vec![eid] });
                        self.sync_inventory(conn);
                        added_back = false;
                        e.item = ItemStack::EMPTY;
                    } else {
                        e.item = left;
                        self.sync_inventory(conn);
                        added_back = true;
                    }
                    break;
                }
            }
            if added_back {
                self.entities.insert(eid, e);
            } else if !e.item.is_empty() {
                self.entities.insert(eid, e);
            }
        }
    }

    /// Hunger, natural regeneration, starvation and void damage.
    fn tick_players(&mut self) {
        let conns: Vec<u64> = self.players.keys().copied().collect();
        for conn in conns {
            let Some(p) = self.players.get(&conn) else { continue };
            if p.dead || p.gamemode == 1 || p.gamemode == 3 {
                continue;
            }
            let (entity_id, mut health, mut food, saturation, y, gamemode) = (p.entity_id, p.health, p.food, p.saturation, p.y, p.gamemode);
            if y < -80.0 && self.tick_count % 10 == 0 {
                self.damage_player(conn, 4.0, "fell out of the world", false);
                continue;
            }
            if gamemode != 0 {
                continue; // hunger and regeneration are survival-only
            }
            let mut changed = false;
            if food > 18 && health < 20.0 && self.tick_count % 40 == 0 && self.rule("naturalRegeneration") {
                health = (health + 1.0).min(20.0);
                changed = true;
            }
            if food > 0 && self.tick_count % 400 == 0 {
                food -= 1;
                changed = true;
            }
            if food == 0 && self.tick_count % 80 == 0 {
                if let Some(p) = self.players.get_mut(&conn) {
                    p.health = health;
                    p.food = food;
                }
                self.damage_player(conn, 1.0, "starved to death", false);
                continue;
            }
            if changed {
                if let Some(p) = self.players.get_mut(&conn) {
                    p.health = health;
                    p.food = food;
                }
                self.queue_packet(conn, &Clientbound::SetHealth { health, food, saturation });
                self.queue_packet(conn, &Clientbound::SetEntityData {
                    entity_id,
                    metadata: vec![MetadataEntry::health(health)],
                });
            }
        }
    }

    /// Saves dirty chunks and drops clean chunks that no player can see.
    fn tick_evict(&mut self) {
        if self.tick_count % 100 != 0 {
            return;
        }
        let entity_tags = self.entity_tags_by_chunk();
        let block_tags = self.block_entity_tags_by_chunk();
        let has_saved = self.world.chunks.values().any(|c| c.had_entities || c.had_block_entities);
        if self.world.dirty_chunks() > 0 || !entity_tags.is_empty() || !block_tags.is_empty() || has_saved {
            // Persist modified chunks plus chunks holding entities only;
            // level.dat and player files stay under the autosave and shutdown
            // paths.
            if let Err(e) = self.world.save_dirty_with_extra(&self.region_dir, &entity_tags, &block_tags) {
                warn!("saving chunks before eviction failed: {}", e);
            }
        }
        let radius = self.config.view_distance;
        let mut keep: HashSet<(i32, i32)> = HashSet::new();
        for p in self.players.values() {
            for dz in -radius..=radius {
                for dx in -radius..=radius {
                    keep.insert((p.center.0 + dx, p.center.1 + dz));
                }
            }
        }
        let before: HashSet<(i32, i32)> = self.world.chunks.keys().copied().collect();
        self.world.chunks.retain(|k, c| c.dirty || keep.contains(k));
        let removed_keys: Vec<(i32, i32)> = before.into_iter().filter(|k| !self.world.chunks.contains_key(k)).collect();
        if !removed_keys.is_empty() {
            // Live entities of evicted chunks were saved above; drop them from
            // memory so they are not simulated twice after the chunk reloads.
            let removed: HashSet<(i32, i32)> = removed_keys.iter().copied().collect();
            let gone_blocks: Vec<(i32, i32, i32)> = self
                .block_entities
                .keys()
                .filter(|(x, _, z)| removed.contains(&((*x) >> 4, (*z) >> 4)))
                .copied()
                .collect();
            for key in gone_blocks {
                self.block_entities.remove(&key);
            }
            let gone_mobs: Vec<i32> = self
                .mobs
                .iter()
                .filter(|(_, m)| removed.contains(&((m.x.floor() as i32) >> 4, (m.z.floor() as i32) >> 4)))
                .map(|(id, _)| *id)
                .collect();
            for eid in gone_mobs {
                self.mobs.remove(&eid);
                self.remove_mob_entity(eid);
            }
            let gone_items: Vec<i32> = self
                .entities
                .iter()
                .filter(|(_, e)| removed.contains(&((e.x.floor() as i32) >> 4, (e.z.floor() as i32) >> 4)))
                .map(|(id, _)| *id)
                .collect();
            if !gone_items.is_empty() {
                self.broadcast_packet(&Clientbound::RemoveEntities { entity_ids: gone_items.clone() });
                for eid in gone_items {
                    self.entities.remove(&eid);
                }
            }
            for key in &removed_keys {
                self.entity_chunks_loaded.remove(key);
                self.block_entity_chunks_loaded.remove(key);
                self.chunk_cache.remove(key);
                self.chunk_be_versions.remove(key);
            }
            debug!("evicted {} chunks from memory", removed.len());
        }
    }

    fn conn_by_name(&self, name: &str) -> Option<u64> {
        self.players.iter().find(|(_, p)| p.name.eq_ignore_ascii_case(name)).map(|(c, _)| *c)
    }

    /// Resolves a target argument: a player name or one of the simple
    /// selectors `@s` (self), `@p` (nearest), `@a` (all) and `@r` (random).
    fn resolve_targets(&self, conn: u64, arg: &str) -> Vec<u64> {
        if arg == "@s" {
            return if self.players.contains_key(&conn) { vec![conn] } else { Vec::new() };
        }
        let Some((sx, sy, sz)) = self.players.get(&conn).map(|p| (p.x, p.y, p.z)) else { return Vec::new() };
        let d2 = |p: &Player| (p.x - sx).powi(2) + (p.y - sy).powi(2) + (p.z - sz).powi(2);
        match arg {
            "@p" => self
                .players
                .iter()
                .filter(|(_, p)| !p.dead)
                .min_by(|a, b| d2(a.1).partial_cmp(&d2(b.1)).unwrap_or(std::cmp::Ordering::Equal))
                .map(|(c, _)| *c)
                .into_iter()
                .collect(),
            "@a" => self.players.iter().filter(|(_, p)| !p.dead).map(|(c, _)| *c).collect(),
            "@r" => {
                let alive: Vec<u64> = self.players.iter().filter(|(_, p)| !p.dead).map(|(c, _)| *c).collect();
                if alive.is_empty() {
                    Vec::new()
                } else {
                    vec![alive[rand::random::<usize>() % alive.len()]]
                }
            }
            name => self.conn_by_name(name).into_iter().collect(),
        }
    }

    fn day_time(&self) -> i64 {
        self.world.time.rem_euclid(24000)
    }

    fn teleport_player(&mut self, conn: u64, x: f64, y: f64, z: f64) {
        let Some((entity_id, yaw, pitch)) = self.players.get(&conn).map(|p| (p.entity_id, p.yaw, p.pitch)) else { return };
        let cx = (x.floor() as i32) >> 4;
        let cz = (z.floor() as i32) >> 4;
        self.next_teleport_id = self.next_teleport_id.wrapping_add(1);
        let tid = self.next_teleport_id;
        if let Some(p) = self.players.get_mut(&conn) {
            p.x = x;
            p.y = y;
            p.z = z;
            p.teleport_id = tid;
        }
        self.queue_packet(
            conn,
            &Clientbound::PlayerPosition { teleport_id: tid, x, y, z, vx: 0.0, vy: 0.0, vz: 0.0, yaw, pitch, flags: 0 },
        );
        let others: Vec<u64> = self.players.keys().copied().filter(|c| *c != conn).collect();
        let packet = Clientbound::TeleportEntity { entity_id, x, y, z, yaw, pitch, on_ground: true };
        for other in others {
            self.queue_packet(other, &packet);
        }
        self.send_view_chunks(conn, cx, cz, Some((cx, cz)));
        self.check_menu_distance(conn);
    }

    fn handle_command(&mut self, conn: u64, raw: &str) {
        let Some((name, is_op)) = self.players.get(&conn).map(|p| (p.name.clone(), self.shared.is_op(&p.name))) else {
            return;
        };
        let line = raw.trim();
        if line.is_empty() {
            return;
        }
        let mut parts = line.split_whitespace();
        let cmd = parts.next().unwrap_or("").to_ascii_lowercase();
        let args: Vec<&str> = parts.collect();
        self.metrics.commands_executed += 1;
        debug!("{} ran /{} {:?}", name, cmd, args);

        match cmd.as_str() {
            "help" => {
                let text = "Commands: help, list, say <message>, seed, time set|add|query <value>, tp <target> [<x> <y> <z>], gamemode <mode> [player], give <item> [count] [player], clear [player], summon <entity> [<x> <y> <z>], gamerule [<rule> [true|false]], setblock <x> <y> <z> <block>, fill <x1> <y1> <z1> <x2> <y2> <z2> <block>, kill [player], msg|tell|w <player> <message>, weather clear|rain|thunder [seconds], difficulty <level>, save, stop, op <player>, deop <player>, ban <player> [reason], pardon <player>, banlist, whitelist add|remove <player>|list|on|off";
                self.send_system(conn, text);
            }
            "list" => {
                let names: Vec<String> = self.players.values().map(|p| p.name.clone()).collect();
                self.send_system(
                    conn,
                    &format!("There are {} of a max of {} players online: {}", names.len(), self.config.max_players, names.join(", ")),
                );
            }
            "say" => {
                let message = line[cmd.len()..].trim();
                if message.is_empty() {
                    self.send_system(conn, "Usage: /say <message>");
                } else {
                    self.broadcast_system(&format!("[Server] {}", message));
                }
            }
            "seed" => {
                self.send_system(conn, &format!("Seed: [{}]", self.world.seed));
            }
            "setblock" => {
                if !self.require_op(conn, is_op) {
                    return;
                }
                let Some((px, py, pz, _)) = self.players.get(&conn).map(|p| (p.x, p.y, p.z, p.gamemode)) else { return };
                if args.len() < 4 {
                    self.send_system(conn, "Usage: /setblock <x> <y> <z> <block>");
                    return;
                }
                let (bx, by, bz) = (px.floor() as i32, py.floor() as i32, pz.floor() as i32);
                let (Some(x), Some(y), Some(z)) = (parse_coord(args[0], bx), parse_coord(args[1], by), parse_coord(args[2], bz)) else {
                    self.send_system(conn, "Invalid coordinates.");
                    return;
                };
                let Some(state) = resolve_block(args[3]) else {
                    self.send_system(conn, &format!("Unknown block: {}", args[3]));
                    return;
                };
                if !(MIN_Y..=MAX_Y).contains(&y) {
                    self.send_system(conn, "Block position out of world height.");
                    return;
                }
                if self.set_block_notify(x, y, z, state) {
                    self.send_system(conn, &format!("Changed the block at {}, {}, {}", x, y, z));
                }
            }
            "fill" => {
                if !self.require_op(conn, is_op) {
                    return;
                }
                let Some((px, py, pz, _)) = self.players.get(&conn).map(|p| (p.x, p.y, p.z, p.gamemode)) else { return };
                if args.len() < 7 {
                    self.send_system(conn, "Usage: /fill <x1> <y1> <z1> <x2> <y2> <z2> <block>");
                    return;
                }
                let (bx, by, bz) = (px.floor() as i32, py.floor() as i32, pz.floor() as i32);
                let coords = (
                    parse_coord(args[0], bx), parse_coord(args[1], by), parse_coord(args[2], bz),
                    parse_coord(args[3], bx), parse_coord(args[4], by), parse_coord(args[5], bz),
                );
                let (Some(x1), Some(y1), Some(z1), Some(x2), Some(y2), Some(z2)) = coords else {
                    self.send_system(conn, "Invalid coordinates.");
                    return;
                };
                let Some(state) = resolve_block(args[6]) else {
                    self.send_system(conn, &format!("Unknown block: {}", args[6]));
                    return;
                };
                let (lo_x, hi_x) = (x1.min(x2), x1.max(x2));
                let (lo_y, hi_y) = (y1.min(y2).max(MIN_Y), y1.max(y2).min(MAX_Y));
                let (lo_z, hi_z) = (z1.min(z2), z1.max(z2));
                let volume = (hi_x as i64 - lo_x as i64 + 1) * (hi_y as i64 - lo_y as i64 + 1) * (hi_z as i64 - lo_z as i64 + 1);
                if volume <= 0 || volume > 32768 {
                    self.send_system(conn, "Too many blocks in the specified area (maximum 32768).");
                    return;
                }
                let mut updated = 0usize;
                for y in lo_y..=hi_y {
                    for z in lo_z..=hi_z {
                        for x in lo_x..=hi_x {
                            if self.world.get_block(x, y, z) != state && self.set_block_notify(x, y, z, state) {
                                updated += 1;
                            }
                        }
                    }
                }
                self.send_system(conn, &format!("Successfully filled {} blocks", updated));
            }
            "summon" => {
                if !self.require_op(conn, is_op) {
                    return;
                }
                let Some(entity_arg) = args.first().copied() else {
                    self.send_system(conn, &format!("Usage: /summon <entity> [<x> <y> <z>] (supported: {})", mobs::supported_list()));
                    return;
                };
                let Some(kind) = mobs::find(entity_arg) else {
                    self.send_system(conn, &format!("Unknown or unsupported entity: {}. Supported: {}", entity_arg, mobs::supported_list()));
                    return;
                };
                let Some((px, py, pz)) = self.players.get(&conn).map(|p| (p.x, p.y, p.z)) else { return };
                let (x, y, z) = if args.len() >= 4 {
                    let parsed = (parse_coord_f64(args[1], px), parse_coord_f64(args[2], py), parse_coord_f64(args[3], pz));
                    match parsed {
                        (Some(x), Some(y), Some(z)) if x.is_finite() && y.is_finite() && z.is_finite() => (
                            x.clamp(-3.0e7, 3.0e7),
                            y.clamp(MIN_Y as f64, MAX_Y as f64),
                            z.clamp(-3.0e7, 3.0e7),
                        ),
                        _ => {
                            self.send_system(conn, "Invalid coordinates.");
                            return;
                        }
                    }
                } else if args.len() == 1 {
                    (px, py, pz)
                } else {
                    self.send_system(conn, &format!("Usage: /summon <entity> [<x> <y> <z>] (supported: {})", mobs::supported_list()));
                    return;
                };
                self.spawn_mob(kind, x, y, z);
                let display = kind.id.strip_prefix("minecraft:").unwrap_or(kind.id);
                let pretty = format!("{}{}", display[..1].to_ascii_uppercase(), &display[1..]);
                self.send_system(conn, &format!("Summoned new {}", pretty));
            }
            "gamerule" => {
                if args.is_empty() {
                    let mut rules: Vec<String> = commands::GAME_RULES
                        .iter()
                        .map(|rule| format!("{} = {}", rule, self.rule(rule)))
                        .collect();
                    rules.sort();
                    self.send_system(conn, &format!("Game rules: {}", rules.join(", ")));
                    return;
                }
                let name_match = commands::GAME_RULES
                    .iter()
                    .find(|rule| rule.eq_ignore_ascii_case(args[0]))
                    .copied();
                let Some(rule_name) = name_match else {
                    self.send_system(
                        conn,
                        &format!("Unknown game rule: {}. Known rules: {}", args[0], commands::GAME_RULES.join(", ")),
                    );
                    return;
                };
                match args.get(1) {
                    None => self.send_system(conn, &format!("{} = {}", rule_name, self.rule(rule_name))),
                    Some(value) => {
                        if !self.require_op(conn, is_op) {
                            return;
                        }
                        let parsed = match value.to_ascii_lowercase().as_str() {
                            "true" => Some(true),
                            "false" => Some(false),
                            _ => None,
                        };
                        let Some(parsed) = parsed else {
                            self.send_system(conn, "Game rule values must be true or false.");
                            return;
                        };
                        self.game_rules.insert(rule_name.to_string(), parsed);
                        self.send_system(conn, &format!("{} is now set to: {}", rule_name, parsed));
                    }
                }
            }
            "kill" => {
                let targets = match args.first() {
                    Some(target) => {
                        let targets = self.resolve_targets(conn, target);
                        if targets.is_empty() {
                            self.send_system(conn, "Player not found.");
                            return;
                        }
                        if targets.iter().any(|c| *c != conn) && !self.require_op(conn, is_op) {
                            return;
                        }
                        targets
                    }
                    None => vec![conn],
                };
                for target_conn in targets {
                    self.damage_player(target_conn, 1000.0, "died", true);
                }
            }
            "clear" => {
                let targets = match args.first() {
                    Some(target) => {
                        let targets = self.resolve_targets(conn, target);
                        if targets.is_empty() {
                            self.send_system(conn, "Player not found.");
                            return;
                        }
                        if targets.iter().any(|c| *c != conn) && !self.require_op(conn, is_op) {
                            return;
                        }
                        targets
                    }
                    None => vec![conn],
                };
                let mut names = Vec::new();
                for target_conn in targets {
                    if let Some(p) = self.players.get_mut(&target_conn) {
                        for slot in 0..p.inventory.len() {
                            p.inventory[slot] = ItemStack::EMPTY;
                        }
                        names.push(p.name.clone());
                    }
                    self.sync_inventory(target_conn);
                }
                self.send_system(conn, &format!("Cleared the inventory of {}", names.join(", ")));
            }
            "msg" | "tell" | "w" => {
                let Some((target_name, rest)) = args.split_first() else {
                    self.send_system(conn, "Usage: /msg <player> <message>");
                    return;
                };
                let message = rest.join(" ");
                if message.is_empty() {
                    self.send_system(conn, "Usage: /msg <player> <message>");
                    return;
                }
                let Some(target_conn) = self.conn_by_name(target_name) else {
                    self.send_system(conn, "No player was found.");
                    return;
                };
                let tname = self.players.get(&target_conn).map(|p| p.name.clone()).unwrap_or_default();
                self.send_system(conn, &format!("to {}: {}", tname, message));
                self.send_system(target_conn, &format!("from {}: {}", name, message));
            }
            "weather" => {
                if !self.require_op(conn, is_op) {
                    return;
                }
                let state = match args.first().copied() {
                    Some("clear") => Some(0u8),
                    Some("rain") => Some(1),
                    Some("thunder") => Some(2),
                    _ => None,
                };
                let Some(state) = state else {
                    self.send_system(conn, "Usage: /weather <clear|rain|thunder> [seconds]");
                    return;
                };
                let seconds = match args.get(1) {
                    Some(arg) => match arg.parse::<u64>() {
                        Ok(value) if (1..=1_000_000).contains(&value) => Some(value),
                        _ => {
                            self.send_system(conn, "Invalid duration. Use seconds between 1 and 1000000.");
                            return;
                        }
                    },
                    None => None,
                };
                let ticks = seconds.map(|s| s.saturating_mul(20)).unwrap_or(6000);
                self.set_weather(state, ticks);
                let label = ["clear", "rain", "thunder"][state as usize];
                let duration_text = match seconds {
                    Some(s) => format!(" for {} seconds", s),
                    None => String::new(),
                };
                self.send_system(conn, &format!("Set the weather to {}{}", label, duration_text));
            }
            "time" => {
                if !self.require_op(conn, is_op) {
                    return;
                }
                match args.first().copied() {
                    Some("query") => {
                        let t = self.day_time();
                        let phase = if (0..13000).contains(&t) { "day" } else { "night" };
                        self.send_system(conn, &format!("The time is {} ({})", t, phase));
                    }
                    Some("set") => {
                        let Some(value) = args.get(1) else {
                            self.send_system(conn, "Usage: /time set <day|noon|night|midnight|ticks>");
                            return;
                        };
                        let target = match value.to_ascii_lowercase().as_str() {
                            "day" => 1000,
                            "noon" => 6000,
                            "night" => 13000,
                            "midnight" => 18000,
                            other => match other.parse::<i64>() {
                                Ok(v) => v.rem_euclid(24000),
                                Err(_) => {
                                    self.send_system(conn, "Invalid time value.");
                                    return;
                                }
                            },
                        };
                        let delta = target - self.day_time();
                        self.world.time += delta;
                        let packet = self.time_packet();
                        self.broadcast_packet(&packet);
                        self.send_system(conn, &format!("Set the time to {}", target));
                    }
                    Some("add") => {
                        let Some(value) = args.get(1).and_then(|a| a.parse::<i64>().ok()) else {
                            self.send_system(conn, "Usage: /time add <ticks>");
                            return;
                        };
                        self.world.time += value;
                        let packet = self.time_packet();
                        self.broadcast_packet(&packet);
                        self.send_system(conn, &format!("Added {} to the time", value));
                    }
                    _ => self.send_system(conn, "Usage: /time query | set <value> | add <ticks>"),
                }
            }
            "tp" | "teleport" => {
                if !self.require_op(conn, is_op) {
                    return;
                }
                let usage = "Usage: /tp <player> | /tp <x> <y> <z> | /tp <player> <target> | /tp <player> <x> <y> <z>";
                let Some((px, py, pz)) = self.players.get(&conn).map(|p| (p.x, p.y, p.z)) else { return };
                if args.len() == 1 {
                    if let Some(target_conn) = self.conn_by_name(args[0]) {
                        let Some((x, y, z)) = self.players.get(&target_conn).map(|p| (p.x, p.y, p.z)) else { return };
                        self.teleport_player(conn, x, y, z);
                        self.send_system(conn, &format!("Teleported {} to {}", name, args[0]));
                    } else {
                        self.send_system(conn, usage);
                    }
                } else if args.len() == 2 {
                    match (self.conn_by_name(args[0]), self.conn_by_name(args[1])) {
                        (Some(from), Some(to)) => {
                            let Some((x, y, z)) = self.players.get(&to).map(|p| (p.x, p.y, p.z)) else { return };
                            self.teleport_player(from, x, y, z);
                            self.send_system(conn, &format!("Teleported {} to {}", args[0], args[1]));
                        }
                        _ => self.send_system(conn, "Player not found."),
                    }
                } else if args.len() == 3 {
                    let parsed = (parse_coord_f64(args[0], px), parse_coord_f64(args[1], py), parse_coord_f64(args[2], pz));
                    match parsed {
                        (Some(x), Some(y), Some(z)) if x.is_finite() && y.is_finite() && z.is_finite() => {
                            let x = x.clamp(-3.0e7, 3.0e7);
                            let y = y.clamp(MIN_Y as f64, MAX_Y as f64 + 1.0);
                            let z = z.clamp(-3.0e7, 3.0e7);
                            self.teleport_player(conn, x, y, z);
                            self.send_system(conn, &format!("Teleported to {:.2}, {:.2}, {:.2}", x, y, z));
                        }
                        _ => self.send_system(conn, usage),
                    }
                } else if args.len() == 4 {
                    let Some(target_conn) = self.conn_by_name(args[0]) else {
                        self.send_system(conn, "Player not found.");
                        return;
                    };
                    let parsed = (parse_coord_f64(args[1], px), parse_coord_f64(args[2], py), parse_coord_f64(args[3], pz));
                    match parsed {
                        (Some(x), Some(y), Some(z)) if x.is_finite() && y.is_finite() && z.is_finite() => {
                            let x = x.clamp(-3.0e7, 3.0e7);
                            let y = y.clamp(MIN_Y as f64, MAX_Y as f64 + 1.0);
                            let z = z.clamp(-3.0e7, 3.0e7);
                            self.teleport_player(target_conn, x, y, z);
                            self.send_system(conn, &format!("Teleported {} to {:.2}, {:.2}, {:.2}", args[0], x, y, z));
                        }
                        _ => self.send_system(conn, usage),
                    }
                } else {
                    self.send_system(conn, usage);
                }
            }
            "gamemode" | "gm" => {
                if !self.require_op(conn, is_op) {
                    return;
                }
                let Some(mode_arg) = args.first() else {
                    self.send_system(conn, "Usage: /gamemode <survival|creative|adventure|spectator> [player]");
                    return;
                };
                let Some(gamemode) = parse_gamemode(mode_arg) else {
                    self.send_system(conn, "Unknown game mode. Use survival, creative, adventure or spectator.");
                    return;
                };
                let target_conn = match args.get(1) {
                    Some(target_name) => match self.conn_by_name(target_name) {
                        Some(c) => c,
                        None => {
                            self.send_system(conn, &format!("Player {} is not online.", target_name));
                            return;
                        }
                    },
                    None => conn,
                };
                let Some((target_uuid, target_name, health)) =
                    self.players.get(&target_conn).map(|p| (p.uuid, p.name.clone(), p.health))
                else {
                    return;
                };
                if let Some(p) = self.players.get_mut(&target_conn) {
                    p.gamemode = gamemode;
                    if gamemode != 1 && gamemode != 3 {
                        p.flying = false;
                    }
                }
                self.queue_packet(
                    target_conn,
                    &Clientbound::PlayerAbilities {
                        flags: Self::abilities_flags(gamemode, false),
                        flying_speed: 0.05,
                        fov: 0.1,
                    },
                );
                let event = Clientbound::GameEvent { event: 3, value: gamemode as f32 };
                self.broadcast_packet(&event);
                let entry = PlayerInfoEntry {
                    uuid: target_uuid,
                    name: None,
                    properties: Vec::new(),
                    gamemode: Some(gamemode as i32),
                    listed: None,
                    latency: None,
                    display_name: None,
                    list_priority: None,
                    hat: None,
                };
                self.broadcast_packet(&Clientbound::PlayerInfoUpdate { entries: vec![entry] });
                let _ = health;
                self.send_system(conn, &format!("Set {}'s game mode to {}", target_name, gamemode_name(gamemode)));
            }
            "give" => {
                if !self.require_op(conn, is_op) {
                    return;
                }
                let Some(item_arg) = args.first() else {
                    self.send_system(conn, "Usage: /give <item> [count] [player]");
                    return;
                };
                let item_name = if item_arg.contains(':') {
                    item_arg.to_string()
                } else {
                    format!("minecraft:{}", item_arg)
                };
                let Some(item_id) = data::item_id(&item_name) else {
                    self.send_system(conn, &format!("Unknown item: {}", item_arg));
                    return;
                };
                let mut count: i32 = 1;
                let mut target_conn = conn;
                if let Some(arg) = args.get(1) {
                    if let Ok(n) = arg.parse::<i32>() {
                        count = n.clamp(1, 64);
                    } else if let Some(c) = self.conn_by_name(arg) {
                        target_conn = c;
                    } else {
                        self.send_system(conn, &format!("Player {} is not online.", arg));
                        return;
                    }
                }
                if let Some(arg) = args.get(2) {
                    match self.conn_by_name(arg) {
                        Some(c) => target_conn = c,
                        None => {
                            self.send_system(conn, &format!("Player {} is not online.", arg));
                            return;
                        }
                    }
                }
                let mut remaining = count;
                if let Some(p) = self.players.get_mut(&target_conn) {
                    // Merge into existing stacks first.
                    for slot in 9..45 {
                        if remaining <= 0 {
                            break;
                        }
                        let stack = &mut p.inventory[slot];
                        if !stack.is_empty() && stack.item_id == item_id && stack.count < 64 {
                            let add = remaining.min(64 - stack.count);
                            stack.count += add;
                            remaining -= add;
                        }
                    }
                    // Vanilla prefers the hotbar (36..45), then the main inventory (9..36).
                    for slot in (36..45).chain(9..36) {
                        if remaining <= 0 {
                            break;
                        }
                        if p.inventory[slot].is_empty() {
                            let add = remaining.min(64);
                            p.inventory[slot] = ItemStack::new(item_id, add);
                            remaining -= add;
                        }
                    }
                }
                if remaining == count {
                    self.send_system(conn, "No inventory space.");
                    return;
                }
                self.sync_inventory(target_conn);
                let target_name = self.players.get(&target_conn).map(|p| p.name.clone()).unwrap_or_default();
                self.send_system(conn, &format!("Gave {} x{} to {}", item_name, count - remaining, target_name));
            }
            "difficulty" => {
                if !self.require_op(conn, is_op) {
                    return;
                }
                let Some(value) = args.first().and_then(|a| difficulty_id(a).or_else(|| a.parse::<u8>().ok().filter(|v| *v <= 3))) else {
                    self.send_system(conn, "Usage: /difficulty <peaceful|easy|normal|hard>");
                    return;
                };
                self.difficulty = value;
                let packet = Clientbound::ChangeDifficulty { difficulty: value, locked: false };
                self.broadcast_packet(&packet);
                self.send_system(conn, &format!("The difficulty has been set to {}", difficulty_name(value)));
            }
            "save" => {
                if !self.require_op(conn, is_op) {
                    return;
                }
                let saved = self.save_world();
                self.send_system(conn, &format!("Saved the world ({} dirty chunks).", saved));
            }
            "stop" => {
                if !self.require_op(conn, is_op) {
                    return;
                }
                self.broadcast_system("Stopping the server...");
                self.request_shutdown();
            }
            "op" | "deop" => {
                if !self.require_op(conn, is_op) {
                    return;
                }
                let Some(target) = args.first() else {
                    self.send_system(conn, &format!("Usage: /{} <player>", cmd));
                    return;
                };
                let key = target.to_ascii_lowercase();
                let changed = {
                    let mut access = self.shared.access();
                    if cmd == "op" {
                        access.ops.insert(key.clone())
                    } else {
                        access.ops.remove(&key)
                    }
                };
                self.persist_access();
                if cmd == "op" {
                    self.send_system(conn, &format!("{} is now an operator ({}).", target, if changed { "added" } else { "already was" }));
                } else {
                    self.send_system(conn, &format!("{} is no longer an operator ({}).", target, if changed { "removed" } else { "was not" }));
                }
            }
            "ban" => {
                if !self.require_op(conn, is_op) {
                    return;
                }
                let Some(target) = args.first() else {
                    self.send_system(conn, "Usage: /ban <player> [reason]");
                    return;
                };
                let reason = if args.len() > 1 { args[1..].join(" ") } else { String::new() };
                {
                    let mut access = self.shared.access();
                    access.banned.insert(target.to_ascii_lowercase());
                }
                self.persist_access();
                if let Some(target_conn) = self.conn_by_name(target) {
                    let text = if reason.is_empty() {
                        "You are banned from this server.".to_string()
                    } else {
                        format!("You are banned from this server. Reason: {}", reason)
                    };
                    self.queue_packet(target_conn, &Clientbound::Disconnect { reason: Tag::String(text) });
                    self.kick_queue.push((target_conn, "banned".into()));
                }
                self.send_system(conn, &format!("Banned {}", target));
            }
            "pardon" | "unban" => {
                if !self.require_op(conn, is_op) {
                    return;
                }
                let Some(target) = args.first() else {
                    self.send_system(conn, "Usage: /pardon <player>");
                    return;
                };
                let removed = self.shared.access().banned.remove(&target.to_ascii_lowercase());
                self.persist_access();
                self.send_system(conn, &format!("{} was {} banned", target, if removed { "un" } else { "not" }));
            }
            "banlist" => {
                if !self.require_op(conn, is_op) {
                    return;
                }
                let mut names: Vec<String> = self.shared.access().banned.iter().cloned().collect();
                names.sort();
                self.send_system(conn, &format!("Banned players ({}): {}", names.len(), if names.is_empty() { "none".to_string() } else { names.join(", ") }));
            }
            "whitelist" | "wl" => {
                if !self.require_op(conn, is_op) {
                    return;
                }
                match args.first().map(|s| s.to_ascii_lowercase()).as_deref() {
                    Some("add") | Some("remove") => match args.get(1) {
                        Some(target) => {
                            let key = target.to_ascii_lowercase();
                            if args[0].eq_ignore_ascii_case("add") {
                                if self.shared.access().whitelist.insert(key) {
                                    self.send_system(conn, &format!("{} added to the whitelist", target));
                                } else {
                                    self.send_system(conn, &format!("{} is already on the whitelist", target));
                                }
                            } else if self.shared.access().whitelist.remove(&key) {
                                self.send_system(conn, &format!("{} removed from the whitelist", target));
                            } else {
                                self.send_system(conn, &format!("{} is not on the whitelist", target));
                            }
                        }
                        None => self.send_system(conn, "Usage: /whitelist add|remove <player>"),
                    },
                    Some("on") => {
                        self.shared.access().whitelist_enabled = true;
                        self.send_system(conn, "Whitelist is now enabled.");
                    }
                    Some("off") => {
                        self.shared.access().whitelist_enabled = false;
                        self.send_system(conn, "Whitelist is now disabled.");
                    }
                    Some("list") => {
                        let mut names: Vec<String> = self.shared.access().whitelist.iter().cloned().collect();
                        names.sort();
                        self.send_system(conn, &format!("Whitelisted ({}): {}", names.len(), names.join(", ")));
                    }
                    _ => self.send_system(conn, "Usage: /whitelist add|remove <player> | list | on | off"),
                }
                self.persist_access();
            }
            _ => {
                self.send_system(conn, &format!("Unknown command: /{}. Try /help.", cmd));
            }
        }
    }

    fn require_op(&mut self, conn: u64, is_op: bool) -> bool {
        if is_op {
            true
        } else {
            self.send_system(conn, "You do not have permission to use this command.");
            false
        }
    }

    // -----------------------------------------------------------------------
    // Tick
    // -----------------------------------------------------------------------

    fn tick_weather(&mut self) {
        if !self.rule("doWeatherCycle") {
            return;
        }
        if self.weather != 0 && self.weather_timer > 0 {
            self.weather_timer -= 1;
            if self.weather_timer == 0 {
                self.set_weather(0, 0);
            }
        }
    }

    fn tick(&mut self) {
        self.tick_count += 1;
        if self.rule("doDaylightCycle") {
            self.world.time += 1;
        }
        self.tick_keepalive();
        self.tick_items();
        self.tick_mobs();
        self.tick_furnaces();
        if self.tick_count % 10 == 0 {
            self.refresh_mob_visibility();
        }
        self.tick_players();
        self.tick_chunk_sending();
        self.tick_scheduled();
        self.tick_redstone_components();
        self.tick_weather();
        self.tick_evict();
        if self.tick_count % 20 == 0 {
            let packet = self.time_packet();
            self.broadcast_packet(&packet);
        }
        if self.config.autosave_seconds > 0 && self.last_autosave.elapsed() >= Duration::from_secs(self.config.autosave_seconds) {
            self.last_autosave = Instant::now();
            let saved = self.save_world();
            info!("autosave: {} dirty chunks saved", saved);
        }
        if self.tick_count % 20 == 0 {
            let s = self.metrics.snapshot();
            *self.shared.metrics.lock().unwrap_or_else(|e| e.into_inner()) = Some(s);
        }
        if self.last_metrics_log.elapsed() >= Duration::from_secs(60) {
            self.last_metrics_log = Instant::now();
            let s = self.metrics.snapshot();
            info!(
                "tps={:.2} mspt_avg={:.2} mspt_p95={:.2} online={} chunks_sent={} packets_in={} packets_out={}",
                s.tps, s.mspt_avg, s.mspt_p95, s.online, s.chunks_sent, s.packets_in, s.packets_out
            );
        }
    }

    /// Sends keep-alive pings every 15 seconds and enforces the configured
    /// timeout on every tick (checked per player, so short timeouts work).
    fn tick_keepalive(&mut self) {
        let now = Instant::now();
        let timeout = Duration::from_secs(self.config.keepalive_timeout_seconds.max(1));
        let send_pings = self.last_keepalive.elapsed() >= Duration::from_secs(15);
        if send_pings {
            self.last_keepalive = now;
        }
        let conns: Vec<u64> = self.players.keys().copied().collect();
        for conn in conns {
            let state = self.players.get(&conn).map(|p| p.pending_keepalive);
            let Some(pending) = state else { continue };
            match pending {
                Some((_, sent)) if sent.elapsed() > timeout => {
                    self.kick_queue.push((conn, "Timed out".into()));
                }
                Some(_) => {}
                None => {
                    if !send_pings {
                        continue;
                    }
                    let id: i64 = rand::random();
                    if let Some(p) = self.players.get_mut(&conn) {
                        p.pending_keepalive = Some((id, now));
                    }
                    self.queue_packet(conn, &Clientbound::KeepAlive { id });
                }
            }
        }
    }

    // -----------------------------------------------------------------------
    // Player data
    // -----------------------------------------------------------------------

    fn load_player_data(&self, player: &mut Player) {
        let path = storage::player_data_path(&self.world_dir, &player.uuid.hyphenated());
        if !path.exists() {
            return;
        }
        let root = match storage::read_gzip_nbt(&path) {
            Ok(root) => root,
            Err(e) => {
                warn!("cannot read player data {}: {}", path.display(), e);
                return;
            }
        };
        if let Some(list) = root.get("Pos").and_then(|t| t.as_list()) {
            if list.len() == 3 {
                if let (Some(x), Some(y), Some(z)) = (tag_f64(&list[0]), tag_f64(&list[1]), tag_f64(&list[2])) {
                    player.x = x;
                    player.y = y;
                    player.z = z;
                }
            }
        }
        if let Some(list) = root.get("Rotation").and_then(|t| t.as_list()) {
            if list.len() == 2 {
                if let (Some(yaw), Some(pitch)) = (tag_f32(&list[0]), tag_f32(&list[1])) {
                    player.yaw = yaw;
                    player.pitch = pitch;
                }
            }
        }
        if let Some(gm) = root.get_i32("playerGameType") {
            if (0..=3).contains(&gm) {
                player.gamemode = gm as u8;
            }
        }
        if let Some(h) = root.get("Health").and_then(tag_f32) {
            if h.is_finite() && h > 0.0 {
                player.health = h.min(20.0);
            }
        }
        if let Some(food) = root.get_i32("foodLevel") {
            player.food = food.clamp(0, 20);
        }
        if let Some(sat) = root.get("foodSaturationLevel").and_then(tag_f32) {
            if sat.is_finite() && sat >= 0.0 {
                player.saturation = sat;
            }
        }
        if let Some(level) = root.get_i32("XpLevel") {
            player.exp_level = level.max(0);
        }
        if let Some(bar) = root.get("XpP").and_then(tag_f32) {
            if bar.is_finite() {
                player.exp_bar = bar.clamp(0.0, 1.0);
            }
        }
        if let Some(total) = root.get_i32("XpTotal") {
            player.exp_total = total.max(0);
        }
        if let Some(abilities) = root.get_compound("abilities") {
            if let Some(flying) = abilities.get_bool("flying") {
                player.flying = flying && (player.gamemode == 1 || player.gamemode == 3);
            }
        }
        if let Some(inventory) = root.get("Inventory").and_then(|t| t.as_list()) {
            for entry in inventory {
                let Some(c) = entry.as_compound() else { continue };
                let Some(slot) = c.get_i32("Slot") else { continue };
                if !(0..46).contains(&slot) {
                    continue;
                }
                let item_id = match c.get("id") {
                    Some(Tag::String(name)) => data::item_id(name).unwrap_or(0),
                    Some(Tag::Int(id)) => *id,
                    _ => 0,
                };
                let count = c.get_i32("count").or_else(|| c.get_i32("Count")).unwrap_or(1);
                if item_id > 0 && count > 0 {
                    player.inventory[slot as usize] = ItemStack::new(item_id, count.min(64));
                }
            }
        }
    }

    fn save_player(&self, player: &Player) -> bool {
        let path = storage::player_data_path(&self.world_dir, &player.uuid.hyphenated());
        let mut root = Compound::new();
        root.insert("DataVersion", Tag::Int(5023));
        let b = player.uuid.0;
        root.insert(
            "UUID",
            Tag::IntArray(vec![
                i32::from_be_bytes([b[0], b[1], b[2], b[3]]),
                i32::from_be_bytes([b[4], b[5], b[6], b[7]]),
                i32::from_be_bytes([b[8], b[9], b[10], b[11]]),
                i32::from_be_bytes([b[12], b[13], b[14], b[15]]),
            ]),
        );
        root.insert("Dimension", Tag::String("minecraft:overworld".into()));
        root.insert("Pos", Tag::List(vec![Tag::Double(player.x), Tag::Double(player.y), Tag::Double(player.z)]));
        root.insert("Motion", Tag::List(vec![Tag::Double(0.0), Tag::Double(0.0), Tag::Double(0.0)]));
        root.insert("Rotation", Tag::List(vec![Tag::Float(player.yaw), Tag::Float(player.pitch)]));
        root.insert("playerGameType", Tag::Int(player.gamemode as i32));
        root.insert("Health", Tag::Float(player.health));
        root.insert("foodLevel", Tag::Int(player.food));
        root.insert("foodSaturationLevel", Tag::Float(player.saturation));
        root.insert("XpLevel", Tag::Int(player.exp_level));
        root.insert("XpP", Tag::Float(player.exp_bar));
        root.insert("XpTotal", Tag::Int(player.exp_total));
        root.insert("Air", Tag::Short(300));
        root.insert("OnGround", Tag::Byte(if player.on_ground { 1 } else { 0 }));
        root.insert("FallFlying", Tag::Byte(0));
        root.insert("DeathTime", Tag::Short(0));
        root.insert("Fire", Tag::Short(-20));
        let mut abilities = Compound::new();
        abilities.insert("flying", Tag::Byte(if player.flying { 1 } else { 0 }));
        abilities.insert("mayfly", Tag::Byte(if player.gamemode == 1 || player.gamemode == 3 { 1 } else { 0 }));
        abilities.insert("invulnerable", Tag::Byte(if player.gamemode == 1 || player.gamemode == 3 { 1 } else { 0 }));
        abilities.insert("instabuild", Tag::Byte(if player.gamemode == 1 { 1 } else { 0 }));
        abilities.insert("mayBuild", Tag::Byte(1));
        abilities.insert("walkSpeed", Tag::Float(0.1));
        abilities.insert("flySpeed", Tag::Float(0.05));
        root.insert("abilities", Tag::Compound(abilities));
        let mut items = Vec::new();
        for (slot, item) in player.inventory.iter().enumerate() {
            if item.is_empty() {
                continue;
            }
            let Some(name) = data::item_name(item.item_id) else { continue };
            let mut c = Compound::new();
            c.insert("Slot", Tag::Byte(slot as i8));
            c.insert("id", Tag::String(name.to_string()));
            c.insert("count", Tag::Int(item.count));
            items.push(Tag::Compound(c));
        }
        root.insert("Inventory", Tag::List(items));
        root.insert("EnderItems", Tag::List(vec![]));
        storage::write_gzip_nbt_atomic(&path, "", &root).is_ok()
    }

    // -----------------------------------------------------------------------
    // World saving
    // -----------------------------------------------------------------------

    fn save_world(&mut self) -> usize {
        let entity_tags = self.entity_tags_by_chunk();
        let block_tags = self.block_entity_tags_by_chunk();
        let saved = match self.world.save_dirty_with_extra(&self.region_dir, &entity_tags, &block_tags) {
            Ok(n) => n,
            Err(e) => {
                warn!("saving chunks failed: {}", e);
                0
            }
        };
        for player in self.players.values() {
            if !self.save_player(player) {
                warn!("saving player {} failed", player.name);
            }
        }
        let rules = {
            let mut compound = Compound::new();
            for (name, value) in &self.game_rules {
                compound.insert(name.as_str(), Tag::String(if *value { "true" } else { "false" }.to_string()));
            }
            compound
        };
        let raining = Tag::Byte(if self.weather >= 1 { 1 } else { 0 });
        let thundering = Tag::Byte(if self.weather == 2 { 1 } else { 0 });
        let redstone_timers = self.timers_tag();
        let root = if self.level_path.exists() {
            storage::read_gzip_nbt(&self.level_path).unwrap_or_else(|_| {
                storage::default_level_root(
                    &self.config.level_name,
                    self.world.seed,
                    self.config.gamemode_id(),
                    self.config.difficulty_id(),
                    self.spawn,
                )
            })
        } else {
            storage::default_level_root(
                &self.config.level_name,
                self.world.seed,
                self.config.gamemode_id(),
                self.config.difficulty_id(),
                self.spawn,
            )
        };
        let mut root = root;
        if let Some(data) = storage::level_data_mut(&mut root) {
            data.insert("Time", Tag::Long(self.world.time));
            data.insert("LastPlayed", Tag::Long(aether_util::unix_millis()));
            data.insert("GameRules", Tag::Compound(rules.clone()));
            data.insert("raining", raining);
            data.insert("thundering", thundering);
            data.insert("weather_timer", Tag::Long(self.weather_timer as i64));
            data.insert("aether_redstone_timers", redstone_timers.clone());
        } else {
            let mut data = Compound::new();
            data.insert("Time", Tag::Long(self.world.time));
            data.insert("LastPlayed", Tag::Long(aether_util::unix_millis()));
            data.insert("GameRules", Tag::Compound(rules));
            data.insert("raining", raining);
            data.insert("thundering", thundering);
            data.insert("weather_timer", Tag::Long(self.weather_timer as i64));
            data.insert("aether_redstone_timers", redstone_timers);
            root.insert("Data", Tag::Compound(data));
        }
        if let Err(e) = storage::write_gzip_nbt_atomic(&self.level_path, "", &root) {
            warn!("saving level.dat failed: {}", e);
        }
        self.persist_access();
        self.metrics.saves += 1;
        saved
    }
}

/// Parses an absolute coordinate or a `~`/`~N` relative coordinate.
fn parse_coord(text: &str, base: i32) -> Option<i32> {
    match text.strip_prefix('~') {
        Some(rest) => {
            if rest.is_empty() {
                Some(base)
            } else {
                rest.parse::<i32>().ok().map(|v| base + v)
            }
        }
        None => text.parse::<i32>().ok(),
    }
}

/// Resolves `stone`, `minecraft:stone` or `oak_log[axis=x]` to a block state id.
fn resolve_block(arg: &str) -> Option<u32> {
    let (name, props) = match arg.split_once('[') {
        Some((n, rest)) => {
            let rest = rest.strip_suffix(']')?;
            let mut pairs = Vec::new();
            for kv in rest.split(',') {
                let (k, v) = kv.split_once('=')?;
                pairs.push((k.trim(), v.trim()));
            }
            (n, pairs)
        }
        None => (arg, Vec::new()),
    };
    let full = if name.contains(':') {
        name.to_string()
    } else {
        format!("minecraft:{}", name)
    };
    if props.is_empty() {
        data::block_default(&full)
    } else {
        data::block_state(&full, &props)
    }
}

fn tag_f64(tag: &Tag) -> Option<f64> {
    match tag {
        Tag::Double(v) => Some(*v),
        Tag::Float(v) => Some(*v as f64),
        Tag::Int(v) => Some(*v as f64),
        Tag::Long(v) => Some(*v as f64),
        _ => None,
    }
}

fn tag_f32(tag: &Tag) -> Option<f32> {
    match tag {
        Tag::Float(v) => Some(*v),
        Tag::Double(v) => Some(*v as f32),
        Tag::Int(v) => Some(*v as f32),
        _ => None,
    }
}

/// Entity/player UUID as the vanilla four-int array.
fn uuid_tag(uuid: &Uuid) -> Tag {
    let b = uuid.0;
    Tag::IntArray(vec![
        i32::from_be_bytes([b[0], b[1], b[2], b[3]]),
        i32::from_be_bytes([b[4], b[5], b[6], b[7]]),
        i32::from_be_bytes([b[8], b[9], b[10], b[11]]),
        i32::from_be_bytes([b[12], b[13], b[14], b[15]]),
    ])
}

fn tag_uuid(tag: &Tag) -> Option<Uuid> {
    let Tag::IntArray(parts) = tag else { return None };
    if parts.len() != 4 {
        return None;
    }
    let mut bytes = [0u8; 16];
    for (i, part) in parts.iter().enumerate() {
        bytes[i * 4..i * 4 + 4].copy_from_slice(&part.to_be_bytes());
    }
    Some(Uuid::from_bytes(bytes))
}

/// Parses an absolute or `~`/`~N` relative coordinate as a float.
fn parse_coord_f64(text: &str, base: f64) -> Option<f64> {
    match text.strip_prefix('~') {
        Some(rest) => {
            if rest.is_empty() {
                Some(base)
            } else {
                rest.parse::<f64>().ok().map(|value| base + value)
            }
        }
        None => text.parse::<f64>().ok(),
    }
}

fn is_gravity_block(name: &str) -> bool {
    matches!(name, "minecraft:sand" | "minecraft:red_sand" | "minecraft:gravel") || name.ends_with("_concrete_powder")
}

fn is_support_plant(name: &str) -> bool {
    matches!(
        name,
        "minecraft:short_grass"
            | "minecraft:poppy"
            | "minecraft:dandelion"
            | "minecraft:oak_sapling"
            | "minecraft:birch_sapling"
    )
}

fn is_plant_support(state: u32) -> bool {
    matches!(
        data::block_name(state),
        Some(
            "minecraft:grass_block"
                | "minecraft:dirt"
                | "minecraft:coarse_dirt"
                | "minecraft:podzol"
                | "minecraft:rooted_dirt"
                | "minecraft:mycelium"
                | "minecraft:moss_block"
                | "minecraft:mud"
                | "minecraft:farmland"
        )
    )
}

/// Item dropped when a block is broken in survival (simplified loot table).
fn block_drop(state: u32) -> Option<ItemStack> {
    let name = data::block_name(state)?;
    // The upper half of a door does not drop an item.
    if name.ends_with("_door") && prop_value(state, "half") == Some("upper") {
        return None;
    }
    let dropped = match name {
        "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air" | "minecraft:water" | "minecraft:lava"
        | "minecraft:fire" | "minecraft:soul_fire" => return None,
        "minecraft:grass_block" => "minecraft:dirt",
        "minecraft:stone" => "minecraft:cobblestone",
        "minecraft:deepslate" => "minecraft:cobbled_deepslate",
        "minecraft:coal_ore" | "minecraft:deepslate_coal_ore" => "minecraft:coal",
        "minecraft:iron_ore" | "minecraft:deepslate_iron_ore" => "minecraft:raw_iron",
        "minecraft:copper_ore" | "minecraft:deepslate_copper_ore" => "minecraft:raw_copper",
        "minecraft:gold_ore" | "minecraft:deepslate_gold_ore" => "minecraft:raw_gold",
        "minecraft:diamond_ore" | "minecraft:deepslate_diamond_ore" => "minecraft:diamond",
        "minecraft:redstone_ore" | "minecraft:deepslate_redstone_ore" => "minecraft:redstone",
        "minecraft:lapis_ore" | "minecraft:deepslate_lapis_ore" => "minecraft:lapis_lazuli",
        "minecraft:emerald_ore" | "minecraft:deepslate_emerald_ore" => "minecraft:emerald",
        "minecraft:oak_leaves" => "minecraft:oak_sapling",
        "minecraft:birch_leaves" => "minecraft:birch_sapling",
        "minecraft:short_grass" | "minecraft:tall_grass" | "minecraft:fern" | "minecraft:large_fern" => "minecraft:wheat_seeds",
        other => other,
    };
    let id = data::item_id(dropped)?;
    Some(ItemStack::new(id, 1))
}

/// State placed for an item: logs follow the clicked face, stairs and slabs
/// follow the player's yaw and the clicked half. Other blocks use the default
/// state. Properties that depend on neighbours (stair shape, double slabs,
/// waterlogged state) are not computed.
fn placed_state_for(item_name: &str, face: i32, yaw: f32) -> Option<u32> {
    // Redstone dust is an item without a same-named block: it places wire.
    if item_name == "minecraft:redstone" {
        return data::block_state(
            "minecraft:redstone_wire",
            &[("north", "none"), ("south", "none"), ("east", "none"), ("west", "none"), ("power", "0")],
        );
    }
    let default = data::block_default(item_name)?;
    let short = item_name.strip_prefix("minecraft:").unwrap_or(item_name);
    if short.ends_with("_button") {
        let (btn_face, btn_facing) = match face {
            0 => ("ceiling", stairs_facing(yaw)),
            1 => ("floor", stairs_facing(yaw)),
            2 => ("wall", "north"),
            3 => ("wall", "south"),
            4 => ("wall", "west"),
            5 => ("wall", "east"),
            _ => ("wall", "north"),
        };
        if let Some(state) = data::block_state(item_name, &[("face", btn_face), ("facing", btn_facing), ("powered", "false")]) {
            return Some(state);
        }
    }
    if item_name == "minecraft:repeater" {
        if let Some(state) = data::block_state(
            "minecraft:repeater",
            &[("delay", "1"), ("facing", stairs_facing(yaw)), ("locked", "false"), ("powered", "false")],
        ) {
            return Some(state);
        }
    }
    if short.ends_with("_trapdoor") {
        let half = if face == 0 { "top" } else { "bottom" };
        if let Some(state) = data::block_state(
            item_name,
            &[("facing", stairs_facing(yaw)), ("half", half), ("open", "false"), ("powered", "false"), ("waterlogged", "false")],
        ) {
            return Some(state);
        }
    }
    if short.ends_with("_fence_gate") {
        if let Some(state) = data::block_state(
            item_name,
            &[("facing", stairs_facing(yaw)), ("in_wall", "false"), ("open", "false"), ("powered", "false")],
        ) {
            return Some(state);
        }
    }
    if short.ends_with("_log") || short.ends_with("_wood") || short.ends_with("_stem") || short.ends_with("_hyphae") {
        let axis = match face {
            0 | 1 => "y",
            2 | 3 => "z",
            4 | 5 => "x",
            _ => "y",
        };
        if let Some(state) = data::block_state(item_name, &[("axis", axis)]) {
            return Some(state);
        }
    }
    if short.ends_with("_stairs") {
        let half = if face == 0 { "top" } else { "bottom" };
        if let Some(state) = data::block_state(
            item_name,
            &[("facing", stairs_facing(yaw)), ("half", half), ("shape", "straight"), ("waterlogged", "false")],
        ) {
            return Some(state);
        }
    }
    if short.ends_with("_slab") {
        let kind = if face == 0 { "top" } else { "bottom" };
        if let Some(state) = data::block_state(item_name, &[("type", kind), ("waterlogged", "false")]) {
            return Some(state);
        }
    }
    Some(default)
}

/// Property value of a block state (`key=value` pairs sorted by key).
fn prop_value(state: u32, key: &str) -> Option<&'static str> {
    let (_, props) = data::block_state_info(state)?;
    for pair in props.split(',') {
        if let Some((k, v)) = pair.split_once('=') {
            if k == key {
                return Some(v);
            }
        }
    }
    None
}

/// Copy of a block state with the given properties replaced or appended.
fn state_with_props(state: u32, updates: &[(&str, &str)]) -> Option<u32> {
    let (name, props) = data::block_state_info(state)?;
    let mut pairs: Vec<(&str, &str)> = props
        .split(',')
        .filter_map(|pair| pair.split_once('='))
        .collect();
    for &(key, value) in updates {
        if let Some(slot) = pairs.iter_mut().find(|(k, _)| *k == key) {
            slot.1 = value;
        } else {
            pairs.push((key, value));
        }
    }
    data::block_state(name, &pairs)
}

/// Horizontal unit offset of a repeater's output side.
fn repeater_facing_delta(state: u32) -> (i32, i32) {
    match prop_value(state, "facing") {
        Some("north") => (0, -1),
        Some("south") => (0, 1),
        Some("west") => (-1, 0),
        Some("east") => (1, 0),
        _ => (0, -1),
    }
}

/// Stairs face the player. Yaw 0 looks toward +Z (south), 90 toward -X (west).
fn stairs_facing(yaw: f32) -> &'static str {
    let yaw = yaw.rem_euclid(360.0);
    if !(45.0..315.0).contains(&yaw) {
        "north"
    } else if yaw < 135.0 {
        "east"
    } else if yaw < 225.0 {
        "south"
    } else {
        "west"
    }
}

fn parse_gamemode(text: &str) -> Option<u8> {
    match text.to_ascii_lowercase().as_str() {
        "survival" | "s" | "0" => Some(0),
        "creative" | "c" | "1" => Some(1),
        "adventure" | "a" | "2" => Some(2),
        "spectator" | "sp" | "3" => Some(3),
        _ => gamemode_id(text),
    }
}

