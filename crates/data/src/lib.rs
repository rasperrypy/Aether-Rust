//! Official Minecraft 26.3 (protocol 777, data version 5023) data used by
//! Aether Server.
//!
//! Everything here comes from official Mojang resources:
//!
//! - Registry sync payloads, tag/recipe/advancement packets and the play
//!   packet samples under `data/minecraft-26.3/golden/` were captured from a
//!   real vanilla 26.3 server (see `SOURCES.md`).
//! - `blocks.tsv`, `block_defaults.tsv`, `items.tsv`, `entity_type.tsv`,
//!   `attribute.tsv` and `command_argument_type.tsv` are generated from the
//!   official data generator reports (`reports/registries.json`,
//!   `reports/blocks.json`) by `tools/registry-generator`.
//! - `biomes.tsv` is parsed from the captured `minecraft:worldgen/biome`
//!   registry payload.
//!
//! The crate embeds the data at compile time; there is no runtime file I/O.

use std::collections::HashMap;
use std::sync::OnceLock;

include!(concat!(env!("OUT_DIR"), "/generated.rs"));

/// The synchronized registries in the exact replay order vanilla 26.3 uses.
pub fn registries() -> &'static [RegistryBlob] {
    REGISTRIES
}

/// Payload of `update_tags` (configuration, official 26.3 tag data).
pub fn update_tags_payload() -> &'static [u8] {
    include_bytes!("../../../data/minecraft-26.3/payloads/update_tags.bin")
}

/// Payload of `update_recipes` (play, official 26.3 recipe registry).
pub fn update_recipes_payload() -> &'static [u8] {
    include_bytes!("../../../data/minecraft-26.3/payloads/update_recipes.bin")
}

/// Payload of `recipe_book_settings` (play).
pub fn recipe_book_settings_payload() -> &'static [u8] {
    include_bytes!("../../../data/minecraft-26.3/payloads/recipe_book_settings.bin")
}

/// Payload of `recipe_book_add` (play).
pub fn recipe_book_add_payload() -> &'static [u8] {
    include_bytes!("../../../data/minecraft-26.3/payloads/recipe_book_add.bin")
}

/// Full `update_advancements` packet, including its packet id (Play id 133).
pub fn update_advancements_packet() -> &'static [u8] {
    include_bytes!("../../../data/minecraft-26.3/payloads/update_advancements.bin")
}

/// Returns a captured vanilla 26.3 play packet by name (for example
/// `flat_chunk_0_0.bin` or `play_login.bin`).
pub fn golden(name: &str) -> Option<&'static [u8]> {
    GOLDEN.iter().find(|g| g.name == name).map(|g| g.data)
}

// ---------------------------------------------------------------------------
// Tables
// ---------------------------------------------------------------------------

struct Tables {
    block_state_by_key: HashMap<String, u32>,
    block_default: HashMap<&'static str, u32>,
    blocks_by_id: Vec<(&'static str, &'static str)>,
    item_by_name: HashMap<&'static str, i32>,
    items_by_id: Vec<&'static str>,
    entity_by_name: HashMap<&'static str, i32>,
    entities_by_id: Vec<&'static str>,
    attribute_by_name: HashMap<&'static str, i32>,
    attributes_by_id: Vec<&'static str>,
    arg_by_name: HashMap<&'static str, i32>,
    args_by_id: Vec<&'static str>,
    biome_by_name: HashMap<&'static str, i32>,
    biomes_by_id: Vec<&'static str>,
}

fn parse_named(tsv: &'static str) -> (HashMap<&'static str, i32>, Vec<&'static str>) {
    let mut by_name = HashMap::new();
    let mut by_id = Vec::new();
    for line in tsv.lines() {
        if line.is_empty() {
            continue;
        }
        let (id, name) = line.split_once('\t').expect("table line must be id<TAB>name");
        let id: i32 = id.parse().expect("numeric id");
        if by_id.len() <= id as usize {
            by_id.resize(id as usize + 1, "");
        }
        by_id[id as usize] = name;
        by_name.insert(name, id);
    }
    (by_name, by_id)
}

