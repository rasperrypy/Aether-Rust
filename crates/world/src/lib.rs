//! World model for Aether Server.
//!
//! The overworld is 384 blocks high (Y -64..319) and split into 24 sections of
//! 16×16×16 blocks stored as dense `u16` block state ids. Unloaded chunks use
//! the flat generator:
//!
//! - Y=-64: bedrock
//! - Y=-63 and Y=-62: dirt
//! - Y=-61: grass block
//! - above: air
//!
//! Light is computed per chunk (sky light and block light, see `lighting`).
//! Fresh flat chunks with no computed light keep the static sky-light layout
//! vanilla 26.3 uses for a flat world.

use std::collections::HashMap;
use std::path::Path;

use aether_data::{self as data, KnownIds};
use aether_nbt::{Compound, Tag};
use aether_protocol::{ids, Writer};
use aether_storage::{self as storage, StorageError};

pub mod lighting;
pub mod vanilla;
pub mod worldgen;
pub use lighting::ChunkLight;
pub use worldgen::{biome_name_at, column_info, terrain_height, terrain_landing_y, Biome, ALL_BIOMES, SEA_LEVEL};

pub const MIN_Y: i32 = -64;
pub const MAX_Y: i32 = 319;
pub const HEIGHT: usize = 384;
pub const SECTIONS: usize = 24;
pub const SECTION_VOLUME: usize = 4096;
pub const SECTION_COUNT: usize = SECTIONS;

/// Chunk section Y of the bottom section (`MIN_Y >> 4`).
const MIN_SECTION_Y: i32 = MIN_Y >> 4;

/// Terrain generator used for chunks that are not stored on disk yet.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LevelType {
    /// Classic Aether superflat: bedrock, two dirt layers, grass, air.
    Flat,
    /// Deterministic hills, sand shores, water below sea level 63 and oak trees.
    Default,
}

/// One chunk column of 24 sections.
#[derive(Clone)]
pub struct Chunk {
    pub x: i32,
    pub z: i32,
    /// Dense block state ids, indexed by `section * 4096 + local_y * 256 + z * 16 + x`.
    pub blocks: Vec<u16>,
    /// Per-section biome ids for 4×4×4 cells, indexed by
    /// `section * 64 + y4 * 16 + z4 * 4 + x4`.
    pub biomes: Vec<u16>,
    /// Computed sky and block light. `None` for fresh flat chunks (encoded
    /// with the captured static flat light layout) and for chunks whose
    /// blocks changed since the last light computation.
    pub light: Option<lighting::ChunkLight>,
    /// Entity NBT compounds loaded from disk and not yet handed to the core
    /// simulation (`entities` list of the chunk compound).
    pub entities: Vec<Compound>,
    /// True when the chunk's on-disk entity list was not empty at the last
    /// load or save, so a later save must rewrite (or clear) that list.
    pub had_entities: bool,
    /// Block entity NBT compounds loaded from disk (`block_entities` list).
    pub block_entities: Vec<Compound>,
    /// True when the chunk's on-disk block entity list was not empty at the
    /// last load or save.
    pub had_block_entities: bool,
    pub dirty: bool,
    /// Original disk NBT compound when the chunk was loaded from a region
    /// file, so that fields Aether does not model are preserved on save.
    pub original: Option<Compound>,
}

impl Chunk {
    /// Flat-generator chunk (not stored on disk until modified).
    pub fn new_flat(x: i32, z: i32, ids: &KnownIds) -> Chunk {
        let mut blocks = vec![ids.air as u16; SECTIONS * SECTION_VOLUME];
        let base = &mut blocks[0..SECTION_VOLUME];
        for zz in 0..16usize {
            for xx in 0..16usize {
                let column = zz * 16 + xx;
                base[0 * 256 + column] = ids.bedrock as u16;
                base[1 * 256 + column] = ids.dirt as u16;
                base[2 * 256 + column] = ids.dirt as u16;
                base[3 * 256 + column] = ids.grass_block as u16;
            }
        }
        Chunk {
            x,
            z,
            blocks,
            biomes: vec![ids.plains_biome as u16; SECTIONS * 64],
            light: None,
            entities: Vec::new(),
            had_entities: false,
            block_entities: Vec::new(),
            had_block_entities: false,
            dirty: false,
            original: None,
        }
    }

    #[inline]
    pub fn within_index(x: i32, y: i32, z: i32) -> usize {
        let local_y = ((y - MIN_Y) & 15) as usize;
        local_y * 256 + (z & 15) as usize * 16 + (x & 15) as usize
    }

    #[inline]
    pub fn section_of(y: i32) -> Option<usize> {
        if !(MIN_Y..=MAX_Y).contains(&y) {
            return None;
        }
        Some(((y - MIN_Y) >> 4) as usize)
    }

    pub fn get(&self, x: i32, y: i32, z: i32) -> Option<u32> {
        let section = Self::section_of(y)?;
        Some(self.blocks[section * SECTION_VOLUME + Self::within_index(x, y, z)] as u32)
    }

    pub fn set(&mut self, x: i32, y: i32, z: i32, state: u32) -> Option<bool> {
        let section = Self::section_of(y)?;
        let idx = section * SECTION_VOLUME + Self::within_index(x, y, z);
        let new = state as u16;
        let changed = self.blocks[idx] != new;
        self.blocks[idx] = new;
        if changed {
            self.dirty = true;
            self.light = None;
        }
        Some(changed)
    }

    pub fn section_slice(&self, section: usize) -> &[u16] {
        &self.blocks[section * SECTION_VOLUME..(section + 1) * SECTION_VOLUME]
    }

    /// 64 biome ids of a section (4×4×4 cells, `y4 * 16 + z4 * 4 + x4`).
    pub fn section_biomes(&self, section: usize) -> &[u16] {
        &self.biomes[section * 64..(section + 1) * 64]
    }

    /// Highest non-air block y in a column (`MIN_Y - 1` when the column is empty).
    pub fn top_y(&self, x: i32, z: i32, ids: &KnownIds) -> i32 {
        let air = ids.air as u16;
        for y in (MIN_Y..=MAX_Y).rev() {
            let section = Self::section_of(y).expect("y in range");
            let idx = section * SECTION_VOLUME + Self::within_index(x, y, z);
            if self.blocks[idx] != air {
                return y;
            }
        }
        MIN_Y - 1
    }

    /// Vanilla-style multi-biome terrain chunk (see `worldgen`).
    pub fn new_terrain(x: i32, z: i32, ids: &KnownIds, seed: i64) -> Chunk {
        crate::worldgen::generate_chunk(x, z, ids, seed)
    }
}

/// The overworld: generator plus loaded/modified chunks.
pub struct World {
    pub ids: KnownIds,
    pub chunks: HashMap<(i32, i32), Chunk>,
    /// World age in ticks.
    pub time: i64,
    pub seed: i64,
    pub level_type: LevelType,
    /// Per-chunk content version, bumped when blocks or light change. Used by
    /// the server to validate cached encoded chunk packets.
    versions: HashMap<(i32, i32), u64>,
    version_clock: u64,
}

impl World {
    /// Creates a flat-world instance (used by tests and by `level_type = "flat"`).
    pub fn new(ids: KnownIds, seed: i64) -> Self {
        World::with_level_type(ids, seed, LevelType::Flat)
    }

    pub fn with_level_type(ids: KnownIds, seed: i64, level_type: LevelType) -> Self {
        World { ids, chunks: HashMap::new(), time: 0, seed, level_type, versions: HashMap::new(), version_clock: 0 }
    }

    pub fn is_flat(&self) -> bool {
        self.level_type == LevelType::Flat
    }

    /// Generates a chunk with the configured generator (not stored in `chunks`).
    pub fn generated_chunk(&self, cx: i32, cz: i32) -> Chunk {
        match self.level_type {
            LevelType::Flat => Chunk::new_flat(cx, cz, &self.ids),
            LevelType::Default => Chunk::new_terrain(cx, cz, &self.ids, self.seed),
        }
    }

    /// Safe spawn point `(x, y, z)` for new players and respawns.
    pub fn find_spawn(&self) -> (i32, i32, i32) {
        match self.level_type {
            LevelType::Flat => (0, -60, 0),
            LevelType::Default => worldgen::find_spawn_column(self.seed, &self.ids),
        }
    }

    /// Block state of the flat generator at `y` (independent of x/z).
    fn flat_state(&self, y: i32) -> u32 {
        match y {
            -64 => self.ids.bedrock,
            -63 | -62 => self.ids.dirt,
            -61 => self.ids.grass_block,
            _ => self.ids.air,
        }
    }

    pub fn get_block(&self, x: i32, y: i32, z: i32) -> u32 {
        if !(MIN_Y..=MAX_Y).contains(&y) {
            return self.ids.air;
        }
        let (cx, cz) = (x >> 4, z >> 4);
        match self.chunks.get(&(cx, cz)) {
            Some(chunk) => chunk.get(x, y, z).unwrap_or(self.ids.air),
            None => match self.level_type {
                LevelType::Flat => self.flat_state(y),
                LevelType::Default => self.generated_chunk(cx, cz).get(x, y, z).unwrap_or(self.ids.air),
            },
        }
    }

    /// Sets a block. Loads or creates the chunk if needed. Returns whether the
    /// block actually changed.
    pub fn set_block(&mut self, x: i32, y: i32, z: i32, state: u32) -> bool {
        if !(MIN_Y..=MAX_Y).contains(&y) {
            return false;
        }
        let (cx, cz) = (x >> 4, z >> 4);
        if !self.chunks.contains_key(&(cx, cz)) {
            let chunk = self.generated_chunk(cx, cz);
            self.chunks.insert((cx, cz), chunk);
        }
        let changed = self.chunks.get_mut(&(cx, cz)).expect("just inserted").set(x, y, z, state).unwrap_or(false);
        if changed {
            self.bump_chunk_version(cx, cz);
        }
        changed
    }

