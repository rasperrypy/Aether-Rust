//! Aether Server: a native Rust Minecraft Java Edition 26.3 server.
//!
//! The crate is split into a network connection layer ([`connection`]), the
//! authoritative game core ([`core`]) and the command definitions
//! ([`commands`]). [`run`] wires everything together for the binary.

pub mod commands;
pub mod connection;
pub mod containers;
pub mod core;
pub mod http;
pub mod mobs;
pub mod recipes;
pub mod rcon;

use std::collections::HashSet;
use std::error::Error;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicUsize;
use std::sync::{Arc, Mutex, MutexGuard};

use aether_auth as _;
use aether_config::Config;
use aether_crypto::ServerKey;
use aether_data::KnownIds;
use aether_network as _;
use aether_protocol::packets::GameProfile;
use aether_storage as _;
use tokio::net::TcpListener;
use tokio::sync::{mpsc, oneshot, watch};
use tracing::{error, info, warn};

/// Runtime access lists (operators, whitelist, bans). Initialized from the
/// configuration file and changed by commands while the server runs.
pub struct Access {
    /// Lowercase operator names.
    pub ops: HashSet<String>,
    /// Lowercase whitelisted names.
    pub whitelist: HashSet<String>,
    /// Lowercase banned names.
    pub banned: HashSet<String>,
    pub whitelist_enabled: bool,
}

/// On-disk form of the runtime access lists (`<world>/access.json`).
#[derive(serde::Serialize, serde::Deserialize)]
struct AccessFile {
    ops: Vec<String>,
    whitelist: Vec<String>,
    banned: Vec<String>,
    whitelist_enabled: bool,
}

impl Access {
    pub fn from_config(config: &Config) -> Access {
        Access {
            ops: config.ops.iter().map(|n| n.to_ascii_lowercase()).collect(),
            whitelist: config.whitelist.iter().map(|n| n.to_ascii_lowercase()).collect(),
            banned: HashSet::new(),
            whitelist_enabled: config.whitelist_enabled,
        }
    }

    /// Replaces the lists with `<world>/access.json` when that file exists.
    /// The configuration file supplies the initial values for a new world.
    pub fn apply_file(&mut self, world_dir: &Path) {
        let path = world_dir.join("access.json");
        let Ok(text) = std::fs::read_to_string(&path) else { return };
        match serde_json::from_str::<AccessFile>(&text) {
            Ok(file) => {
                self.ops = file.ops.into_iter().map(|n| n.to_ascii_lowercase()).collect();
                self.whitelist = file.whitelist.into_iter().map(|n| n.to_ascii_lowercase()).collect();
                self.banned = file.banned.into_iter().map(|n| n.to_ascii_lowercase()).collect();
                self.whitelist_enabled = file.whitelist_enabled;
            }
            Err(e) => warn!("ignoring invalid access file {}: {}", path.display(), e),
        }
    }

    /// Saves ops, whitelist, bans and the whitelist flag atomically.
    pub fn save(&self, world_dir: &Path) -> Result<(), String> {
        let sorted = |set: &HashSet<String>| -> Vec<String> {
            let mut names: Vec<String> = set.iter().cloned().collect();
            names.sort();
            names
        };
        let file = AccessFile {
            ops: sorted(&self.ops),
            whitelist: sorted(&self.whitelist),
            banned: sorted(&self.banned),
            whitelist_enabled: self.whitelist_enabled,
        };
        let text = serde_json::to_vec_pretty(&file).map_err(|e| e.to_string())?;
        aether_storage::write_atomic(&world_dir.join("access.json"), &text).map_err(|e| e.to_string())
    }
}

/// State shared between the core and the connection tasks.
pub struct Shared {
    /// Live configuration, shared with connection tasks so a reload changes
    /// the MOTD, player limit and login settings of new connections.
    pub config: Mutex<Config>,
    pub online: AtomicUsize,
    pub events: mpsc::UnboundedSender<CoreEvent>,
    pub access: Mutex<Access>,
    pub shutdown: watch::Sender<bool>,
    pub server_key: ServerKey,
    /// Latest metrics snapshot, published by the core for the HTTP endpoint.
    pub metrics: Mutex<Option<aether_metrics::MetricsSnapshot>>,
}