fn tables() -> &'static Tables {
    static TABLES: OnceLock<Tables> = OnceLock::new();
    TABLES.get_or_init(|| {
        let blocks_tsv: &'static str = include_str!("../../../data/minecraft-26.3/generated/blocks.tsv");
        let defaults_tsv: &'static str = include_str!("../../../data/minecraft-26.3/generated/block_defaults.tsv");
        let mut block_state_by_key = HashMap::new();
        let mut blocks_by_id: Vec<(&'static str, &'static str)> = Vec::new();
        for line in blocks_tsv.lines() {
            if line.is_empty() {
                continue;
            }
            let mut parts = line.splitn(3, '\t');
            let id: u32 = parts.next().expect("id").parse().expect("numeric state id");
            let name = parts.next().expect("name");
            let props = parts.next().unwrap_or("");
            if blocks_by_id.len() <= id as usize {
                blocks_by_id.resize(id as usize + 1, ("", ""));
            }
            blocks_by_id[id as usize] = (name, props);
            let key = if props.is_empty() { name.to_string() } else { format!("{}|{}", name, props) };
            block_state_by_key.insert(key, id);
        }
        let mut block_default = HashMap::new();
        for line in defaults_tsv.lines() {
            if line.is_empty() {
                continue;
            }
            let (name, id) = line.split_once('\t').expect("defaults line");
            block_default.insert(name, id.parse::<u32>().expect("numeric default id"));
        }
        let (item_by_name, items_by_id) = parse_named(include_str!("../../../data/minecraft-26.3/generated/item.tsv"));
        let (entity_by_name, entities_by_id) =
            parse_named(include_str!("../../../data/minecraft-26.3/generated/entity_type.tsv"));
        let (attribute_by_name, attributes_by_id) =
            parse_named(include_str!("../../../data/minecraft-26.3/generated/attribute.tsv"));
        let (arg_by_name, args_by_id) =
            parse_named(include_str!("../../../data/minecraft-26.3/generated/command_argument_type.tsv"));
        let (biome_by_name, biomes_by_id) = parse_named(include_str!("../../../data/minecraft-26.3/generated/biomes.tsv"));
        Tables {
            block_state_by_key,
            block_default,
            blocks_by_id,
            item_by_name,
            items_by_id,
            entity_by_name,
            entities_by_id,
            attribute_by_name,
            attributes_by_id,
            arg_by_name,
            args_by_id,
            biome_by_name,
            biomes_by_id,
        }
    })
}

/// Looks up a block state by block name and properties (order does not matter).
pub fn block_state(name: &str, props: &[(&str, &str)]) -> Option<u32> {
    let tables = tables();
    if props.is_empty() {
        return tables.block_state_by_key.get(name).copied();
    }
    let mut sorted: Vec<(&str, &str)> = props.to_vec();
    sorted.sort();
    let prop_text = sorted.iter().map(|(k, v)| format!("{}={}", k, v)).collect::<Vec<_>>().join(",");
    tables.block_state_by_key.get(&format!("{}|{}", name, prop_text)).copied()
}

/// Looks up a block state from its textual property list (`k=v,k=v`, sorted).
pub fn block_state_with_prop_text(name: &str, prop_text: &str) -> Option<u32> {
    let tables = tables();
    if prop_text.is_empty() {
        tables.block_state_by_key.get(name).copied()
    } else {
        tables.block_state_by_key.get(&format!("{}|{}", name, prop_text)).copied()
    }
}

/// Default state id of a block (used when placing a block item).
pub fn block_default(name: &str) -> Option<u32> {
    tables().block_default.get(name).copied()
}

/// Block name and property text (`k=v,k=v`) for a state id.
pub fn block_state_info(id: u32) -> Option<(&'static str, &'static str)> {
    let tables = tables();
    tables.blocks_by_id.get(id as usize).copied().filter(|(name, _)| !name.is_empty())
}

/// Block name for a state id.
pub fn block_name(id: u32) -> Option<&'static str> {
    block_state_info(id).map(|(name, _)| name)
}

/// Item protocol id by name (for example `minecraft:stone`).
pub fn item_id(name: &str) -> Option<i32> {
    tables().item_by_name.get(name).copied()
}

/// Item name by protocol id.
pub fn item_name(id: i32) -> Option<&'static str> {
    if id < 0 {
        return None;
    }
    tables().items_by_id.get(id as usize).copied().filter(|n| !n.is_empty())
}

/// Entity type protocol id by name (`minecraft:player` is 159).
pub fn entity_type_id(name: &str) -> Option<i32> {
    tables().entity_by_name.get(name).copied()
}

/// Entity type name by protocol id.
pub fn entity_type_name(id: i32) -> Option<&'static str> {
    if id < 0 {
        return None;
    }
    tables().entities_by_id.get(id as usize).copied().filter(|n| !n.is_empty())
}

/// All item names in registry order (used for command/tab suggestions).
pub fn item_names() -> Vec<&'static str> {
    tables().items_by_id.iter().copied().filter(|n| !n.is_empty()).collect()
}

/// All entity type names in registry order.
pub fn entity_type_names() -> Vec<&'static str> {
    tables().entities_by_id.iter().copied().filter(|n| !n.is_empty()).collect()
}

/// Attribute protocol id by name.
pub fn attribute_id(name: &str) -> Option<i32> {
    tables().attribute_by_name.get(name).copied()
}

/// Attribute name by protocol id.
pub fn attribute_name(id: i32) -> Option<&'static str> {
    if id < 0 {
        return None;
    }
    tables().attributes_by_id.get(id as usize).copied().filter(|n| !n.is_empty())
}

/// Command argument type id by name (`brigadier:string`, `minecraft:gamemode`, ...).
pub fn command_argument_id(name: &str) -> Option<i32> {
    let tables = tables();
    tables.arg_by_name.get(name).copied()
}

/// Command argument type name by id.
pub fn command_argument_name(id: i32) -> Option<&'static str> {
    if id < 0 {
        return None;
    }
    tables().args_by_id.get(id as usize).copied().filter(|n| !n.is_empty())
}

