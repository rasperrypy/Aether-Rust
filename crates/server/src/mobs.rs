//! Passive mob definitions used by the core simulation.
//!
//! Aether simulates five passive animals with simple wandering AI, health and
//! fixed drops. Hostile mobs, breeding, taming and variant data are not
//! implemented (see `KNOWN_LIMITATIONS.md`).

/// Static description of a passive mob kind.
pub struct MobKind {
    /// Entity type registry name (also used by `/summon`).
    pub id: &'static str,
    /// Maximum health in half-hearts.
    pub health: f32,
    /// Fixed drops as `(item name, count)` pairs.
    pub drops: &'static [(&'static str, i32)],
}

pub const COW: MobKind = MobKind {
    id: "minecraft:cow",
    health: 10.0,
    drops: &[("minecraft:leather", 1), ("minecraft:beef", 1)],
};

pub const PIG: MobKind = MobKind {
    id: "minecraft:pig",
    health: 10.0,
    drops: &[("minecraft:porkchop", 1)],
};

pub const SHEEP: MobKind = MobKind {
    id: "minecraft:sheep",
    health: 8.0,
    drops: &[("minecraft:white_wool", 1), ("minecraft:mutton", 1)],
};

pub const CHICKEN: MobKind = MobKind {
    id: "minecraft:chicken",
    health: 4.0,
    drops: &[("minecraft:feather", 1), ("minecraft:chicken", 1)],
};

pub const RABBIT: MobKind = MobKind {
    id: "minecraft:rabbit",
    health: 3.0,
    drops: &[("minecraft:rabbit_hide", 1), ("minecraft:rabbit", 1)],
};

/// All passive mob kinds that can spawn naturally and be summoned.
pub const PASSIVE_MOBS: &[MobKind] = &[COW, PIG, SHEEP, CHICKEN, RABBIT];

/// Finds a passive mob kind by name (`cow` or `minecraft:cow`).
pub fn find(name: &str) -> Option<&'static MobKind> {
    let short = name.strip_prefix("minecraft:").unwrap_or(name);
    PASSIVE_MOBS
        .iter()
        .find(|kind| kind.id.strip_prefix("minecraft:").unwrap_or(kind.id).eq_ignore_ascii_case(short))
}

/// Short names (`cow`, `pig`, ...) for command suggestions.
pub fn short_names() -> Vec<&'static str> {
    PASSIVE_MOBS.iter().map(|kind| kind.id.strip_prefix("minecraft:").unwrap_or(kind.id)).collect()
}

/// Every supported mob kind name as a comma-separated list for messages.
pub fn supported_list() -> String {
    short_names().join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mob_kinds_are_consistent() {
        assert_eq!(PASSIVE_MOBS.len(), 5);
        assert_eq!(find("cow").map(|k| k.id), Some("minecraft:cow"));
        assert_eq!(find("minecraft:Sheep").map(|k| k.id), Some("minecraft:sheep"));
        assert!(find("zombie").is_none());
        for kind in PASSIVE_MOBS {
            assert!(aether_data::entity_type_id(kind.id).is_some(), "entity id for {}", kind.id);
            assert!(kind.health > 0.0);
            for (item, count) in kind.drops {
                assert!(aether_data::item_id(item).is_some(), "drop item {}", item);
                assert!(*count > 0);
            }
        }
    }
}
