//! Server configuration (`aether.toml`).

use std::path::Path;

use serde::{Deserialize, Serialize};

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("cannot read configuration: {0}")]
    Io(#[from] std::io::Error),
    #[error("invalid TOML configuration: {0}")]
    Parse(#[from] toml::de::Error),
    #[error("cannot serialize configuration: {0}")]
    Serialize(#[from] toml::ser::Error),
}

/// Persistent server settings. Unknown keys are rejected so that typos are
/// reported instead of being silently ignored.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// Listen address. Keep the loopback address unless you really need to
    /// expose the server on your network.
    pub bind: String,
    /// Message shown in the server list and tab list.
    pub motd: String,
    /// Maximum number of players in the server list and on join.
    pub max_players: u32,
    /// Chunk view radius sent to clients (2 to 8).
    pub view_distance: i32,
    /// Simulation distance reported to clients (clamped to view distance).
    pub simulation_distance: i32,
    /// Enable Mojang session authentication (encryption + hasJoined).
    pub online_mode: bool,
    /// Compression threshold in bytes; -1 disables compression.
    pub compression_threshold: i32,
    /// World directory, relative to the working directory.
    pub world_dir: String,
    /// Level name written to level.dat.
    pub level_name: String,
    /// World seed (used by the default terrain generator and sent to clients).
    pub seed: i64,
    /// World generator: `default` (hills, water, trees) or `flat` (superflat).
    pub level_type: String,
    /// Default difficulty: peaceful, easy, normal or hard.
    pub difficulty: String,
    /// Default game mode: survival, creative, adventure or spectator.
    pub gamemode: String,
    /// Operator names (allows management commands).
    pub ops: Vec<String>,
    /// Enforce the whitelist for logins.
    pub whitelist_enabled: bool,
    /// Allowed player names when the whitelist is enabled.
    pub whitelist: Vec<String>,
    /// Interval between automatic world saves, in seconds (0 disables).
    pub autosave_seconds: u64,
    /// Seconds without a keep-alive answer before a player is kicked.
    pub keepalive_timeout_seconds: u64,
    /// Spawn passive animals (cow, pig, sheep, chicken, rabbit) near players.
    pub spawn_passive_mobs: bool,
    /// Enable the Source RCON server (console commands over TCP).
    #[serde(default)]
    pub rcon_enabled: bool,
    /// RCON listen address (restart required to change).
    #[serde(default = "default_rcon_bind")]
    pub rcon_bind: String,
    /// RCON password; RCON is disabled while this is empty.
    #[serde(default)]
    pub rcon_password: String,
    /// Optional HTTP listen address for Prometheus-style `/metrics` (empty disables).
    #[serde(default)]
    pub http_metrics_bind: String,
}

fn default_rcon_bind() -> String {
    "127.0.0.1:25575".to_string()
}

impl Default for Config {
    fn default() -> Self {
        Config {
            bind: "127.0.0.1:25565".to_string(),
            motd: "Aether Server 26.3".to_string(),
            max_players: 20,
            view_distance: 4,
            simulation_distance: 4,
            online_mode: false,
            compression_threshold: 256,
            world_dir: "world".to_string(),
            level_name: "aether".to_string(),
            seed: 0,
            level_type: "default".to_string(),
            difficulty: "easy".to_string(),
            gamemode: "survival".to_string(),
            ops: Vec::new(),
            whitelist_enabled: false,
            whitelist: Vec::new(),
            autosave_seconds: 300,
            keepalive_timeout_seconds: 30,
            spawn_passive_mobs: true,
            rcon_enabled: false,
            rcon_bind: default_rcon_bind(),
            rcon_password: String::new(),
            http_metrics_bind: String::new(),
        }
    }
}

impl Config {
    /// Loads the configuration file, creating it with defaults when missing.
    /// Returns the configuration and a flag telling whether the file was
    /// created by this call.
    pub fn load_or_create(path: &Path) -> Result<(Config, bool), ConfigError> {
        if !path.exists() {
            let config = Config::default();
            if let Some(parent) = path.parent() {
                if !parent.as_os_str().is_empty() {
                    std::fs::create_dir_all(parent)?;
                }
            }
            config.save(path)?;
            return Ok((config, true));
        }
        let text = std::fs::read_to_string(path)?;
        let mut config: Config = toml::from_str(&text)?;
        config.sanitize();
        Ok((config, false))
    }

    /// Writes the configuration file.
    pub fn save(&self, path: &Path) -> Result<(), ConfigError> {
        let text = toml::to_string_pretty(self)?;
        std::fs::write(path, text)?;
        Ok(())
    }

    /// Clamps out-of-range values from a hand-edited file.
    pub fn sanitize(&mut self) {
        self.view_distance = self.view_distance.clamp(2, 8);
        self.simulation_distance = self.simulation_distance.clamp(2, self.view_distance);
        self.compression_threshold = self.compression_threshold.clamp(-1, 1 << 20);
        if self.max_players == 0 {
            self.max_players = 1;
        }
        if self.motd.chars().count() > 256 {
            self.motd = self.motd.chars().take(256).collect();
        }
        if !self.world_dir.is_empty() && self.world_dir.parse::<std::path::PathBuf>().is_err() {
            self.world_dir = "world".to_string();
        }
        if difficulty_id(&self.difficulty).is_none() {
            self.difficulty = "easy".to_string();
        }
        if gamemode_id(&self.gamemode).is_none() {
            self.gamemode = "survival".to_string();
        }
        self.level_type = self.level_type.to_ascii_lowercase();
        if self.level_type == "superflat" {
            self.level_type = "flat".to_string();
        }
        if self.level_type != "flat" && self.level_type != "default" {
            self.level_type = "default".to_string();
        }
        self.rcon_bind = self.rcon_bind.trim().to_string();
        if self.rcon_bind.is_empty() {
            self.rcon_bind = default_rcon_bind();
        }
        self.http_metrics_bind = self.http_metrics_bind.trim().to_string();
    }

    /// True when the world uses the superflat generator.
    pub fn is_flat(&self) -> bool {
        self.level_type == "flat"
    }

    pub fn difficulty_id(&self) -> u8 {
        difficulty_id(&self.difficulty).unwrap_or(1)
    }

    pub fn gamemode_id(&self) -> u8 {
        gamemode_id(&self.gamemode).unwrap_or(0)
    }

    pub fn is_op(&self, name: &str) -> bool {
        self.ops.iter().any(|op| op.eq_ignore_ascii_case(name))
    }
}

/// Maps a difficulty name to its protocol/level.dat id.
pub fn difficulty_id(name: &str) -> Option<u8> {
    match name.to_ascii_lowercase().as_str() {
        "peaceful" => Some(0),
        "easy" => Some(1),
        "normal" => Some(2),
        "hard" => Some(3),
        _ => None,
    }
}

/// Maps a game mode name to its protocol/level.dat id.
pub fn gamemode_id(name: &str) -> Option<u8> {
    match name.to_ascii_lowercase().as_str() {
        "survival" => Some(0),
        "creative" => Some(1),
        "adventure" => Some(2),
        "spectator" => Some(3),
        _ => None,
    }
}

/// Maps a game mode id to its canonical name.
pub fn gamemode_name(id: u8) -> &'static str {
    match id {
        0 => "survival",
        1 => "creative",
        2 => "adventure",
        3 => "spectator",
        _ => "survival",
    }
}