impl Shared {
    pub fn config(&self) -> MutexGuard<'_, Config> {
        self.config.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn access(&self) -> MutexGuard<'_, Access> {
        self.access.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn is_op(&self, name: &str) -> bool {
        self.access().ops.contains(&name.to_ascii_lowercase())
    }

    pub fn is_banned(&self, name: &str) -> bool {
        self.access().banned.contains(&name.to_ascii_lowercase())
    }

    /// Returns true when the player may join according to the whitelist.
    pub fn whitelist_allows(&self, name: &str) -> bool {
        let access = self.access();
        !access.whitelist_enabled || access.whitelist.contains(&name.to_ascii_lowercase())
    }
}

/// A pending play-state registration sent from a connection task.
pub struct JoinRequest {
    pub conn: u64,
    pub profile: GameProfile,
    pub outbound: mpsc::Sender<Vec<u8>>,
    /// Reply with the entity id, or with a disconnect reason on rejection.
    pub reply: oneshot::Sender<Result<i32, aether_nbt::Tag>>,
}

/// Events handled by the core loop.
pub enum CoreEvent {
    Join(JoinRequest),
    Packet { conn: u64, data: Vec<u8> },
    ReaderClosed { conn: u64 },
    WriterFailed { conn: u64 },
    Console(String),
    /// RCON command; the core sends the console response back on `reply`.
    Rcon { command: String, reply: oneshot::Sender<String> },
}

