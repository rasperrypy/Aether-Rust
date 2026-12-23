//! Sky light and block light for the overworld.
//!
//! Light is stored per chunk as two nibble arrays (2048 bytes per 16×16×16
//! section, low nibble first) and computed with breadth-first propagation.
//! Sky light starts at 15 in open columns and spreads sideways; opaque blocks
//! block it, water and leaves dim it. Block light comes from emissive blocks
//! (torches, lava, glowstone, ...) and spreads with a loss of one level per
//! block.
//!
//! Chunk light is computed per chunk and seeded from the border cells of the
//! four neighbour chunks. The world re-runs neighbours whose border is darker
//! than the light arriving from a neighbour, so light crosses chunk borders.

use std::collections::VecDeque;

use aether_data as data;
use aether_protocol::Writer;

use crate::{Chunk, HEIGHT, SECTIONS, SECTION_VOLUME};

/// Bytes of light data for one section (4096 nibbles).
pub const LIGHT_SECTION_BYTES: usize = SECTION_VOLUME / 2;
/// Light sections sent in a chunk: one below the world, 24 world sections
/// and one above the world.
pub const LIGHT_SECTIONS: usize = SECTIONS + 2;

/// Nibble light arrays of one chunk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChunkLight {
    /// Sky light, `SECTIONS * 2048` bytes.
    pub sky: Vec<u8>,
    /// Block light, `SECTIONS * 2048` bytes.
    pub block: Vec<u8>,
}

impl ChunkLight {
    pub fn empty() -> ChunkLight {
        ChunkLight { sky: vec![0u8; SECTIONS * LIGHT_SECTION_BYTES], block: vec![0u8; SECTIONS * LIGHT_SECTION_BYTES] }
    }
}

#[inline]
pub fn nibble(arr: &[u8], cell: usize) -> u8 {
    let byte = arr[cell / 2];
    if cell % 2 == 0 {
        byte & 0x0F
    } else {
        byte >> 4
    }
}

#[inline]
fn set_nibble(arr: &mut [u8], cell: usize, value: u8) {
    let byte = &mut arr[cell / 2];
    if cell % 2 == 0 {
        *byte = (*byte & 0xF0) | (value & 0x0F);
    } else {
        *byte = (*byte & 0x0F) | ((value & 0x0F) << 4);
    }
}

/// How much light a block removes when it passes through. 15 means opaque.
pub fn opacity(state: u32) -> u8 {
    let Some(name) = data::block_name(state) else { return 0 };
    match name {
        "minecraft:water" | "minecraft:bubble_column" => 1,
        "minecraft:ice" | "minecraft:frosted_ice" => 2,
        "minecraft:powder_snow" => 10,
        _ if name.ends_with("_leaves") => 1,
        _ if is_clear_block(name) => 0,
        _ => 15,
    }
}