/// Maps a difficulty id to its canonical name.
pub fn difficulty_name(id: u8) -> &'static str {
    match id {
        0 => "peaceful",
        1 => "easy",
        2 => "normal",
        3 => "hard",
        _ => "easy",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_valid() {
        let mut config = Config::default();
        config.sanitize();
        assert_eq!(config, Config::default());
        assert_eq!(config.difficulty_id(), 1);
        assert_eq!(config.gamemode_id(), 0);
    }

    #[test]
    fn roundtrip_and_clamp() {
        let dir = std::env::temp_dir().join(format!("aether-config-test-{}", std::process::id()));
        let path = dir.join("aether.toml");
        let _ = std::fs::remove_dir_all(&dir);
        let (mut config, created) = Config::load_or_create(&path).unwrap();
        assert!(created);
        config.view_distance = 99;
        config.simulation_distance = 99;
        config.save(&path).unwrap();
        let (loaded, created) = Config::load_or_create(&path).unwrap();
        assert!(!created);
        assert_eq!(loaded.view_distance, 8);
        assert_eq!(loaded.simulation_distance, 8);
        assert_eq!(loaded.motd, config.motd);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rejects_unknown_keys() {
        let err = toml::from_str::<Config>("unknown_key = 1").unwrap_err();
        assert!(err.to_string().contains("unknown"));
    }

    #[test]
    fn ops_endpoints_default_off_and_reload() {
        let text = "motd = \"Hello\"\nmax_players = 12\n";
        let mut config: Config = toml::from_str(text).unwrap();
        config.sanitize();
        assert!(!config.rcon_enabled);
        assert_eq!(config.rcon_bind, "127.0.0.1:25575");
        assert!(config.rcon_password.is_empty());
        assert!(config.http_metrics_bind.is_empty());
        assert_eq!(config.max_players, 12);
        assert_eq!(config.motd, "Hello");
    }

    #[test]
    fn ops_are_case_insensitive() {
        let mut config = Config::default();
        config.ops.push("Alice".into());
        assert!(config.is_op("alice"));
        assert!(!config.is_op("bob"));
    }
}