    fn bump_chunk_version(&mut self, cx: i32, cz: i32) {
        self.version_clock = self.version_clock.wrapping_add(1);
        self.versions.insert((cx, cz), self.version_clock);
    }

    /// Content version of a loaded chunk (blocks or light); changes whenever
    /// the chunk packet for that chunk must be encoded again.
    pub fn chunk_version(&self, cx: i32, cz: i32) -> u64 {
        self.versions.get(&(cx, cz)).copied().unwrap_or(0)
    }

    pub fn loaded_chunks(&self) -> usize {
        self.chunks.len()
    }

    /// True when the chunk is currently held in memory.
    pub fn is_chunk_loaded(&self, cx: i32, cz: i32) -> bool {
        self.chunks.contains_key(&(cx, cz))
    }

    /// Highest non-air block in a column, reading the loaded chunk or a fresh
    /// generated chunk (without inserting it).
    pub fn column_top(&self, x: i32, z: i32) -> Option<(i32, u32)> {
        let (cx, cz) = (x >> 4, z >> 4);
        if let Some(chunk) = self.chunks.get(&(cx, cz)) {
            return Self::scan_column(chunk, x, z, MAX_Y, self.ids.air, false);
        }
        let generated = self.generated_chunk(cx, cz);
        Self::scan_column(&generated, x, z, MAX_Y, self.ids.air, false)
    }

    /// Highest solid/ground block in a column (passable plants, water and air
    /// are skipped).
    pub fn ground_column(&self, x: i32, z: i32) -> Option<(i32, u32)> {
        let (cx, cz) = (x >> 4, z >> 4);
        if let Some(chunk) = self.chunks.get(&(cx, cz)) {
            return Self::scan_column(chunk, x, z, MAX_Y, self.ids.air, true);
        }
        let generated = self.generated_chunk(cx, cz);
        Self::scan_column(&generated, x, z, MAX_Y, self.ids.air, true)
    }

    /// Highest ground block at or below `y_limit` in a column.
    pub fn ground_below(&self, x: i32, z: i32, y_limit: i32) -> Option<(i32, u32)> {
        let (cx, cz) = (x >> 4, z >> 4);
        let limit = y_limit.min(MAX_Y);
        if let Some(chunk) = self.chunks.get(&(cx, cz)) {
            return Self::scan_column(chunk, x, z, limit, self.ids.air, true);
        }
        let generated = self.generated_chunk(cx, cz);
        Self::scan_column(&generated, x, z, limit, self.ids.air, true)
    }

    fn scan_column(chunk: &Chunk, x: i32, z: i32, y_limit: i32, air: u32, skip_passable: bool) -> Option<(i32, u32)> {
        let mut y = y_limit.min(MAX_Y);
        while y >= MIN_Y {
            let state = chunk.get(x, y, z)?;
            if state != air && !(skip_passable && is_passable_state(state)) {
                return Some((y, state));
            }
            y -= 1;
        }
        None
    }

    pub fn dirty_chunks(&self) -> usize {
        self.chunks.values().filter(|c| c.dirty).count()
    }

    // -----------------------------------------------------------------------
    // Lighting
    // -----------------------------------------------------------------------

    /// (Re)computes the light of one loaded chunk from its blocks and the
    /// border light of its four neighbours.
    pub fn compute_chunk_light_at(&mut self, cx: i32, cz: i32) -> bool {
        let Some(center) = self.chunks.get(&(cx, cz)) else { return false };
        let w = self.chunks.get(&(cx - 1, cz)).and_then(|c| c.light.as_ref());
        let e = self.chunks.get(&(cx + 1, cz)).and_then(|c| c.light.as_ref());
        let n = self.chunks.get(&(cx, cz - 1)).and_then(|c| c.light.as_ref());
        let s = self.chunks.get(&(cx, cz + 1)).and_then(|c| c.light.as_ref());
        let light = lighting::compute_chunk_light(center, [w, e, n, s]);
        if let Some(chunk) = self.chunks.get_mut(&(cx, cz)) {
            chunk.light = Some(light);
            self.bump_chunk_version(cx, cz);
            true
        } else {
            false
        }
    }

