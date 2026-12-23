//! Mob definitions used by the core simulation.
//!
//! Aether simulates five passive animals (cow, pig, sheep, chicken, rabbit)
//! and four hostile mobs (zombie, skeleton, creeper, spider) with simple
//! wandering and chasing AI, melee or ranged attacks and fixed drops.
//! Breeding, taming and variant data are not implemented (see
//! `KNOWN_LIMITATIONS.md`).

/// Static description of a mob kind.
pub struct MobKind {
    /// Entity type registry name (also used by `/summon`).
    pub id: &'static str,
    /// Maximum health in half-hearts.
    pub health: f32,
    /// Fixed drops as `(item name, count)` pairs.
    pub drops: &'static [(&'static str, i32)],
    /// Hostile mobs spawn in the dark, chase players and attack them.
    pub hostile: bool,
    /// Melee damage (normal difficulty) or arrow damage for ranged mobs.
    pub attack_damage: f32,
    /// Minimum ticks between two attacks.
    pub attack_interval: i32,
    /// Distance in blocks at which the mob notices and chases a player.
    pub follow_range: f64,
    /// Walking speed in blocks per tick while chasing or wandering.
    pub speed: f64,
    /// Shoots arrows instead of melee attacks.
    pub ranged: bool,
    /// Starts a fuse near a player and explodes.
    pub explodes: bool,
    /// Burns in direct daylight (zombies and skeletons).
    pub burns_in_daylight: bool,
}

const PASSIVE: (bool, f32, i32, f64, f64, bool, bool, bool) = (false, 0.0, 20, 0.0, 0.11, false, false, false);

pub const COW: MobKind = MobKind {
    id: "minecraft:cow",
    health: 10.0,
    drops: &[("minecraft:leather", 1), ("minecraft:beef", 1)],
    hostile: PASSIVE.0,
    attack_damage: PASSIVE.1,
    attack_interval: PASSIVE.2,
    follow_range: PASSIVE.3,
    speed: PASSIVE.4,
    ranged: PASSIVE.5,
    explodes: PASSIVE.6,
    burns_in_daylight: PASSIVE.7,
};

pub const PIG: MobKind = MobKind {
    id: "minecraft:pig",
    health: 10.0,
    drops: &[("minecraft:porkchop", 1)],
    ..COW
};

pub const SHEEP: MobKind = MobKind {
    id: "minecraft:sheep",
    health: 8.0,
    drops: &[("minecraft:white_wool", 1), ("minecraft:mutton", 1)],
    ..COW
};

pub const CHICKEN: MobKind = MobKind {
    id: "minecraft:chicken",
    health: 4.0,
    drops: &[("minecraft:feather", 1), ("minecraft:chicken", 1)],
    ..COW
};

pub const RABBIT: MobKind = MobKind {
    id: "minecraft:rabbit",
    health: 3.0,
    drops: &[("minecraft:rabbit_hide", 1), ("minecraft:rabbit", 1)],
    ..COW
};

pub const ZOMBIE: MobKind = MobKind {
    id: "minecraft:zombie",
    health: 20.0,
    drops: &[("minecraft:rotten_flesh", 1)],
    hostile: true,
    attack_damage: 3.0,
    attack_interval: 20,
    follow_range: 16.0,
    speed: 0.105,
    ranged: false,
    explodes: false,
    burns_in_daylight: true,
};

pub const SKELETON: MobKind = MobKind {
    id: "minecraft:skeleton",
    health: 20.0,
    drops: &[("minecraft:bone", 1), ("minecraft:arrow", 1)],
    hostile: true,
    attack_damage: 3.0,
    attack_interval: 40,
    follow_range: 14.0,
    speed: 0.1,
    ranged: true,
    explodes: false,
    burns_in_daylight: true,
};