fn is_clear_block(name: &str) -> bool {
    if matches!(
        name,
        "minecraft:air"
            | "minecraft:cave_air"
            | "minecraft:void_air"
            | "minecraft:short_grass"
            | "minecraft:tall_grass"
            | "minecraft:fern"
            | "minecraft:large_fern"
            | "minecraft:dead_bush"
            | "minecraft:seagrass"
            | "minecraft:tall_seagrass"
            | "minecraft:fire"
            | "minecraft:soul_fire"
            | "minecraft:vine"
            | "minecraft:glow_lichen"
            | "minecraft:torch"
            | "minecraft:wall_torch"
            | "minecraft:soul_torch"
            | "minecraft:soul_wall_torch"
            | "minecraft:redstone_torch"
            | "minecraft:redstone_wall_torch"
            | "minecraft:redstone_wire"
            | "minecraft:glass"
            | "minecraft:glass_pane"
            | "minecraft:iron_bars"
            | "minecraft:ladder"
            | "minecraft:sugar_cane"
            | "minecraft:cobweb"
            | "minecraft:snow"
            | "minecraft:light"
            | "minecraft:structure_void"
            | "minecraft:rail"
            | "minecraft:powered_rail"
            | "minecraft:detector_rail"
            | "minecraft:activator_rail"
            | "minecraft:tripwire"
            | "minecraft:tripwire_hook"
            | "minecraft:lever"
            | "minecraft:poppy"
            | "minecraft:dandelion"
            | "minecraft:oxeye_daisy"
            | "minecraft:cornflower"
            | "minecraft:allium"
            | "minecraft:azure_bluet"
            | "minecraft:lily_of_the_valley"
            | "minecraft:blue_orchid"
            | "minecraft:red_tulip"
            | "minecraft:orange_tulip"
            | "minecraft:white_tulip"
            | "minecraft:pink_tulip"
            | "minecraft:torchflower"
            | "minecraft:pitcher_plant"
            | "minecraft:small_dripleaf"
            | "minecraft:big_dripleaf"
            | "minecraft:lily_pad"
            | "minecraft:sweet_berry_bush"
            | "minecraft:wheat"
            | "minecraft:carrots"
            | "minecraft:potatoes"
            | "minecraft:beetroots"
    ) {
        return true;
    }
    name.ends_with("_sapling")
        || name.ends_with("_mushroom") && name != "minecraft:mushroom_stem"
        || name.ends_with("_button")
        || name.ends_with("_pressure_plate")
        || name.ends_with("_sign")
        || name.ends_with("_hanging_sign")
        || name.ends_with("_banner")
        || name.ends_with("_coral")
        || name.ends_with("_coral_fan")
        || name.ends_with("_flower_pot")
}

/// Light emitted by a block state (0 when it does not glow).
pub fn emission(state: u32) -> u8 {
    let Some(name) = data::block_name(state) else { return 0 };
    if matches!(name, "minecraft:furnace" | "minecraft:blast_furnace" | "minecraft:smoker") {
        let lit = data::block_state_info(state).map(|(_, props)| props.contains("lit=true")).unwrap_or(false);
        return if lit { 13 } else { 0 };
    }
    if name == "minecraft:redstone_torch" || name == "minecraft:redstone_wall_torch" {
        let lit = data::block_state_info(state).map(|(_, props)| props.contains("lit=true")).unwrap_or(true);
        return if lit { 7 } else { 0 };
    }
    if name == "minecraft:redstone_lamp" {
        let lit = data::block_state_info(state).map(|(_, props)| props.contains("lit=true")).unwrap_or(false);
        return if lit { 15 } else { 0 };
    }
    match name {
        "minecraft:torch" | "minecraft:wall_torch" => 14,
        "minecraft:glowstone"
        | "minecraft:sea_lantern"
        | "minecraft:jack_o_lantern"
        | "minecraft:lantern"
        | "minecraft:shroomlight"
        | "minecraft:lava"
        | "minecraft:fire"
        | "minecraft:soul_fire"
        | "minecraft:campfire"
        | "minecraft:beacon"
        | "minecraft:conduit"
        | "minecraft:end_rod"
        | "minecraft:end_gateway"
        | "minecraft:end_portal"
        | "minecraft:light" => 15,
        "minecraft:soul_lantern" | "minecraft:soul_campfire" | "minecraft:crying_obsidian" => 10,
        "minecraft:soul_torch" | "minecraft:soul_wall_torch" => 10,
        "minecraft:glow_lichen" => 7,
        "minecraft:sea_pickle" | "minecraft:sculk_catalyst" => 6,
        "minecraft:amethyst_cluster" => 5,
        "minecraft:magma_block" => 3,
        _ => {
            if name.ends_with("_candle") && !name.ends_with("_candle_cake") {
                3
            } else {
                0
            }
        }
    }
}