    /// Computes light for every loaded chunk that has none yet (newly loaded
    /// or generated chunks), then spreads light across chunk borders until
    /// no chunk border is darker than the light arriving from its neighbour.
    pub fn ensure_light_loaded(&mut self) {
        let missing: Vec<(i32, i32)> = self
            .chunks
            .iter()
            .filter(|(_, c)| c.light.is_none())
            .map(|(k, _)| *k)
            .collect();
        for (cx, cz) in missing {
            self.compute_chunk_light_at(cx, cz);
        }
        for _ in 0..8 {
            let coords: Vec<(i32, i32)> = self.chunks.keys().copied().collect();
            let mut changed = false;
            for (cx, cz) in coords {
                let needs = {
                    let Some(center) = self.chunks.get(&(cx, cz)) else { continue };
                    let Some(light) = center.light.as_ref() else { continue };
                    let w = self.chunks.get(&(cx - 1, cz)).and_then(|c| c.light.as_ref());
                    let e = self.chunks.get(&(cx + 1, cz)).and_then(|c| c.light.as_ref());
                    let n = self.chunks.get(&(cx, cz - 1)).and_then(|c| c.light.as_ref());
                    let s = self.chunks.get(&(cx, cz + 1)).and_then(|c| c.light.as_ref());
                    lighting::border_needs_relight(center, light, [w, e, n, s])
                };
                if needs {
                    self.compute_chunk_light_at(cx, cz);
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
    }

    /// Recomputes light after a block change in chunk `(cx, cz)`: the 3×3
    /// loaded chunks around it are computed again from scratch (a torch or a
    /// removed block reaches at most 15 blocks), then chunks whose border is
    /// darker than the light arriving from a neighbour are recomputed until
    /// no border changes, so the result does not depend on computation order
    /// (light from a torch in a neighbouring chunk is kept). Returns the
    /// recomputed chunks, whose light packets must be sent to clients.
    pub fn relight_area(&mut self, cx: i32, cz: i32) -> Vec<(i32, i32)> {
        let offsets = [(0, 0), (-1, 0), (1, 0), (0, -1), (0, 1), (-1, -1), (1, -1), (-1, 1), (1, 1)];
        let present: Vec<(i32, i32)> = offsets
            .iter()
            .map(|(dx, dz)| (cx + dx, cz + dz))
            .filter(|key| self.chunks.contains_key(key))
            .collect();
        for &(x, z) in &present {
            if let Some(chunk) = self.chunks.get_mut(&(x, z)) {
                chunk.light = None;
            }
        }
        for &(x, z) in &present {
            self.compute_chunk_light_at(x, z);
        }
        for _ in 0..8 {
            let mut again = false;
            for &(x, z) in &present {
                let needs = {
                    let Some(center) = self.chunks.get(&(x, z)) else { continue };
                    let Some(light) = center.light.as_ref() else { continue };
                    let w = self.chunks.get(&(x - 1, z)).and_then(|c| c.light.as_ref());
                    let e = self.chunks.get(&(x + 1, z)).and_then(|c| c.light.as_ref());
                    let n = self.chunks.get(&(x, z - 1)).and_then(|c| c.light.as_ref());
                    let s = self.chunks.get(&(x, z + 1)).and_then(|c| c.light.as_ref());
                    lighting::border_needs_relight(center, light, [w, e, n, s])
                };
                if needs {
                    self.compute_chunk_light_at(x, z);
                    again = true;
                }
            }
            if !again {
                break;
            }
        }
        present
    }

    /// Light data bytes for a loaded chunk, used by `light_update` packets.
    pub fn chunk_light_data(&self, cx: i32, cz: i32) -> Option<Vec<u8>> {
        let chunk = self.chunks.get(&(cx, cz))?;
        let light = chunk.light.as_ref()?;
        Some(lighting::light_data_bytes(light))
    }

    /// Sky and block light level at a block position (15, 0 when the chunk
    /// has no computed light).
    pub fn light_levels(&self, x: i32, y: i32, z: i32) -> (u8, u8) {
        if !(MIN_Y..=MAX_Y).contains(&y) {
            return (15, 0);
        }
        let (cx, cz) = (x >> 4, z >> 4);
        let Some(chunk) = self.chunks.get(&(cx, cz)) else { return (15, 0) };
        let Some(light) = chunk.light.as_ref() else {
            let top = chunk.top_y(x, z, &self.ids);
            return if y > top { (15, 0) } else { (0, 0) };
        };
        let cell = (((y - MIN_Y) as usize) >> 4) * SECTION_VOLUME
            + ((((y - MIN_Y) & 15) as usize) * 256)
            + (z & 15) as usize * 16
            + (x & 15) as usize;
        (lighting::nibble(&light.sky, cell), lighting::nibble(&light.block, cell))
    }

    /// Highest block light level found in a vertical column section range,
    /// with no player time darkening (used by hostile spawn checks).
    pub fn block_light_at(&self, x: i32, y: i32, z: i32) -> u8 {
        self.light_levels(x, y, z).1
    }

    /// Loads a chunk from the region directory if it exists on disk and is not
    /// loaded yet. Returns true when the chunk is now in memory.
    pub fn load_chunk(&mut self, region_dir: &Path, legacy_dir: &Path, cx: i32, cz: i32) -> bool {
        if self.chunks.contains_key(&(cx, cz)) {
            return true;
        }
        match storage::read_chunk_from_dirs(region_dir, legacy_dir, cx, cz) {
            Ok(Some(root)) => {
                if let Some(chunk) = Chunk::from_nbt(&root, &self.ids) {
                    self.chunks.insert((cx, cz), chunk);
                    return true;
                }
                false
            }
            Ok(None) => false,
            Err(_) => false,
        }
    }

    /// Saves every dirty chunk to the region directory and clears dirty flags.
    pub fn save_dirty(&mut self, region_dir: &Path) -> Result<usize, StorageError> {
        self.save_dirty_with_entities(region_dir, &HashMap::new())
    }

    /// Saves dirty chunks and every chunk that holds live entities (or had an
    /// entity list on disk). `entities` maps chunk coordinates to the NBT
    /// compounds to write into the chunk `entities` list.
    pub fn save_dirty_with_entities(
        &mut self,
        region_dir: &Path,
        entities: &HashMap<(i32, i32), Vec<Tag>>,
    ) -> Result<usize, StorageError> {
        self.save_dirty_with_extra(region_dir, entities, &HashMap::new())
    }

    /// Saves dirty chunks plus chunks holding live entities or block entities.
    /// `block_entities` maps chunk coordinates to the NBT compounds (with
    /// `x`, `y`, `z`, `id` and data) of the chunk `block_entities` list.
    pub fn save_dirty_with_extra(
        &mut self,
        region_dir: &Path,
        entities: &HashMap<(i32, i32), Vec<Tag>>,
        block_entities: &HashMap<(i32, i32), Vec<Tag>>,
    ) -> Result<usize, StorageError> {
        // Entities that walked into a chunk which is no longer in memory need
        // that chunk back so their data can be written into its NBT.
        let missing: Vec<(i32, i32)> = entities
            .iter()
            .filter(|(key, list)| !list.is_empty() && !self.chunks.contains_key(key))
            .map(|(key, _)| *key)
            .collect();
        for (cx, cz) in missing {
            let chunk = self.generated_chunk(cx, cz);
            self.chunks.insert((cx, cz), chunk);
        }
        let dirty: Vec<(i32, i32)> = self
            .chunks
            .values()
            .filter(|c| {
                c.dirty
                    || c.had_entities
                    || c.had_block_entities
                    || entities.get(&(c.x, c.z)).map(|list| !list.is_empty()).unwrap_or(false)
                    || block_entities.get(&(c.x, c.z)).map(|list| !list.is_empty()).unwrap_or(false)
            })
            .map(|c| (c.x, c.z))
            .collect();
        if dirty.is_empty() {
            return Ok(0);
        }
        let mut payloads = Vec::with_capacity(dirty.len());
        let mut written = Vec::with_capacity(dirty.len());
        for (cx, cz) in &dirty {
            let existing = self.chunks.get(&(*cx, *cz)).and_then(|c| c.original.clone());
            let (old_entities, old_blocks) = self
                .chunks
                .get(&(*cx, *cz))
                .map(|c| (c.had_entities, c.had_block_entities))
                .unwrap_or((false, false));
            // A chunk whose saved entities or block entities were not handed
            // to the simulation yet (no entry in the maps) keeps its existing
            // lists instead of overwriting them with empty ones.
            let list = entities.get(&(*cx, *cz));
            let blocks = block_entities.get(&(*cx, *cz));
            let nbt = self.chunk_nbt_inner(*cx, *cz, existing.as_ref(), list.map(|l| l.as_slice()), blocks.map(|l| l.as_slice()));
            payloads.push((*cx, *cz, aether_nbt::write_root("", &nbt)));
            let has_entities = list.map(|l| !l.is_empty()).unwrap_or(old_entities);
            let has_blocks = blocks.map(|l| !l.is_empty()).unwrap_or(old_blocks);
            written.push((*cx, *cz, nbt, has_entities, has_blocks));
        }
        let saved = storage::save_chunks(region_dir, &payloads)?;
        for (cx, cz, nbt, has_entities, has_blocks) in written {
            if let Some(chunk) = self.chunks.get_mut(&(cx, cz)) {
                chunk.dirty = false;
                chunk.had_entities = has_entities;
                chunk.had_block_entities = has_blocks;
                chunk.original = Some(nbt);
            }
        }
        Ok(saved)
    }

    /// Removes and returns the entity NBT stored with a chunk (the first time
    /// the chunk is loaded into the simulation).
    pub fn take_chunk_entities(&mut self, cx: i32, cz: i32) -> Vec<Compound> {
        match self.chunks.get_mut(&(cx, cz)) {
            Some(chunk) => std::mem::take(&mut chunk.entities),
            None => Vec::new(),
        }
    }

    /// Removes and returns the block entity NBT stored with a chunk.
    pub fn take_chunk_block_entities(&mut self, cx: i32, cz: i32) -> Vec<Compound> {
        match self.chunks.get_mut(&(cx, cz)) {
            Some(chunk) => std::mem::take(&mut chunk.block_entities),
            None => Vec::new(),
        }
    }

    // -----------------------------------------------------------------------
    // Network chunk packet
    // -----------------------------------------------------------------------

    /// Heightmap values (all four vanilla heightmaps are identical in Aether:
    /// the highest non-air block per column). Packed as 256 nine-bit values
    /// into 37 longs.
    pub fn heightmap_longs(&self, cx: i32, cz: i32) -> Vec<i64> {
        match self.chunks.get(&(cx, cz)) {
            Some(chunk) => self.heightmap_longs_for(chunk),
            None => {
                let generated = self.generated_chunk(cx, cz);
                self.heightmap_longs_for(&generated)
            }
        }
    }

    fn heightmap_longs_for(&self, chunk: &Chunk) -> Vec<i64> {
        let mut values = [0u64; 256];
        for z in 0..16i32 {
            for x in 0..16i32 {
                let top = chunk.top_y(x, z, &self.ids);
                let value = if top < MIN_Y { 0u64 } else { (top - MIN_Y + 1) as u64 };
                values[(z * 16 + x) as usize] = value;
            }
        }
        let mut out = vec![0i64; 37];
        for (i, &value) in values.iter().enumerate() {
            out[i / 7] |= ((value & 0x1FF) << ((i % 7) * 9)) as i64;
        }
        out
    }

    /// Payload (without packet id) of `level_chunk_with_light`.
    pub fn chunk_payload(&self, cx: i32, cz: i32) -> Vec<u8> {
        self.chunk_payload_with_blocks(cx, cz, &[])
    }

    /// Chunk payload with block entities: `(packed_xz, y, type id, data NBT)`.
    pub fn chunk_payload_with_blocks(
        &self,
        cx: i32,
        cz: i32,
        blocks: &[(u8, i16, i32, Tag)],
    ) -> Vec<u8> {
        let generated;
        let chunk: &Chunk = match self.chunks.get(&(cx, cz)) {
            Some(chunk) => chunk,
            None => {
                generated = self.generated_chunk(cx, cz);
                &generated
            }
        };
        let mut w = Writer::with_capacity(3000);
        w.write_i32(cx);
        w.write_i32(cz);
        let heightmaps = self.heightmap_longs_for(chunk);
        w.write_varint(3);
        // Heightmap types sent by vanilla 26.3: 1 WORLD_SURFACE, 4 MOTION_BLOCKING,
        // 5 MOTION_BLOCKING_NO_LEAVES.
        for kind in [1, 4, 5] {
            w.write_varint(kind);
            w.write_varint(heightmaps.len() as i32);
            for &value in &heightmaps {
                w.write_i64(value);
            }
        }
        let mut sections = Vec::with_capacity(2600);
        for section in 0..SECTIONS {
            write_section(&mut sections, chunk.section_slice(section), chunk.section_biomes(section), &self.ids);
        }
        w.write_varint(sections.len() as i32);
        w.write_raw(&sections);
        w.write_varint(blocks.len() as i32);
        for (xz, y, kind, data) in blocks {
            w.write_u8(*xz);
            w.write_i16(*y);
            w.write_varint(*kind);
            w.write_nbt(data);
        }
        if self.is_flat() && chunk.light.is_none() {
            write_flat_light_data(&mut w);
        } else {
            let computed;
            let light = match chunk.light.as_ref() {
                Some(light) => light,
                None => {
                    computed = lighting::compute_chunk_light(chunk, [None; 4]);
                    &computed
                }
            };
            w.write_raw(&lighting::light_data_bytes(light));
        }
        w.into_inner().to_vec()
    }

    /// Full `level_chunk_with_light` packet (packet id + payload).
    pub fn chunk_packet(&self, cx: i32, cz: i32) -> Vec<u8> {
        let payload = self.chunk_payload(cx, cz);
        let mut w = Writer::with_capacity(payload.len() + 5);
        w.write_varint(ids::play_clientbound::LEVEL_CHUNK_WITH_LIGHT);
        w.write_raw(&payload);
        w.into_inner().to_vec()
    }

    /// Full chunk packet including block entities for the packet's block
    /// entity list.
    pub fn chunk_packet_with_blocks(&self, cx: i32, cz: i32, blocks: &[(u8, i16, i32, Tag)]) -> Vec<u8> {
        let payload = self.chunk_payload_with_blocks(cx, cz, blocks);
        let mut w = Writer::with_capacity(payload.len() + 5);
        w.write_varint(ids::play_clientbound::LEVEL_CHUNK_WITH_LIGHT);
        w.write_raw(&payload);
        w.into_inner().to_vec()
    }

    // -----------------------------------------------------------------------
    // Anvil (26.3) chunk NBT
    // -----------------------------------------------------------------------

    /// Builds the 26.3 chunk NBT compound (the contents of a region chunk).
    /// When `existing` is given, unknown keys from it are preserved.
    pub fn chunk_nbt(&self, cx: i32, cz: i32, existing: Option<&Compound>) -> Compound {
        self.chunk_nbt_inner(cx, cz, existing, None, None)
    }

    /// Chunk NBT with an explicit `entities` list (live mobs and item
    /// entities written by the core simulation).
    pub fn chunk_nbt_with_entities(
        &self,
        cx: i32,
        cz: i32,
        existing: Option<&Compound>,
        entities: &[Tag],
    ) -> Compound {
        self.chunk_nbt_inner(cx, cz, existing, Some(entities), None)
    }

    /// Chunk NBT with explicit `entities` and `block_entities` lists.
    pub fn chunk_nbt_with_extras(
        &self,
        cx: i32,
        cz: i32,
        existing: Option<&Compound>,
        entities: &[Tag],
        block_entities: &[Tag],
    ) -> Compound {
        self.chunk_nbt_inner(cx, cz, existing, Some(entities), Some(block_entities))
    }

    fn chunk_nbt_inner(
        &self,
        cx: i32,
        cz: i32,
        existing: Option<&Compound>,
        entities: Option<&[Tag]>,
        block_entities: Option<&[Tag]>,
    ) -> Compound {
        let generated;
        let chunk: &Chunk = match self.chunks.get(&(cx, cz)) {
            Some(chunk) => chunk,
            None => {
                generated = self.generated_chunk(cx, cz);
                &generated
            }
        };
        let mut root = existing.cloned().unwrap_or_default();
        root.insert("DataVersion", Tag::Int(5023));
        root.insert("Status", Tag::String("minecraft:full".into()));
        root.insert("xPos", Tag::Int(cx));
        root.insert("yPos", Tag::Int(MIN_SECTION_Y));
        root.insert("zPos", Tag::Int(cz));
        root.insert("LastUpdate", Tag::Long(self.time));
        root.insert("InhabitedTime", Tag::Long(0));

        let mut sections = Vec::with_capacity(SECTIONS);
        for section in 0..SECTIONS {
            let states = chunk.section_slice(section);
            let (palette, packed) = pack_disk_storage(states);
            let mut sec = Compound::new();
            sec.insert("Y", Tag::Byte((MIN_SECTION_Y + section as i32) as i8));

            let mut block_states = Compound::new();
            if let Some(palette) = palette {
                let mut palette_list = Vec::with_capacity(palette.len());
                for &state in &palette {
                    let (name, props) = data::block_state_info(state as u32).unwrap_or(("minecraft:air", ""));
                    let mut entry = Compound::new();
                    entry.insert("Name", Tag::String(name.to_string()));
                    if !props.is_empty() {
                        let mut pc = Compound::new();
                        for pair in props.split(',') {
                            if let Some((k, v)) = pair.split_once('=') {
                                pc.insert(k, Tag::String(v.to_string()));
                            }
                        }
                        entry.insert("Properties", Tag::Compound(pc));
                    }
                    palette_list.push(Tag::Compound(entry));
                }
                block_states.insert("palette", Tag::List(palette_list));
            }
            if !packed.is_empty() {
                block_states.insert("data", Tag::LongArray(packed));
            }
            sec.insert("block_states", Tag::Compound(block_states));

            let (biome_palette, biome_indices) = build_biome_palette(chunk.section_biomes(section));
            let mut biomes = Compound::new();
            let palette_list = biome_palette
                .iter()
                .map(|&id| Tag::String(data::biome_name(id as i32).unwrap_or("minecraft:plains").to_string()))
                .collect();
            biomes.insert("palette", Tag::List(palette_list));
            if biome_palette.len() > 1 {
                let bits = ceil_log2(biome_palette.len()).max(1) as usize;
                biomes.insert("data", Tag::LongArray(pack_biome_indices(&biome_indices, bits)));
            }
            sec.insert("biomes", Tag::Compound(biomes));

            // Sky and block light: fresh flat chunks keep the captured flat
            // layout; every other chunk writes its computed nibble arrays.
            if self.is_flat() && chunk.light.is_none() {
                if section == 0 {
                    let mut light = vec![0u8; 512];
                    light.extend_from_slice(&[0xFFu8; 1536]);
                    sec.insert("SkyLight", Tag::ByteArray(light));
                } else if section == 1 {
                    sec.insert("SkyLight", Tag::ByteArray(vec![0xFFu8; 2048]));
                }
            } else {
                let computed;
                let light = match chunk.light.as_ref() {
                    Some(light) => light,
                    None => {
                        computed = lighting::compute_chunk_light(chunk, [None; 4]);
                        &computed
                    }
                };
                let start = section * lighting::LIGHT_SECTION_BYTES;
                let sky = &light.sky[start..start + lighting::LIGHT_SECTION_BYTES];
                if sky.iter().any(|&b| b != 0) {
                    sec.insert("SkyLight", Tag::ByteArray(sky.to_vec()));
                }
                let block = &light.block[start..start + lighting::LIGHT_SECTION_BYTES];
                if block.iter().any(|&b| b != 0) {
                    sec.insert("BlockLight", Tag::ByteArray(block.to_vec()));
                }
            }
            sections.push(Tag::Compound(sec));
        }
        root.insert("sections", Tag::List(sections));

        let heightmaps = self.heightmap_longs_for(chunk);
        let mut hm = Compound::new();
        for name in ["OCEAN_FLOOR", "MOTION_BLOCKING_NO_LEAVES", "MOTION_BLOCKING", "WORLD_SURFACE"] {
            hm.insert(name, Tag::LongArray(heightmaps.clone()));
        }
        root.insert("Heightmaps", Tag::Compound(hm));

        root.insert(
            "PostProcessing",
            Tag::List((0..SECTIONS).map(|_| Tag::List(vec![])).collect()),
        );
        match block_entities {
            Some(list) => {
                root.insert("block_entities", Tag::List(list.to_vec()));
            }
            None => {
                if !root.contains("block_entities") {
                    root.insert("block_entities", Tag::List(vec![]));
                }
            }
        }
        match entities {
            Some(list) => {
                root.insert("entities", Tag::List(list.to_vec()));
            }
            None => {
                if !root.contains("entities") {
                    root.insert("entities", Tag::List(vec![]));
                }
            }
        }
        root.insert("block_ticks", Tag::List(vec![]));
        root.insert("fluid_ticks", Tag::List(vec![]));
        let mut structures = Compound::new();
        structures.insert("References", Tag::Compound(Compound::new()));
        structures.insert("starts", Tag::Compound(Compound::new()));
        root.insert("structures", Tag::Compound(structures));
        root.insert("isLightOn", Tag::Byte(1));
        root
    }
}

impl Chunk {
    /// Parses a 26.3 Anvil chunk compound. Returns `None` when required keys
    /// are missing.
    pub fn from_nbt(root: &Compound, ids: &KnownIds) -> Option<Chunk> {
        let cx = root.get_i32("xPos")?;
        let cz = root.get_i32("zPos")?;
        let mut blocks = vec![ids.air as u16; SECTIONS * SECTION_VOLUME];
        let plains = data::biome_id("minecraft:plains").unwrap_or(41) as u16;
        let mut biomes = vec![plains; SECTIONS * 64];
        if let Some(sections) = root.get("sections").and_then(|t| t.as_list()) {
            for sec in sections {
                let Some(sec) = sec.as_compound() else { continue };
                let Some(y) = sec.get_i32("Y") else { continue };
                let section = y - MIN_SECTION_Y;
                if !(0..SECTIONS as i32).contains(&section) {
                    continue;
                }
                if let Some(biome_sec) = sec.get_compound("biomes") {
                    if let Some(palette_tags) = biome_sec.get("palette").and_then(|t| t.as_list()) {
                        let palette: Vec<u16> = palette_tags
                            .iter()
                            .map(|t| t.as_str().and_then(data::biome_id).map(|v| v as u16).unwrap_or(plains))
                            .collect();
                        let dst = &mut biomes[section as usize * 64..(section as usize + 1) * 64];
                        if palette.len() == 1 {
                            dst.fill(palette[0]);
                        } else if palette.len() > 1 {
                            if let Some(longs) = biome_sec.get("data").and_then(|t| t.as_long_array()) {
                                let bpe = ceil_log2(palette.len()).max(1) as usize;
                                let per_long = 64 / bpe;
                                let mask = (1u64 << bpe) - 1;
                                for (i, slot) in dst.iter_mut().enumerate() {
                                    let long = longs.get(i / per_long).copied().unwrap_or(0) as u64;
                                    let idx = ((long >> ((i % per_long) * bpe)) & mask) as usize;
                                    *slot = palette.get(idx).copied().unwrap_or(plains);
                                }
                            }
                        }
                    }
                }
                let Some(block_states) = sec.get_compound("block_states") else { continue };
                let dst = &mut blocks[section as usize * SECTION_VOLUME..(section as usize + 1) * SECTION_VOLUME];
                match block_states.get("palette").and_then(|t| t.as_list()) {
                    Some(palette_tags) => {
                        let mut palette: Vec<u16> = Vec::with_capacity(palette_tags.len());
                        for entry in palette_tags {
                            palette.push(parse_palette_entry(entry).unwrap_or(ids.air as u16));
                        }
                        if palette.is_empty() {
                            continue;
                        }
                        if palette.len() == 1 {
                            dst.fill(palette[0]);
                            continue;
                        }
                        let Some(longs) = block_states.get("data").and_then(|t| t.as_long_array()) else {
                            continue;
                        };
                        let bpe = infer_bpe(longs.len(), palette.len()) as usize;
                        let per_long = 64 / bpe;
                        let mask = (1u64 << bpe) - 1;
                        for (i, slot) in dst.iter_mut().enumerate() {
                            let long = longs.get(i / per_long).copied().unwrap_or(0) as u64;
                            let idx = ((long >> ((i % per_long) * bpe)) & mask) as usize;
                            *slot = palette.get(idx).copied().unwrap_or(ids.air as u16);
                        }
                    }
                    None => {
                        // Direct storage (palette larger than 256 entries): the
                        // data array holds global block state ids.
                        let Some(longs) = block_states.get("data").and_then(|t| t.as_long_array()) else {
                            continue;
                        };
                        let Some(bpe) = infer_direct_bits(longs.len()) else { continue };
                        let per_long = 64 / bpe;
                        let mask = (1u64 << bpe) - 1;
                        for (i, slot) in dst.iter_mut().enumerate() {
                            let long = longs.get(i / per_long).copied().unwrap_or(0) as u64;
                            *slot = ((long >> ((i % per_long) * bpe)) & mask) as u16;
                        }
                    }
                }
            }
        }
        let entities: Vec<Compound> = root
            .get("entities")
            .and_then(|t| t.as_list())
            .map(|list| list.iter().filter_map(|t| t.as_compound().cloned()).collect())
            .unwrap_or_default();
        let had_entities = !entities.is_empty();
        let block_entities: Vec<Compound> = root
            .get("block_entities")
            .and_then(|t| t.as_list())
            .map(|list| list.iter().filter_map(|t| t.as_compound().cloned()).collect())
            .unwrap_or_default();
        let had_block_entities = !block_entities.is_empty();
        Some(Chunk {
            x: cx,
            z: cz,
            blocks,
            biomes,
            light: None,
            entities,
            had_entities,
            block_entities,
            had_block_entities,
            dirty: false,
            original: Some(root.clone()),
        })
    }
}

fn parse_palette_entry(entry: &Tag) -> Option<u16> {
    match entry {
        Tag::String(name) => data::block_default(name).map(|v| v as u16),
        Tag::Compound(c) => {
            let name = c.get_str("Name")?;
            let mut props: Vec<(String, String)> = Vec::new();
            if let Some(pc) = c.get_compound("Properties") {
                for (k, v) in pc.iter() {
                    if let Some(s) = v.as_str() {
                        props.push((k.to_string(), s.to_string()));
                    }
                }
            }
            props.sort();
            let prop_refs: Vec<(&str, &str)> = props.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
            data::block_state(name, &prop_refs).map(|v| v as u16)
        }
        _ => None,
    }
}

fn ceil_log2(n: usize) -> u32 {
    if n <= 1 {
        0
    } else {
        usize::BITS - (n - 1).leading_zeros()
    }
}

/// Finds the bits-per-entry value that matches a compact long array length.
fn infer_bpe(long_count: usize, palette_len: usize) -> u32 {
    for bpe in 4..=16u32 {
        let per_long = (64 / bpe) as usize;
        if SECTION_VOLUME.div_ceil(per_long) == long_count && (1usize << bpe) >= palette_len {
            return bpe;
        }
    }
    ceil_log2(palette_len).max(4)
}

// ---------------------------------------------------------------------------
// Wire encoders
// ---------------------------------------------------------------------------

/// Number of block states in the 26.3 registry (generated TSV row count).
const BLOCK_STATE_COUNT: usize = 35723;
/// Bits needed for a global block state id: ceil(log2(35723)) = 16.
const GLOBAL_STATE_BITS: usize = 16;

/// Packs `values` into the compact long array used by both the network
/// container and Anvil storage (entries never cross a long boundary).
fn pack_indices(values: &[u16], bits: usize) -> Vec<i64> {
    let per_long = 64 / bits;
    let long_count = SECTION_VOLUME.div_ceil(per_long);
    let mut longs = vec![0i64; long_count];
    let mask = (1u64 << bits) - 1;
    for (i, &value) in values.iter().enumerate() {
        let shift = (i % per_long) * bits;
        longs[i / per_long] |= (((value as u64) & mask) << shift) as i64;
    }
    longs
}

/// Builds the palette and indices for a section. Returns `None` as palette
/// when the section has more than 256 distinct states (direct storage).
fn build_palette(states: &[u16]) -> (Option<Vec<u16>>, Vec<u16>) {
    let mut palette: Vec<u16> = Vec::new();
    let mut map: HashMap<u16, usize> = HashMap::new();
    let mut indices = vec![0u16; SECTION_VOLUME];
    for (i, &state) in states.iter().enumerate() {
        let idx = *map.entry(state).or_insert_with(|| {
            let idx = palette.len();
            palette.push(state);
            idx
        });
        indices[i] = idx as u16;
    }
    if palette.len() > 256 {
        return (None, Vec::new());
    }
    (Some(palette), indices)
}

/// Packs block states for Anvil storage. Vanilla keeps a palette while it has
/// at most 256 entries (4..=8 bits per entry); above that the section stores
/// global state ids directly without a `palette` tag.
fn pack_disk_storage(states: &[u16]) -> (Option<Vec<u16>>, Vec<i64>) {
    let (palette, indices) = build_palette(states);
    match palette {
        Some(palette) => {
            if palette.len() <= 1 {
                return (Some(palette), Vec::new());
            }
            let bits = ceil_log2(palette.len()).max(4) as usize;
            (Some(palette), pack_indices(&indices, bits))
        }
        None => (None, pack_indices(states, GLOBAL_STATE_BITS)),
    }
}

/// Finds the bits-per-entry value of a direct (no palette) disk section.
fn infer_direct_bits(long_count: usize) -> Option<usize> {
    for bpe in (9..=GLOBAL_STATE_BITS).rev() {
        let per_long = 64 / bpe;
        if SECTION_VOLUME.div_ceil(per_long) == long_count {
            return Some(bpe);
        }
    }
    None
}

/// Writes the network paletted block container (26.x format: bits byte,
/// palette, then a fixed-size long array whose length is derived from bits).
fn write_block_container(out: &mut Vec<u8>, states: &[u16]) {
    let (palette, indices) = build_palette(states);
    match palette {
        Some(palette) if palette.len() == 1 => {
            out.push(0);
            write_varint(out, palette[0] as i32);
        }
        Some(palette) => {
            let bits = ceil_log2(palette.len()).max(4) as usize;
            out.push(bits as u8);
            write_varint(out, palette.len() as i32);
            for &state in &palette {
                write_varint(out, state as i32);
            }
            for value in pack_indices(&indices, bits) {
                out.extend_from_slice(&(value as u64).to_be_bytes());
            }
        }
        None => {
            // Direct palette: every entry is the global block state id.
            let bits = ceil_log2(BLOCK_STATE_COUNT).max(4) as usize;
            out.push(bits as u8);
            for value in pack_indices(states, bits) {
                out.extend_from_slice(&(value as u64).to_be_bytes());
            }
        }
    }
}

fn write_section(out: &mut Vec<u8>, states: &[u16], biomes: &[u16], ids: &KnownIds) {
    let air = ids.air as u16;
    let non_air = states.iter().filter(|&&s| s != air).count() as i16;
    let fluids = states
        .iter()
        .filter(|&&s| matches!(data::block_name(s as u32), Some("minecraft:water") | Some("minecraft:lava")))
        .count() as i16;
    out.extend_from_slice(&non_air.to_be_bytes());
    out.extend_from_slice(&fluids.to_be_bytes());
    write_block_container(out, states);
    write_biome_container(out, biomes);
}

/// Builds the palette and indices for one 64-cell biome container.
fn build_biome_palette(values: &[u16]) -> (Vec<u16>, Vec<u16>) {
    let mut palette: Vec<u16> = Vec::new();
    let mut map: HashMap<u16, usize> = HashMap::new();
    let mut indices = vec![0u16; values.len()];
    for (i, &value) in values.iter().enumerate() {
        let idx = *map.entry(value).or_insert_with(|| {
            let idx = palette.len();
            palette.push(value);
            idx
        });
        indices[i] = idx as u16;
    }
    (palette, indices)
}

fn pack_biome_indices(values: &[u16], bits: usize) -> Vec<i64> {
    let per_long = 64 / bits;
    let long_count = values.len().div_ceil(per_long);
    let mut longs = vec![0i64; long_count];
    let mask = (1u64 << bits) - 1;
    for (i, &value) in values.iter().enumerate() {
        let shift = (i % per_long) * bits;
        longs[i / per_long] |= (((value as u64) & mask) << shift) as i64;
    }
    longs
}

/// Network biome container for one section (64 cells, paletted; bits 0 when
/// every cell has the same biome).
fn write_biome_container(out: &mut Vec<u8>, values: &[u16]) {
    let (palette, indices) = build_biome_palette(values);
    if palette.len() <= 1 {
        out.push(0);
        write_varint(out, palette.first().copied().unwrap_or(0) as i32);
        return;
    }
    let bits = ceil_log2(palette.len()).max(1) as usize;
    out.push(bits as u8);
    write_varint(out, palette.len() as i32);
    for &id in &palette {
        write_varint(out, id as i32);
    }
    for value in pack_biome_indices(&indices, bits) {
        out.extend_from_slice(&(value as u64).to_be_bytes());
    }
}

fn write_varint(out: &mut Vec<u8>, value: i32) {
    let mut v = value as u32;
    loop {
        if v & !0x7F == 0 {
            out.push(v as u8);
            return;
        }
        out.push(((v & 0x7F) | 0x80) as u8);
        v >>= 7;
    }
}

/// Light data for an untouched flat chunk: the exact bytes of the vanilla
/// 26.3 flat-world capture (sky mask bits 1 and 2, empty sky bit 0, empty
/// block mask bits 0..2). Other chunks use the computed light arrays.
fn write_flat_light_data(w: &mut Writer) {
    // Sky light mask: 1 byte, bits 1 and 2 -> 0x06.
    w.write_varint(1);
    w.write_u8(0x06);
    // Block light mask: empty.
    w.write_varint(0);
    // Empty sky light mask: 1 byte, bit 0 -> 0x01.
    w.write_varint(1);
    w.write_u8(0x01);
    // Empty block light mask: 1 byte, bits 0..2 -> 0x07.
    w.write_varint(1);
    w.write_u8(0x07);
    // Sky light arrays: two arrays of 2048 bytes.
    w.write_varint(2);
    w.write_varint(2048);
    let mut first = [0u8; 2048];
    for b in first.iter_mut().skip(512) {
        *b = 0xFF;
    }
    w.write_raw(&first);
    w.write_varint(2048);
    w.write_raw(&[0xFFu8; 2048]);
    // Block light arrays: none.
    w.write_varint(0);
}

/// Blocks a mob or item can pass through when looking for the ground.
fn is_passable_state(state: u32) -> bool {
    matches!(
        data::block_name(state),
        Some(
            "minecraft:air"
                | "minecraft:cave_air"
                | "minecraft:void_air"
                | "minecraft:water"
                | "minecraft:lava"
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
                | "minecraft:fire"
                | "minecraft:soul_fire"
                | "minecraft:seagrass"
                | "minecraft:tall_seagrass"
                | "minecraft:vine"
        )
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_world() -> World {
        World::new(KnownIds::load(), 0)
    }

    #[test]
    fn flat_generator_layout() {
        let world = test_world();
        assert_eq!(world.get_block(0, -64, 0), world.ids.bedrock);
        assert_eq!(world.get_block(0, -63, 0), world.ids.dirt);
        assert_eq!(world.get_block(0, -62, 0), world.ids.dirt);
        assert_eq!(world.get_block(0, -61, 0), world.ids.grass_block);
        assert_eq!(world.get_block(0, -60, 0), world.ids.air);
        assert_eq!(world.get_block(0, -65, 0), world.ids.air);
        assert_eq!(world.get_block(0, 320, 0), world.ids.air);
        assert_eq!(world.ids.grass_block, 9);
        assert_eq!(world.ids.bedrock, 88);
        assert_eq!(world.ids.dirt, 10);
        assert_eq!(world.ids.air, 0);
    }

    #[test]
    fn set_and_get_block_across_chunks() {
        let mut world = test_world();
        let stone = world.ids.stone;
        assert!(!world.set_block(5, -60, 5, world.ids.air)); // already air
        assert!(world.set_block(5, -60, 5, stone));
        assert_eq!(world.get_block(5, -60, 5), stone);
        assert!(world.set_block(-1, 100, -1, stone));
        assert_eq!(world.get_block(-1, 100, -1), stone);
        assert_eq!(world.loaded_chunks(), 2);
        assert_eq!(world.dirty_chunks(), 2);
        // Out of bounds writes are ignored.
        assert!(!world.set_block(0, 320, 0, stone));
        assert!(!world.set_block(0, -65, 0, stone));
        // Removing a flat block works.
        assert!(world.set_block(0, -61, 0, world.ids.air));
        assert_eq!(world.get_block(0, -61, 0), world.ids.air);
    }

    #[test]
    fn heightmap_matches_vanilla_flat() {
        let world = test_world();
        let hm = world.heightmap_longs(0, 0);
        assert_eq!(hm.len(), 37);
        assert_eq!(hm[0] as u64, 0x0100804020100804u64);
        // Adding a block above the surface raises that column.
        let mut world = test_world();
        world.set_block(0, 100, 0, world.ids.stone);
        let hm = world.heightmap_longs(0, 0);
        // column index 0 -> value = 100 - (-64) + 1 = 165
        assert_eq!(hm[0] as u64 & 0x1FF, 165);
        // column 1 unchanged
        assert_eq!((hm[0] as u64 >> 9) & 0x1FF, 4);
    }

    #[test]
    fn terrain_generator_produces_ground_water_and_valid_packet() {
        let world = World::with_level_type(KnownIds::load(), 42, LevelType::Default);
        assert!(!world.is_flat());
        let (sx, sy, sz) = world.find_spawn();
        assert!(sy > 63, "spawn above sea level: {}", sy);
        assert_eq!(world.get_block(sx, sy - 1, sz), data::block_default("minecraft:grass_block").unwrap());
        // Bedrock is always at y=-64 and terrain stays inside the world height.
        let air = world.ids.air;
        for &(x, z) in &[(0, 0), (37, -91), (-512, 33), (1000, 1000)] {
            let h = terrain_height(42, x, z);
            assert!((12..=220).contains(&h), "height {} at {},{} out of range", h, x, z);
            assert_eq!(world.get_block(x, -64, z), world.ids.bedrock);
            assert_ne!(world.get_block(x, h, z), air, "surface block at {},{} y={}", x, z, h);
            assert_eq!(world.get_block(x, h + 40, z), air);
        }
        // Generation is deterministic, including biome cells.
        let a = world.generated_chunk(3, -2);
        let b = world.generated_chunk(3, -2);
        assert_eq!(a.blocks, b.blocks);
        assert_eq!(a.biomes, b.biomes);
        assert_eq!(a.biomes.len(), SECTIONS * 64);
        // Chunk packet has the terrain heightmap and sky light arrays.
        let payload = world.chunk_payload(0, 0);
        let mut r = aether_protocol::Reader::new(&payload);
        let cx = r.read_i32().unwrap();
        let cz = r.read_i32().unwrap();
        assert_eq!((cx, cz), (0, 0));
        let hm_count = r.read_varint().unwrap();
        assert_eq!(hm_count, 3);
        for _ in 0..hm_count {
            let _kind = r.read_varint().unwrap();
            let len = r.read_varint().unwrap();
            for _ in 0..len {
                let _ = r.read_i64().unwrap();
            }
        }
        let size = r.read_varint().unwrap() as usize;
        let sections = r.read_fixed(size).unwrap();
        assert!(size > 8, "terrain sections are not empty");
        assert!(!sections.is_empty());
        let entities = r.read_varint().unwrap();
        assert_eq!(entities, 0);
        // Sky light mask must have bits set for lit sections.
        let sky_mask_len = r.read_varint().unwrap() as usize;
        let sky_mask = r.read_fixed(sky_mask_len).unwrap();
        assert!(sky_mask.iter().any(|&b| b != 0));
        let heightmap = world.heightmap_longs(0, 0);
        assert_eq!(heightmap.len(), 37);
        assert_ne!(heightmap[0], 0x0100804020100804u64 as i64, "terrain heightmap differs from flat");
    }

    #[test]
    fn terrain_generator_has_biomes_ores_caves_and_vegetation() {
        let world = World::with_level_type(KnownIds::load(), 12345, LevelType::Default);
        let ids = &world.ids;
        let air = ids.air;
        let mut ores = 0usize;
        let mut deepslate = 0usize;
        let mut cave_air = 0usize;
        let mut water = 0usize;
        let mut plants = 0usize;
        let mut logs = 0usize;
        let mut leaves = 0usize;
        let mut biome_ids: std::collections::HashSet<u16> = std::collections::HashSet::new();
        let mut tree_names: std::collections::HashSet<&'static str> = std::collections::HashSet::new();
        let mut chunk_list = Vec::new();
        for cz in -2..=2 {
            for cx in -2..=2 {
                // Land region with plains, savanna, forests and cave biomes.
                chunk_list.push((-60 + cx, -12 + cz));
            }
        }
        chunk_list.push((0, 0)); // ocean chunk near the origin
        for (cx, cz) in chunk_list {
                let chunk = world.generated_chunk(cx, cz);
                assert_eq!(chunk.get(cx * 16, MIN_Y, cz * 16), Some(ids.bedrock));
                biome_ids.extend(chunk.biomes.iter().copied());
                for zz in 0..16i32 {
                    for xx in 0..16i32 {
                        let wx = cx * 16 + xx;
                        let wz = cz * 16 + zz;
                        // Ground top of this vanilla column (skipping air, fluids,
                        // tree blocks and surface plants).
                        let mut h = MAX_Y;
                        while h >= MIN_Y {
                            let Some(state) = chunk.get(wx, h, wz) else { break };
                            let skip = match data::block_name(state) {
                                Some("minecraft:air") | Some("minecraft:water") | Some("minecraft:lava") => true,
                                Some(n) => {
                                    n.ends_with("_log")
                                        || n.ends_with("_leaves")
                                        || matches!(
                                            n,
                                            "minecraft:short_grass"
                                                | "minecraft:fern"
                                                | "minecraft:poppy"
                                                | "minecraft:dandelion"
                                                | "minecraft:oxeye_daisy"
                                                | "minecraft:cornflower"
                                                | "minecraft:allium"
                                                | "minecraft:azure_bluet"
                                                | "minecraft:lily_of_the_valley"
                                                | "minecraft:blue_orchid"
                                                | "minecraft:dead_bush"
                                                | "minecraft:seagrass"
                                                | "minecraft:red_mushroom"
                                                | "minecraft:brown_mushroom"
                                        )
                                }
                                None => false,
                            };
                            if !skip {
                                break;
                            }
                            h -= 1;
                        }
                        assert!(h >= MIN_Y, "ground block at {},{} y={}", wx, wz, h);
                        if xx == 0 && zz == 0 {
                            assert_eq!(terrain_height(12345, wx, wz), h, "column height helper at {},{} establishe", wx, wz);
                        }
                        let top = chunk.get(wx, h, wz).unwrap();
                        assert_ne!(top, air, "solid surface at {},{} y={}", wx, wz, h);
                        let clear = (h + 40).max(SEA_LEVEL + 1);
                        if clear <= MAX_Y {
                            assert_eq!(chunk.get(wx, clear, wz), Some(air), "air above {},{} y={}", wx, wz, clear);
                        }
                        for y in (MIN_Y + 1)..h {
                            let Some(state) = chunk.get(wx, y, wz) else { continue };
                            let name = data::block_name(state);
                            if name.map(|n| n.ends_with("_ore")).unwrap_or(false) {
                                ores += 1;
                            }
                            if data::block_name(state) == Some("minecraft:deepslate") {
                                deepslate += 1;
                            }
                            if state == air && y <= h - 6 {
                                cave_air += 1;
                            }
                        }
                        for y in (h + 1)..=(h + 16).min(MAX_Y) {
                            let Some(state) = chunk.get(wx, y, wz) else { continue };
                            match data::block_name(state) {
                                Some("minecraft:water") => water += 1,
                                Some(n) if n.ends_with("_log") => {
                                    logs += 1;
                                    tree_names.insert(n);
                                }
                                Some(n) if n.ends_with("_leaves") => leaves += 1,
                                Some(
                                    "minecraft:short_grass"
                                    | "minecraft:fern"
                                    | "minecraft:poppy"
                                    | "minecraft:dandelion"
                                    | "minecraft:oxeye_daisy"
                                    | "minecraft:cornflower"
                                    | "minecraft:allium"
                                    | "minecraft:azure_bluet"
                                    | "minecraft:lily_of_the_valley"
                                    | "minecraft:blue_orchid"
                                    | "minecraft:dead_bush"
                                    | "minecraft:seagrass",
                                ) => plants += 1,
                                _ => {}
                            }
                        }
                    }
                }
        }
        // Ocean columns hold water (or ice in frozen oceans) at sea level.
        'oceans: for gz in -24..=24 {
            for gx in -24..=24 {
                if water >= 5 {
                    break 'oceans;
                }
                let wx = gx * 200;
                let wz = gz * 200;
                if terrain_height(12345, wx, wz) < SEA_LEVEL - 2 {
                    let chunk = world.generated_chunk(wx.div_euclid(16), wz.div_euclid(16));
                    let at_sea = chunk.get(wx, SEA_LEVEL, wz).and_then(data::block_name);
                    assert!(
                        matches!(at_sea, Some("minecraft:water") | Some("minecraft:ice")),
                        "ocean column {},{} should be water or ice at sea level, got {:?}",
                        wx, wz, at_sea
                    );
                    water += 1;
                }
            }
        }
        assert!(ores > 50, "expected ore blocks, found {}", ores);
        assert!(deepslate > 300, "expected deepslate below y=0, found {}", deepslate);
        assert!(cave_air > 20, "expected cave air, found {}", cave_air);
        assert!(water > 0, "expected ocean or river water, found {}", water);
        assert!(plants > 5, "expected surface plants, found {}", plants);
        assert!(logs > 0 && leaves > 0, "expected trees, logs={} leaves={}", logs, leaves);
        assert!(!biome_ids.is_empty(), "chunks should carry biome cells");
        assert!(
            ["minecraft:oak_log", "minecraft:birch_log", "minecraft:spruce_log", "minecraft:acacia_log", "minecraft:jungle_log", "minecraft:cherry_log"]
                .iter()
                .any(|name| tree_names.contains(name)),
            "expected at least one temperate or warm tree type, got {:?}",
            tree_names
        );
        for &id in &biome_ids {
            let name = data::biome_name(id as i32).expect("biome id is registered");
            assert!(name.starts_with("minecraft:"));
        }

        // Column helpers used by mob spawning and AI.
        let (sx, sy, sz) = world.find_spawn();
        let (gy, gs) = world.ground_column(sx, sz).expect("ground at spawn");
        assert_eq!(gs, world.ids.grass_block, "spawn ground should be grass");
        assert!(gy < sy, "ground {} below spawn {}", gy, sy);
        assert!(world.column_top(0, 0).is_some());
        assert!(world.ground_below(0, 0, 200).is_some());
        let flat = test_world();
        assert_eq!(flat.column_top(0, 0), Some((-61, flat.ids.grass_block)));
        assert_eq!(flat.ground_column(0, 0), Some((-61, flat.ids.grass_block)));
    }

    #[test]
    fn terrain_biomes_cover_multiple_climates() {
        use std::collections::HashMap;
        let mut counts: HashMap<&'static str, usize> = HashMap::new();
        for gz in -12..=12 {
            for gx in -12..=12 {
                let name = biome_name_at(12345, gx * 400, gz * 400);
                *counts.entry(name).or_default() += 1;
            }
        }
        for &name in counts.keys() {
            assert!(data::biome_id(name).is_some(), "unregistered biome {}", name);
        }
        let oceans = counts.keys().filter(|n| n.contains("ocean")).count();
        let cold: usize = counts
            .iter()
            .filter(|(n, _)| n.contains("snowy") || n.contains("frozen") || n.contains("peaks") || n.contains("slopes") || n.contains("grove") || n.contains("ice_spikes"))
            .map(|(_, &c)| c)
            .sum();
        assert!(
            counts.len() >= 12,
            "climate scan should reach many biomes, got {}: {:?}",
            counts.len(),
            counts.keys().collect::<Vec<_>>()
        );
        assert!(oceans >= 2, "ocean biomes present: {:?}", counts.keys().filter(|n| n.contains("ocean")).collect::<Vec<_>>());
        assert!(cold > 0, "cold biomes present");
        assert_eq!(counts.values().sum::<usize>(), 25 * 25, "all climate scan samples counted");
        for &biome in ALL_BIOMES {
            assert!(data::biome_id(biome.name()).is_some(), "unregistered {}", biome.name());
            assert_eq!(biome.id() as i32, data::biome_id(biome.name()).unwrap());
        }
    }

    #[test]
    fn terrain_chunk_biomes_match_network_and_disk() {
        let world = World::with_level_type(KnownIds::load(), 12345, LevelType::Default);
        let mut chosen = None;
        'outer: for cz in -6..=6 {
            for cx in -6..=6 {
                let chunk = world.generated_chunk(cx, cz);
                if chunk.biomes.iter().any(|&b| b != chunk.biomes[0]) {
                    chosen = Some((cx, cz, chunk));
                    break 'outer;
                }
            }
        }
        let (cx, cz, chunk) = chosen.expect("a mixed-biome chunk near the origin");
        let payload = world.chunk_payload(cx, cz);
        let mut r = aether_protocol::Reader::new(&payload);
        assert_eq!(r.read_i32().unwrap(), cx);
        assert_eq!(r.read_i32().unwrap(), cz);
        let hm = r.read_varint().unwrap();
        for _ in 0..hm {
            let _kind = r.read_varint().unwrap();
            let len = r.read_varint().unwrap();
            for _ in 0..len {
                let _ = r.read_i64().unwrap();
            }
        }
        let size = r.read_varint().unwrap() as usize;
        let section_bytes = r.read_fixed(size).unwrap();
        let decoded = decode_section_biomes(section_bytes);
        for (section, cells) in decoded.iter().enumerate() {
            assert_eq!(cells.as_slice(), chunk.section_biomes(section), "network biome cells in section {}", section);
        }
        let nbt = world.chunk_nbt(cx, cz, None);
        let reloaded = Chunk::from_nbt(&nbt, &world.ids).unwrap();
        assert_eq!(reloaded.biomes, chunk.biomes, "disk biome cells survive a roundtrip");
        let flat = test_world();
        assert_eq!(flat.generated_chunk(0, 0).biomes, vec![flat.ids.plains_biome as u16; SECTIONS * 64]);
        assert_eq!(decode_section_biomes(&{
            let p = flat.chunk_payload(0, 0);
            let mut r = aether_protocol::Reader::new(&p);
            let _ = (r.read_i32().unwrap(), r.read_i32().unwrap());
            let hm = r.read_varint().unwrap();
            for _ in 0..hm {
                let _ = r.read_varint().unwrap();
                let len = r.read_varint().unwrap();
                for _ in 0..len {
                    let _ = r.read_i64().unwrap();
                }
            }
            let size = r.read_varint().unwrap() as usize;
            r.read_fixed(size).unwrap().to_vec()
        })[0], vec![flat.ids.plains_biome as u16; 64]);
    }

    /// Decodes the biome containers of every section from the payload bytes of
    /// the sections list (the part after the heightmaps in `chunk_payload`).
    fn decode_section_biomes(bytes: &[u8]) -> Vec<Vec<u16>> {
        let mut r = aether_protocol::Reader::new(bytes);
        let mut out = Vec::with_capacity(SECTIONS);
        for _ in 0..SECTIONS {
            let _non_air = r.read_i16().unwrap();
            let _fluids = r.read_i16().unwrap();
            let bits = r.read_u8().unwrap() as usize;
            if bits == 0 {
                let _ = r.read_varint().unwrap();
            } else {
                if bits <= 8 {
                    let n = r.read_varint().unwrap() as usize;
                    for _ in 0..n {
                        let _ = r.read_varint().unwrap();
                    }
                }
                let per_long = 64 / bits;
                for _ in 0..SECTION_VOLUME.div_ceil(per_long) {
                    let _ = r.read_i64().unwrap();
                }
            }
            let bbits = r.read_u8().unwrap() as usize;
            if bbits == 0 {
                let id = r.read_varint().unwrap() as u16;
                out.push(vec![id; 64]);
            } else {
                let n = r.read_varint().unwrap() as usize;
                let palette: Vec<u16> = (0..n).map(|_| r.read_varint().unwrap() as u16).collect();
                let per_long = 64 / bbits;
                let mut longs = Vec::new();
                for _ in 0..64usize.div_ceil(per_long) {
                    longs.push(r.read_i64().unwrap() as u64);
                }
                let mask = (1u64 << bbits) - 1;
                let mut cells = Vec::with_capacity(64);
                for i in 0..64 {
                    let idx = ((longs[i / per_long] >> ((i % per_long) * bbits)) & mask) as usize;
                    cells.push(palette.get(idx).copied().unwrap_or(0));
                }
                out.push(cells);
            }
        }
        out
    }

    #[test]
    fn flat_chunk_packet_matches_vanilla_capture() {
        let world = test_world();
        let ours = world.chunk_packet(0, 0);
        let golden = data::golden("flat_chunk_0_0.bin").expect("golden chunk");
        assert_eq!(ours.len(), golden.len(), "chunk packet length differs");
        assert_eq!(ours, golden, "chunk packet bytes differ from vanilla 26.3 capture");
    }

    #[test]
    fn negative_coordinate_chunk_matches_vanilla_capture() {
        let world = test_world();
        let ours = world.chunk_packet(-1, -1);
        let golden = data::golden("flat_chunk_m1_m1.bin").expect("golden chunk");
        assert_eq!(ours, golden, "chunk (-1,-1) differs from vanilla 26.3 capture");
    }

    #[test]
    fn chunk_nbt_roundtrip_preserves_blocks() {
        let mut world = test_world();
        let stone = world.ids.stone;
        let oak = data::block_default("minecraft:oak_planks").unwrap();
        world.set_block(1, -60, 2, stone);
        world.set_block(15, 200, 15, oak);
        let nbt = world.chunk_nbt(0, 0, None);
        assert_eq!(nbt.get_i32("DataVersion"), Some(5023));
        assert_eq!(nbt.get_str("Status"), Some("minecraft:full"));
        let sections = nbt.get("sections").unwrap().as_list().unwrap();
        assert_eq!(sections.len(), SECTIONS);
        let mut chunk = Chunk::from_nbt(&nbt, &world.ids).unwrap();
        assert_eq!(chunk.x, 0);
        assert_eq!(chunk.z, 0);
        assert_eq!(chunk.get(1, -60, 2), Some(stone));
        assert_eq!(chunk.get(15, 200, 15), Some(oak));
        assert_eq!(chunk.get(0, -64, 0), Some(world.ids.bedrock));
        assert_eq!(chunk.get(0, 50, 0), Some(world.ids.air));
        // Palette with snow property roundtrips.
        let snowy = data::block_state("minecraft:grass_block", &[("snowy", "true")]).unwrap();
        chunk.set(3, -61, 3, snowy);
        world.chunks.insert((0, 0), chunk);
        let nbt2 = world.chunk_nbt(0, 0, None);
        let chunk2 = Chunk::from_nbt(&nbt2, &world.ids).unwrap();
        assert_eq!(chunk2.get(3, -61, 3), Some(snowy));
    }

    #[test]
    fn chunk_region_save_and_load() {
        let dir = std::env::temp_dir().join(format!("aether-world-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let region_dir = dir.join("region");
        let legacy_dir = dir.join("legacy");
        let mut world = test_world();
        let stone = world.ids.stone;
        world.set_block(4, 10, 4, stone);
        assert_eq!(world.save_dirty(&region_dir).unwrap(), 1);
        assert_eq!(world.dirty_chunks(), 0);
        let mut reloaded = test_world();
        assert!(reloaded.load_chunk(&region_dir, &legacy_dir, 0, 0));
        assert_eq!(reloaded.get_block(4, 10, 4), stone);
        assert_eq!(reloaded.get_block(0, -61, 0), reloaded.ids.grass_block);
        assert!(!reloaded.load_chunk(&region_dir, &legacy_dir, 5, 5));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn disk_chunk_direct_palette_roundtrip_and_field_preservation() {
        // Collect 300 distinct valid block states (more than 256).
        let mut states = Vec::new();
        let mut id = 0u32;
        while states.len() < 300 && id < 40_000 {
            if data::block_state_info(id).is_some() {
                states.push(id as u16);
            }
            id += 1;
        }
        assert_eq!(states.len(), 300, "need 300 valid block states");
        let mut world = test_world();
        // Spread the 300 states over two y layers of section 0 (y=-64 and y=-63).
        for (i, &state) in states.iter().enumerate() {
            let x = (i % 16) as i32;
            let z = ((i / 16) % 16) as i32;
            let y = -64 + (i / 256) as i32;
            world.set_block(x, y, z, state as u32);
        }
        let mut existing = Compound::new();
        existing.insert("CustomField", Tag::Int(7));
        existing.insert("entities", Tag::List(vec![Tag::Compound(Compound::new())]));
        let nbt = world.chunk_nbt(0, 0, Some(&existing));
        assert_eq!(nbt.get_i32("CustomField"), Some(7), "unknown field preserved");
        assert_eq!(nbt.get("entities").and_then(|t| t.as_list()).map(|l| l.len()), Some(1), "existing entities preserved");
        let sections = nbt.get("sections").unwrap().as_list().unwrap();
        let sec0 = sections[0].as_compound().unwrap();
        let bs = sec0.get_compound("block_states").unwrap();
        assert!(bs.get("palette").is_none(), "direct storage has no palette");
        assert_eq!(bs.get("data").and_then(|t| t.as_long_array()).map(|l| l.len()), Some(1024), "16 bits per entry => 1024 longs");
        // Roundtrip through the on-disk NBT codec.
        let bytes = aether_nbt::write_root("", &nbt);
        let root = aether_nbt::read_root(&bytes).unwrap();
        let chunk = Chunk::from_nbt(&root, &world.ids).unwrap();
        for (i, &state) in states.iter().enumerate() {
            let x = (i % 16) as i32;
            let z = ((i / 16) % 16) as i32;
            let y = -64 + (i / 256) as i32;
            assert_eq!(chunk.get(x, y, z), Some(state as u32), "state at index {}", i);
        }
        // A flat chunk still uses the palette format.
        let flat = world.chunk_nbt(1, 1, None);
        let fsections = flat.get("sections").unwrap().as_list().unwrap();
        let fbs = fsections[0].as_compound().unwrap().get_compound("block_states").unwrap();
        assert!(fbs.get("palette").is_some());
        assert_eq!(flat.get("entities").and_then(|t| t.as_list()).map(|l| l.len()), Some(0));
    }

    #[test]
    fn light_updates_follow_block_changes_and_cross_borders() {
        let ids = KnownIds::load();
        let mut world = World::new(ids, 0);
        for cx in 0..=1 {
            let chunk = world.generated_chunk(cx, 0);
            world.chunks.insert((cx, 0), chunk);
        }
        world.ensure_light_loaded();
        assert!(world.chunks[&(0, 0)].light.is_some());
        // Open sky above the flat ground: sky 15, no block light.
        assert_eq!(world.light_levels(4, -60, 4), (15, 0));
        // Below the grass block is dark.
        assert_eq!(world.light_levels(4, -62, 4).0, 0);

        // A torch placed at the chunk border lights the neighbour chunk.
        let torch = data::block_default("minecraft:torch").unwrap();
        assert!(world.set_block(15, -60, 4, torch));
        let changed = world.relight_area(0, 0);
        assert!(changed.contains(&(0, 0)) && changed.contains(&(1, 0)));
        assert_eq!(world.light_levels(15, -60, 4), (15, 14));
        assert_eq!(world.light_levels(16, -60, 4).1, 13, "light crosses the chunk border");
        assert!(world.chunk_light_data(0, 0).is_some());

        // Removing the torch removes its light again (no stale light).
        assert!(world.set_block(15, -60, 4, world.ids.air));
        world.relight_area(0, 0);
        assert_eq!(world.light_levels(15, -60, 4).1, 0);
        assert_eq!(world.light_levels(16, -60, 4).1, 0);

        // The same edit in a terrain world keeps the local light packet
        // decodable and updates the stored chunk payload.
        let mut terrain = World::with_level_type(KnownIds::load(), 12345, LevelType::Default);
        let chunk = terrain.generated_chunk(0, 0);
        terrain.chunks.insert((0, 0), chunk);
        terrain.ensure_light_loaded();
        let (sx, sy, sz) = terrain.find_spawn();
        let (sky, block) = terrain.light_levels(sx, sy + 2, sz);
        assert_eq!(sky, 15, "open sky at spawn");
        assert_eq!(block, 0);
        let payload = terrain.chunk_payload(0, 0);
        assert!(!payload.is_empty());
    }

    #[test]
    fn relight_keeps_light_from_a_neighbour_chunk() {
        let ids = KnownIds::load();
        let mut world = World::new(ids, 0);
        for cx in 0..=1 {
            let chunk = world.generated_chunk(cx, 0);
            world.chunks.insert((cx, 0), chunk);
        }
        world.ensure_light_loaded();
        // Torch near the border in chunk (1,0) lights chunk (0,0).
        let torch = data::block_default("minecraft:torch").unwrap();
        assert!(world.set_block(16, -60, 4, torch));
        world.relight_area(1, 0);
        assert_eq!(world.light_levels(15, -60, 4).1, 13);
        // An unrelated edit in chunk (0,0) must not drop the neighbour light.
        let stone = data::block_default("minecraft:stone").unwrap();
        assert!(world.set_block(2, -60, 10, stone));
        world.relight_area(0, 0);
        assert_eq!(world.light_levels(15, -60, 4).1, 13, "light from the neighbouring chunk survives a relight");
        // Removing the torch darkens both chunks again.
        assert!(world.set_block(16, -60, 4, world.ids.air));
        world.relight_area(1, 0);
        assert_eq!(world.light_levels(15, -60, 4).1, 0);
        assert_eq!(world.light_levels(16, -60, 4).1, 0);
    }

    #[test]
    fn light_data_matches_vanilla_tail() {
        let world = test_world();
        let packet = world.chunk_packet(0, 0);
        let golden = data::golden("flat_chunk_0_0.bin").unwrap();
        // The last 4109 bytes of the vanilla packet are the light data.
        assert_eq!(&packet[packet.len() - 4109..], &golden[golden.len() - 4109..]);
    }
}
