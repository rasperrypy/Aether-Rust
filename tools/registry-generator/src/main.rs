//! Generates compact TSV tables for `aether-data` from the official 26.3
//! reports (`registries.json`, `blocks.json`) and from the synchronized biome
//! registry payload captured from the vanilla 26.3 server.
//!
//! Output directory: `data/minecraft-26.3/generated/`. The generated files are
//! checked in so that builds do not need the reports; re-run this tool after
//! updating the reports.

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::PathBuf;

use serde_json::Value;

fn read_varint(data: &[u8], pos: &mut usize) -> Result<i32, String> {
    let mut value: u32 = 0;
    for i in 0..5 {
        let b = *data.get(*pos).ok_or("eof in varint")?;
        *pos += 1;
        value |= ((b & 0x7F) as u32) << (7 * i);
        if b & 0x80 == 0 {
            return Ok(value as i32);
        }
    }
    Err("varint too long".into())
}

fn read_string(data: &[u8], pos: &mut usize) -> Result<String, String> {
    let len = read_varint(data, pos)?;
    if len < 0 {
        return Err("negative string length".into());
    }
    let end = *pos + len as usize;
    let s = data.get(*pos..end).ok_or("eof in string")?;
    *pos = end;
    String::from_utf8(s.to_vec()).map_err(|e| e.to_string())
}

/// Parses the registry sync payload (registry id, count, then per entry:
/// identifier, has-data boolean, optional unnamed network NBT).
fn parse_registry(payload: &[u8]) -> Result<Vec<String>, String> {
    let mut pos = 0;
    let _registry_id = read_string(payload, &mut pos)?;
    let count = read_varint(payload, &mut pos)?;
    if count < 0 || count > 4096 {
        return Err(format!("bad registry count {}", count));
    }
    let mut names = Vec::with_capacity(count as usize);
    for _ in 0..count {
        let name = read_string(payload, &mut pos)?;
        let has_data = *payload.get(pos).ok_or("eof in bool")?;
        pos += 1;
        if has_data != 0 {
            let (_, used) = aether_nbt::read_network_prefix(&payload[pos..]).map_err(|e| e.to_string())?;
            pos += used;
        }
        names.push(name);
    }
    if pos != payload.len() {
        return Err(format!("{} trailing bytes in registry payload", payload.len() - pos));
    }
    Ok(names)
}

fn write_registry_table(
    reports: &Value,
    registry: &str,
    out_dir: &PathBuf,
) -> Result<(), Box<dyn std::error::Error>> {
    let entries = reports
        .get(registry)
        .and_then(|r| r.get("entries"))
        .and_then(|e| e.as_object())
        .ok_or_else(|| format!("registry {} missing from registries.json", registry))?;
    let mut rows: BTreeMap<i64, &str> = BTreeMap::new();
    for (name, info) in entries {
        let id = info.get("protocol_id").and_then(|v| v.as_i64()).ok_or("missing protocol_id")?;
        rows.insert(id, name.as_str());
    }
    let mut out = String::new();
    for (id, name) in rows {
        out.push_str(&format!("{}\t{}\n", id, name));
    }
    let file = registry.replace("minecraft:", "").replace('/', "_") + ".tsv";
    fs::write(out_dir.join(file), out)?;
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let data = root.join("data/minecraft-26.3");
    let out_dir = data.join("generated");
    fs::create_dir_all(&out_dir)?;

    let registries: Value = serde_json::from_str(&fs::read_to_string(data.join("reports/registries.json"))?)?;
    let blocks: Value = serde_json::from_str(&fs::read_to_string(data.join("reports/blocks.json"))?)?;

    for registry in [
        "minecraft:item",
        "minecraft:entity_type",
        "minecraft:attribute",
        "minecraft:command_argument_type",
    ] {
        write_registry_table(&registries, registry, &out_dir)?;
    }

    // Block states: `id \t name \t k=v,k=v` sorted by state id. The state id is
    // also the global palette id used by the 26.3 network paletted container.
    let mut states: BTreeMap<i64, (String, String)> = BTreeMap::new();
    let mut defaults: BTreeMap<String, i64> = BTreeMap::new();
    let blocks_obj = blocks.as_object().ok_or("blocks.json is not an object")?;
    for (name, def) in blocks_obj {
        let block_states = def.get("states").and_then(|s| s.as_array()).ok_or("block without states")?;
        let has_props = def.get("properties").and_then(|p| p.as_object()).map(|p| !p.is_empty()).unwrap_or(false);
        let mut default_id: Option<i64> = None;
        for state in block_states {
            let id = state.get("id").and_then(|v| v.as_i64()).ok_or("state without id")?;
            let mut props: Vec<(String, String)> = Vec::new();
            if let Some(obj) = state.get("properties").and_then(|p| p.as_object()) {
                for (k, v) in obj {
                    props.push((k.clone(), v.as_str().unwrap_or("").to_string()));
                }
            }
            props.sort();
            let prop_text = props.iter().map(|(k, v)| format!("{}={}", k, v)).collect::<Vec<_>>().join(",");
            states.insert(id, (name.clone(), prop_text));
            if state.get("default").and_then(|v| v.as_bool()).unwrap_or(false) {
                default_id = Some(id);
            }
            if !has_props {
                default_id = Some(id);
            }
        }
        let id = default_id.or_else(|| block_states.first().and_then(|s| s.get("id")).and_then(|v| v.as_i64())).ok_or("no default state")?;
        defaults.insert(name.clone(), id);
    }

    let mut block_states_tsv = String::new();
    for (id, (name, props)) in &states {
        block_states_tsv.push_str(&format!("{}\t{}\t{}\n", id, name, props));
    }
    fs::write(out_dir.join("blocks.tsv"), block_states_tsv)?;
    let mut defaults_tsv = String::new();
    for (name, id) in &defaults {
        defaults_tsv.push_str(&format!("{}\t{}\n", name, id));
    }
    fs::write(out_dir.join("block_defaults.tsv"), defaults_tsv)?;

    // Biomes come from the captured `worldgen/biome` registry payload, because
    // dynamic registries are not part of registries.json.
    let biome_payload = fs::read(data.join("payloads/registries/01_worldgen_biome.bin"))?;
    let biomes = parse_registry(&biome_payload).map_err(|e| format!("biome payload: {}", e))?;
    let mut biomes_tsv = String::new();
    for (id, name) in biomes.iter().enumerate() {
        biomes_tsv.push_str(&format!("{}\t{}\n", id, name));
    }
    fs::write(out_dir.join("biomes.tsv"), biomes_tsv)?;

    println!(
        "wrote {} block states ({} blocks), {} biomes to {}",
        states.len(),
        defaults.len(),
        biomes.len(),
        out_dir.display()
    );
    Ok(())
}