/// Computes sky and block light of one chunk. `neighbours` holds the light of
/// the west, east, north and south chunk when available; their border cells
/// seed the propagation inside this chunk.
pub fn compute_chunk_light(chunk: &Chunk, neighbours: [Option<&ChunkLight>; 4]) -> ChunkLight {
    let mut light = ChunkLight::empty();
    let blocks = &chunk.blocks;
    let total = SECTIONS * SECTION_VOLUME;

    // Sky light: straight down from the top of each column.
    let mut sky_queue: VecDeque<u32> = VecDeque::new();
    for z in 0..16usize {
        for x in 0..16usize {
            let mut level: u8 = 15;
            for y in (0..HEIGHT).rev() {
                let cell = y * 256 + z * 16 + x;
                let op = opacity(blocks[cell] as u32);
                if op >= 15 {
                    break;
                }
                if op > 0 {
                    level = level.saturating_sub(op);
                }
                if level == 0 {
                    break;
                }
                set_nibble(&mut light.sky, cell, level);
            }
        }
    }
    // Only cells that border a darker cell can spread sky light sideways or
    // upward; queuing just those keeps the propagation small (vanilla queues
    // every open cell). Vertical sky light is already filled by the columns.
    for cell in 0..total {
        let level = nibble(&light.sky, cell);
        if level <= 1 {
            continue;
        }
        let x = (cell & 15) as usize;
        let z = ((cell >> 4) & 15) as usize;
        let y = cell >> 8;
        let darker = |n: usize| nibble(&light.sky, n) + 1 < level;
        let mut needs = false;
        if x > 0 && darker(cell - 1) {
            needs = true;
        }
        if x < 15 && darker(cell + 1) {
            needs = true;
        }
        if z > 0 && darker(cell - 16) {
            needs = true;
        }
        if z < 15 && darker(cell + 16) {
            needs = true;
        }
        if y > 0 && darker(cell - 256) {
            needs = true;
        }
        if y < HEIGHT - 1 && darker(cell + 256) {
            needs = true;
        }
        if needs {
            sky_queue.push_back(cell as u32);
        }
    }

    // Block light: every emissive block is a source.
    let mut block_queue: VecDeque<u32> = VecDeque::new();
    for cell in 0..total {
        let em = emission(blocks[cell] as u32);
        if em > 0 {
            set_nibble(&mut light.block, cell, em);
            if em > 1 {
                block_queue.push_back(cell as u32);
            }
        }
    }

    // Seed from neighbour border light.
    for (side, neighbour) in neighbours.iter().enumerate() {
        let Some(nl) = neighbour else { continue };
        for y in 0..HEIGHT {
            for l in 0..16usize {
                let (our_cell, their_cell) = match side {
                    0 => (y * 256 + l * 16 + 0, y * 256 + l * 16 + 15), // west
                    1 => (y * 256 + l * 16 + 15, y * 256 + l * 16 + 0), // east
                    2 => (y * 256 + 0 * 16 + l, y * 256 + 15 * 16 + l), // north
                    _ => (y * 256 + 15 * 16 + l, y * 256 + 0 * 16 + l), // south
                };
                if opacity(blocks[our_cell] as u32) >= 15 {
                    continue;
                }
                let sky_v = nibble(&nl.sky, their_cell).saturating_sub(1);
                if sky_v > nibble(&light.sky, our_cell) {
                    set_nibble(&mut light.sky, our_cell, sky_v);
                    if sky_v > 1 {
                        sky_queue.push_back(our_cell as u32);
                    }
                }
                let block_v = nibble(&nl.block, their_cell).saturating_sub(1);
                if block_v > nibble(&light.block, our_cell) {
                    set_nibble(&mut light.block, our_cell, block_v);
                    if block_v > 1 {
                        block_queue.push_back(our_cell as u32);
                    }
                }
            }
        }
    }

    propagate(blocks, &mut light.sky, sky_queue);
    propagate(blocks, &mut light.block, block_queue);
    light
}

fn propagate(blocks: &[u16], arr: &mut [u8], mut queue: VecDeque<u32>) {
    while let Some(cell) = queue.pop_front() {
        let cell = cell as usize;
        let level = nibble(arr, cell);
        if level <= 1 {
            continue;
        }
        let x = (cell & 15) as i32;
        let z = ((cell >> 4) & 15) as i32;
        let y = (cell >> 8) as i32;
        let mut step = |neighbour: usize| {
            let op = opacity(blocks[neighbour] as u32);
            if op >= 15 {
                return;
            }
            let next = level.saturating_sub(op.max(1));
            if next > 1 && next > nibble(arr, neighbour) {
                set_nibble(arr, neighbour, next);
                queue.push_back(neighbour as u32);
            } else if next == 1 {
                // Light level 1 is stored but does not spread further.
                if nibble(arr, neighbour) < 1 {
                    set_nibble(arr, neighbour, 1);
                }
            }
        };
        if x > 0 {
            step(cell - 1);
        }
        if x < 15 {
            step(cell + 1);
        }
        if z > 0 {
            step(cell - 16);
        }
        if z < 15 {
            step(cell + 16);
        }
        if y > 0 {
            step(cell - 256);
        }
        if y < HEIGHT as i32 - 1 {
            step(cell + 256);
        }
    }
}