/// Runs the server until it is stopped (`/stop`, console `stop` or Ctrl+C).
pub async fn run(config_path: PathBuf) -> Result<(), Box<dyn Error + Send + Sync>> {
    let (mut config, created) = Config::load_or_create(&config_path)?;
    config.sanitize();
    if created {
        info!("created default configuration at {}", config_path.display());
    }

    let world_dir = PathBuf::from(&config.world_dir);
    std::fs::create_dir_all(&world_dir)?;
    let level_path = world_dir.join("level.dat");
    let ids = KnownIds::load();
    let level_type = if config.is_flat() { aether_world::LevelType::Flat } else { aether_world::LevelType::Default };
    let mut world = aether_world::World::with_level_type(ids, config.seed, level_type);
    let mut spawn = world.find_spawn();
    if level_path.exists() {
        match aether_storage::read_gzip_nbt(&level_path) {
            Ok(root) => {
                if let Some(data) = aether_storage::level_data(&root) {
                    if let Some(time) = data.get_i64("Time") {
                        world.time = time;
                    }
                    if let Some(pos) = data
                        .get_compound("spawn")
                        .and_then(|s| s.get("pos"))
                        .and_then(|t| t.as_list())
                    {
                        if pos.len() == 3 {
                            if let (Some(x), Some(y), Some(z)) = (
                                pos[0].as_int().map(|v| v as i32),
                                pos[1].as_int().map(|v| v as i32),
                                pos[2].as_int().map(|v| v as i32),
                            ) {
                                spawn = (x, y, z);
                            }
                        }
                    }
                }
            }
            Err(e) => warn!("cannot read {}: {} (using defaults)", level_path.display(), e),
        }
    } else {
        let root = aether_storage::default_level_root(
            &config.level_name,
            config.seed,
            config.gamemode_id(),
            config.difficulty_id(),
            spawn,
        );
        aether_storage::write_gzip_nbt_atomic(&level_path, "", &root)?;
    }

    let region_dir = aether_storage::overworld_region_dir(&world_dir);
    let legacy_dir = aether_storage::legacy_region_dir(&world_dir);

    let (events_tx, events_rx) = mpsc::unbounded_channel();
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let server_key = ServerKey::generate().map_err(|e| format!("RSA key generation failed: {}", e))?;
    let mut access = Access::from_config(&config);
    access.apply_file(&world_dir);
    let shared = Arc::new(Shared {
        config: Mutex::new(config.clone()),
        online: AtomicUsize::new(0),
        events: events_tx.clone(),
        access: Mutex::new(access),
        shutdown: shutdown_tx.clone(),
        server_key,
        metrics: Mutex::new(None),
    });

    let core = core::Core::new(
        shared.clone(),
        config.clone(),
        world,
        world_dir.clone(),
        region_dir.clone(),
        legacy_dir.clone(),
        level_path.clone(),
        spawn,
        config_path.clone(),
    );
    let core_task = tokio::spawn(core.run(events_rx, shutdown_rx.clone()));

    // Optional Source RCON server.
    if config.rcon_enabled {
        if config.rcon_password.is_empty() {
            warn!("rcon_enabled is true but rcon_password is empty; RCON is disabled");
        } else {
            let shared = shared.clone();
            let bind = config.rcon_bind.clone();
            let shutdown = shutdown_rx.clone();
            tokio::spawn(async move {
                if let Err(e) = rcon::run(shared, bind, shutdown).await {
                    error!("RCON server failed: {}", e);
                }
            });
        }
    }
    // Optional HTTP metrics endpoint.
    if !config.http_metrics_bind.is_empty() {
        let shared = shared.clone();
        let bind = config.http_metrics_bind.clone();
        let shutdown = shutdown_rx.clone();
        tokio::spawn(async move {
            if let Err(e) = http::run(shared, bind, shutdown).await {
                error!("HTTP metrics server failed: {}", e);
            }
        });
    }

    // Console input: "stop", "save", "list", "metrics", "say", "reload".
    {
        let events = events_tx.clone();
        tokio::spawn(async move {
            use tokio::io::AsyncBufReadExt;
            let stdin = tokio::io::BufReader::new(tokio::io::stdin());
            let mut lines = stdin.lines();
            while let Ok(Some(line)) = lines.next_line().await {
                if events.send(CoreEvent::Console(line)).is_err() {
                    break;
                }
            }
        });
    }
    // Ctrl+C: graceful shutdown.
    {
        let shutdown = shutdown_tx.clone();
        tokio::spawn(async move {
            if tokio::signal::ctrl_c().await.is_ok() {
                info!("interrupt received, shutting down");
                let _ = shutdown.send(true);
            }
        });
    }

    let listener = TcpListener::bind(&config.bind).await?;
    let local_addr = listener.local_addr()?;
    info!(
        "Aether Server {} (Minecraft {} protocol {}) listening on {}",
        env!("CARGO_PKG_VERSION"),
        aether_protocol::ids::VERSION_NAME,
        aether_protocol::PROTOCOL_VERSION,
        local_addr
    );
    info!(
        "world: {} | online-mode: {} | view-distance: {} | max-players: {}",
        world_dir.display(),
        config.online_mode,
        config.view_distance,
        config.max_players
    );

    let mut shutdown_rx_accept = shutdown_rx.clone();
    let mut next_conn: u64 = 1;
    loop {
        tokio::select! {
            biased;
            changed = shutdown_rx_accept.changed() => {
                if changed.is_err() || *shutdown_rx_accept.borrow() {
                    break;
                }
            }
            accepted = listener.accept() => {
                match accepted {
                    Ok((stream, peer)) => {
                        let conn_id = next_conn;
                        next_conn += 1;
                        let shared = shared.clone();
                        tokio::spawn(async move {
                            connection::handle(stream, shared, conn_id).await;
                            let _ = peer;
                        });
                    }
                    Err(e) => {
                        error!("accept failed: {}", e);
                        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                    }
                }
            }
        }
    }
    drop(listener);
    // The core saves the world and disconnects players on shutdown.
    match core_task.await {
        Ok(()) => {}
        Err(e) => error!("core task failed: {}", e),
    }
    info!("server stopped");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn access_file_roundtrip() {
        let dir = std::env::temp_dir().join(format!("aether-access-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut config = Config::default();
        config.ops.push("Alice".into());
        config.whitelist.push("Bob".into());
        let mut access = Access::from_config(&config);
        assert!(access.ops.contains("alice"));
        assert!(access.whitelist.contains("bob"));
        access.banned.insert("eve".into());
        access.whitelist.insert("carol".into());
        access.whitelist_enabled = true;
        access.save(&dir).unwrap();

        let mut loaded = Access::from_config(&Config::default());
        assert!(!loaded.whitelist_enabled);
        loaded.apply_file(&dir);
        assert!(loaded.ops.contains("alice"));
        assert!(loaded.whitelist.contains("bob") && loaded.whitelist.contains("carol"));
        assert!(loaded.banned.contains("eve"));
        assert!(loaded.whitelist_enabled);
        let text = std::fs::read_to_string(dir.join("access.json")).unwrap();
        assert!(text.contains("eve") && text.contains("alice"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