/// Biome protocol id by name.
pub fn biome_id(name: &str) -> Option<i32> {
    tables().biome_by_name.get(name).copied()
}

/// Biome name by protocol id.
pub fn biome_name(id: i32) -> Option<&'static str> {
    if id < 0 {
        return None;
    }
    tables().biomes_by_id.get(id as usize).copied().filter(|n| !n.is_empty())
}

// ---------------------------------------------------------------------------
// Well-known ids (looked up from the official tables, never hard-coded)
// ---------------------------------------------------------------------------

/// Well-known content ids resolved once from the official tables.
#[derive(Clone, Debug)]
pub struct KnownIds {
    pub air: u32,
    pub stone: u32,
    pub bedrock: u32,
    pub dirt: u32,
    pub grass_block: u32,
    pub item_air: i32,
    pub item_stone: i32,
    pub plains_biome: i32,
    pub player_entity_type: i32,
    pub attr_max_health: i32,
    pub attr_movement_speed: i32,
    pub attr_scale: i32,
    pub attr_block_interaction_range: i32,
    pub attr_entity_interaction_range: i32,
}

impl KnownIds {
    pub fn load() -> KnownIds {
        let block = |n: &str| block_default(n).unwrap_or_else(|| panic!("missing block {}", n));
        let item = |n: &str| item_id(n).unwrap_or_else(|| panic!("missing item {}", n));
        let attr = |n: &str| attribute_id(n).unwrap_or_else(|| panic!("missing attribute {}", n));
        KnownIds {
            air: block("minecraft:air"),
            stone: block("minecraft:stone"),
            bedrock: block("minecraft:bedrock"),
            dirt: block("minecraft:dirt"),
            grass_block: block("minecraft:grass_block"),
            item_air: item("minecraft:air"),
            item_stone: item("minecraft:stone"),
            plains_biome: biome_id("minecraft:plains").expect("missing biome minecraft:plains"),
            player_entity_type: entity_type_id("minecraft:player").expect("missing entity minecraft:player"),
            attr_max_health: attr("minecraft:max_health"),
            attr_movement_speed: attr("minecraft:movement_speed"),
            attr_scale: attr("minecraft:scale"),
            attr_block_interaction_range: attr("minecraft:block_interaction_range"),
            attr_entity_interaction_range: attr("minecraft:entity_interaction_range"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vanilla_observed_ids() {
        assert_eq!(block_default("minecraft:air"), Some(0));
        assert_eq!(block_default("minecraft:bedrock"), Some(88));
        assert_eq!(block_default("minecraft:dirt"), Some(10));
        assert_eq!(block_default("minecraft:grass_block"), Some(9));
        assert_eq!(block_state("minecraft:grass_block", &[("snowy", "true")]), Some(8));
        assert_eq!(block_state("minecraft:grass_block", &[("snowy", "false")]), Some(9));
        assert_eq!(item_id("minecraft:stone"), Some(1));
        assert_eq!(item_id("minecraft:grass_block"), Some(54));
        assert_eq!(entity_type_id("minecraft:player"), Some(159));
        assert_eq!(attribute_id("minecraft:max_health"), Some(23));
        assert_eq!(attribute_id("minecraft:movement_speed"), Some(26));
        assert_eq!(attribute_id("minecraft:scale"), Some(30));
        assert_eq!(attribute_id("minecraft:block_interaction_range"), Some(8));
        assert_eq!(attribute_id("minecraft:entity_interaction_range"), Some(13));
        assert_eq!(biome_id("minecraft:plains"), Some(41));
        assert_eq!(command_argument_id("brigadier:string"), Some(5));
        assert_eq!(command_argument_id("minecraft:gamemode"), Some(42));
    }

    #[test]
    fn state_info_roundtrip() {
        let (name, props) = block_state_info(9).unwrap();
        assert_eq!(name, "minecraft:grass_block");
        assert_eq!(props, "snowy=false");
        assert_eq!(block_state_with_prop_text(name, props), Some(9));
        assert_eq!(block_state_info(88), Some(("minecraft:bedrock", "")));
        assert_eq!(block_state_info(999_999), None);
    }

    #[test]
    fn official_payloads_present() {
        assert_eq!(REGISTRIES.len(), 32);
        assert_eq!(REGISTRIES[0].id, "minecraft:worldgen/biome");
        assert_eq!(REGISTRIES[31].id, "minecraft:worldgen/block_state_provider");
        assert!(update_tags_payload().len() > 50_000);
        assert!(update_recipes_payload().len() > 1000);
        assert_eq!(recipe_book_settings_payload().len(), 8);
        assert!(recipe_book_add_payload().len() > 100);
        assert!(update_advancements_packet().starts_with(&[0x85, 0x01]));
        assert!(golden("flat_chunk_0_0.bin").is_some());
        assert!(golden("missing.bin").is_none());
    }

    #[test]
    fn known_ids_load() {
        let ids = KnownIds::load();
        assert_eq!(ids.air, 0);
        assert_eq!(ids.plains_biome, 41);
        assert_eq!(ids.player_entity_type, 159);
        assert_eq!(ids.attr_max_health, 23);
    }
}