/// True when a neighbour has brighter border cells than this chunk currently
/// receives, so the chunk must be recomputed to let that light flow in.
pub fn border_needs_relight(chunk: &Chunk, light: &ChunkLight, neighbours: [Option<&ChunkLight>; 4]) -> bool {
    for (side, neighbour) in neighbours.iter().enumerate() {
        let Some(nl) = neighbour else { continue };
        for y in 0..HEIGHT {
            for l in 0..16usize {
                let (our_cell, their_cell) = match side {
                    0 => (y * 256 + l * 16 + 0, y * 256 + l * 16 + 15),
                    1 => (y * 256 + l * 16 + 15, y * 256 + l * 16 + 0),
                    2 => (y * 256 + 0 * 16 + l, y * 256 + 15 * 16 + l),
                    _ => (y * 256 + 15 * 16 + l, y * 256 + 0 * 16 + l),
                };
                if opacity(chunk.blocks[our_cell] as u32) >= 15 {
                    continue;
                }
                for (ours, theirs) in [
                    (nibble(&light.sky, our_cell), nibble(&nl.sky, their_cell)),
                    (nibble(&light.block, our_cell), nibble(&nl.block, their_cell)),
                ] {
                    let incoming = theirs.saturating_sub(1);
                    if incoming > 1 && incoming > ours {
                        return true;
                    }
                    if incoming == 1 && ours == 0 {
                        return true;
                    }
                }
            }
        }
    }
    false
}

fn write_bitset(w: &mut Writer, bits: &[bool]) {
    let mut bytes = vec![0u8; bits.len().div_ceil(8)];
    for (i, &on) in bits.iter().enumerate() {
        if on {
            bytes[i / 8] |= 1 << (i % 8);
        }
    }
    while bytes.last() == Some(&0) {
        bytes.pop();
    }
    w.write_varint(bytes.len() as i32);
    w.write_raw(&bytes);
}