pub const CREEPER: MobKind = MobKind {
    id: "minecraft:creeper",
    health: 20.0,
    drops: &[("minecraft:gunpowder", 1)],
    hostile: true,
    attack_damage: 0.0,
    attack_interval: 0,
    follow_range: 12.0,
    speed: 0.115,
    ranged: false,
    explodes: true,
    burns_in_daylight: false,
};

pub const SPIDER: MobKind = MobKind {
    id: "minecraft:spider",
    health: 16.0,
    drops: &[("minecraft:string", 1), ("minecraft:spider_eye", 1)],
    hostile: true,
    attack_damage: 2.0,
    attack_interval: 20,
    follow_range: 12.0,
    speed: 0.16,
    ranged: false,
    explodes: false,
    burns_in_daylight: false,
};

/// All passive mob kinds that can spawn naturally and be summoned.
pub const PASSIVE_MOBS: &[MobKind] = &[COW, PIG, SHEEP, CHICKEN, RABBIT];

/// All hostile mob kinds that spawn in the dark and can be summoned.
pub const HOSTILE_MOBS: &[MobKind] = &[ZOMBIE, SKELETON, CREEPER, SPIDER];

/// Every supported mob kind.
pub const ALL_MOBS: &[MobKind] = &[COW, PIG, SHEEP, CHICKEN, RABBIT, ZOMBIE, SKELETON, CREEPER, SPIDER];

/// Finds a mob kind by name (`cow`, `zombie` or `minecraft:cow`).
pub fn find(name: &str) -> Option<&'static MobKind> {
    let short = name.strip_prefix("minecraft:").unwrap_or(name);
    ALL_MOBS
        .iter()
        .find(|kind| kind.id.strip_prefix("minecraft:").unwrap_or(kind.id).eq_ignore_ascii_case(short))
}

/// Finds a mob kind by its registry id (`minecraft:zombie`).
pub fn find_by_id(id: &str) -> Option<&'static MobKind> {
    ALL_MOBS.iter().find(|kind| kind.id == id)
}

/// Short names (`cow`, `zombie`, ...) for command suggestions.
pub fn short_names() -> Vec<&'static str> {
    ALL_MOBS.iter().map(|kind| kind.id.strip_prefix("minecraft:").unwrap_or(kind.id)).collect()
}

/// Every supported mob kind name as a comma-separated list for messages.
pub fn supported_list() -> String {
    short_names().join(", ")
}

/// Display name for death messages (`Zombie`, `Cow`, ...).
pub fn display_name(kind: &MobKind) -> String {
    let short = kind.id.strip_prefix("minecraft:").unwrap_or(kind.id);
    let mut chars = short.chars();
    match chars.next() {
        Some(first) => format!("{}{}", first.to_ascii_uppercase(), chars.as_str()),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mob_kinds_are_consistent() {
        assert_eq!(PASSIVE_MOBS.len(), 5);
        assert_eq!(HOSTILE_MOBS.len(), 4);
        assert_eq!(ALL_MOBS.len(), 9);
        assert_eq!(find("cow").map(|k| k.id), Some("minecraft:cow"));
        assert_eq!(find("minecraft:Sheep").map(|k| k.id), Some("minecraft:sheep"));
        assert_eq!(find("zombie").map(|k| k.id), Some("minecraft:zombie"));
        assert_eq!(find_by_id("minecraft:creeper").map(|k| k.id), Some("minecraft:creeper"));
        assert!(find("enderman").is_none());
        for kind in ALL_MOBS {
            assert!(aether_data::entity_type_id(kind.id).is_some(), "entity id for {}", kind.id);
            assert!(kind.health > 0.0);
            for (item, count) in kind.drops {
                assert!(aether_data::item_id(item).is_some(), "drop item {}", item);
                assert!(*count > 0);
            }
        }
        for kind in HOSTILE_MOBS {
            assert!(kind.hostile && kind.follow_range > 0.0 && kind.speed > 0.0);
            assert!(kind.ranged || kind.explodes || kind.attack_damage > 0.0);
        }
        assert_eq!(display_name(&ZOMBIE), "Zombie");
    }
}