/// Encodes the light data block used by `level_chunk_with_light` and
/// `light_update` (bit masks plus nibble arrays).
pub fn light_data_bytes(light: &ChunkLight) -> Vec<u8> {
    let mut w = Writer::with_capacity(2 * SECTIONS * LIGHT_SECTION_BYTES + 64);
    let mut sky_mask = [false; LIGHT_SECTIONS];
    let mut block_mask = [false; LIGHT_SECTIONS];
    let mut empty_sky = [false; LIGHT_SECTIONS];
    let mut empty_block = [false; LIGHT_SECTIONS];
    let mut sky_arrays: Vec<&[u8]> = Vec::new();
    let mut block_arrays: Vec<&[u8]> = Vec::new();

    // Index 0 is the section below the world.
    empty_sky[0] = true;
    empty_block[0] = true;
    for section in 0..SECTIONS {
        let idx = section + 1;
        let start = section * LIGHT_SECTION_BYTES;
        let sky = &light.sky[start..start + LIGHT_SECTION_BYTES];
        if sky.iter().any(|&b| b != 0) {
            sky_mask[idx] = true;
            sky_arrays.push(sky);
        } else {
            empty_sky[idx] = true;
        }
        let block = &light.block[start..start + LIGHT_SECTION_BYTES];
        if block.iter().any(|&b| b != 0) {
            block_mask[idx] = true;
            block_arrays.push(block);
        } else {
            empty_block[idx] = true;
        }
    }
    // Index 25 (above the world) is left unset for sky light like the vanilla
    // flat capture; block light above the world is always empty.
    empty_block[LIGHT_SECTIONS - 1] = true;

    write_bitset(&mut w, &sky_mask);
    write_bitset(&mut w, &block_mask);
    write_bitset(&mut w, &empty_sky);
    write_bitset(&mut w, &empty_block);
    w.write_varint(sky_arrays.len() as i32);
    for arr in sky_arrays {
        w.write_varint(arr.len() as i32);
        w.write_raw(arr);
    }
    w.write_varint(block_arrays.len() as i32);
    for arr in block_arrays {
        w.write_varint(arr.len() as i32);
        w.write_raw(arr);
    }
    w.into_inner().to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;
    use aether_data::KnownIds;

    #[test]
    fn nibble_roundtrip() {
        let mut arr = vec![0u8; 16];
        for cell in 0..32 {
            set_nibble(&mut arr, cell, (cell % 16) as u8);
        }
        for cell in 0..32 {
            assert_eq!(nibble(&arr, cell), (cell % 16) as u8);
        }
    }

    #[test]
    fn torch_lights_its_room() {
        let ids = KnownIds::load();
        let mut chunk = Chunk::new_flat(0, 0, &ids);
        chunk.blocks[1 * 256 + 5 * 16 + 5] = data::block_default("minecraft:stone").unwrap() as u16;
        let torch = data::block_default("minecraft:torch").unwrap() as u16;
        let air_y = 128usize;
        chunk.blocks[air_y * 256 + 3 * 16 + 3] = torch;
        let light = compute_chunk_light(&chunk, [None; 4]);
        let at = |x: usize, y: usize, z: usize| nibble(&light.block, y * 256 + z * 16 + x);
        assert_eq!(at(3, air_y, 3), 14);
        assert_eq!(at(4, air_y, 3), 13);
        assert_eq!(at(3, air_y + 1, 3), 13);
        // Sky light reaches the inside of a closed box only through gaps.
        let stone = data::block_default("minecraft:stone").unwrap() as u16;
        let mut boxed = Chunk::new_flat(0, 0, &ids);
        for x in 4..9usize {
            for z in 4..9usize {
                for y in 100..105usize {
                    let edge = x == 4 || x == 8 || z == 4 || z == 8 || y == 100 || y == 104;
                    if edge {
                        boxed.blocks[y * 256 + z * 16 + x] = stone;
                    }
                }
            }
        }
        let l2 = compute_chunk_light(&boxed, [None; 4]);
        assert_eq!(nibble(&l2.sky, 102 * 256 + 6 * 16 + 6), 0, "inside of a stone box is dark");
        assert_eq!(nibble(&l2.sky, 110 * 256 + 6 * 16 + 6), 15, "open sky is lit");
        let under = nibble(&l2.sky, 90 * 256 + 6 * 16 + 6);
        assert!(under > 0 && under < 15, "under an overhang the sky light is weaker: {}", under);
    }

    #[test]
    fn light_data_has_masks_and_arrays() {
        let ids = KnownIds::load();
        let chunk = Chunk::new_flat(0, 0, &ids);
        let light = compute_chunk_light(&chunk, [None; 4]);
        let bytes = light_data_bytes(&light);
        let mut r = aether_protocol::Reader::new(&bytes);
        let sky_mask_len = r.read_varint().unwrap() as usize;
        let _ = r.read_fixed(sky_mask_len).unwrap();
        let block_mask_len = r.read_varint().unwrap() as usize;
        let _ = r.read_fixed(block_mask_len).unwrap();
        let empty_sky_len = r.read_varint().unwrap() as usize;
        let _ = r.read_fixed(empty_sky_len).unwrap();
        let empty_block_len = r.read_varint().unwrap() as usize;
        let _ = r.read_fixed(empty_block_len).unwrap();
        let sky_arrays = r.read_varint().unwrap();
        assert!(sky_arrays > 0, "sky light arrays present");
        for _ in 0..sky_arrays {
            let len = r.read_varint().unwrap() as usize;
            assert_eq!(len, LIGHT_SECTION_BYTES);
            let _ = r.read_fixed(len).unwrap();
        }
        let block_arrays = r.read_varint().unwrap();
        assert_eq!(block_arrays, 0);
        assert!(r.is_empty());
    }
}
