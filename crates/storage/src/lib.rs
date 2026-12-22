//! World storage for the 26.3 world layout: Anvil region files, gzip NBT
//! (`level.dat`, player data) and atomic file replacement.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use aether_nbt::{Compound, Tag};
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use flate2::Compression;

pub const REGION_SECTOR: usize = 4096;
pub const REGION_HEADER_SECTORS: usize = 2;

#[derive(Debug, thiserror::Error)]
pub enum StorageError {
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),
    #[error("NBT error: {0}")]
    Nbt(#[from] aether_nbt::NbtError),
    #[error("compression error: {0}")]
    Compression(#[from] aether_compression::CompressionError),
    #[error("invalid region data: {0}")]
    Region(String),
}

/// Compresses bytes with gzip (used for level.dat and player data).
pub fn gzip_compress(data: &[u8]) -> Result<Vec<u8>, StorageError> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::new(6));
    encoder.write_all(data)?;
    Ok(encoder.finish()?)
}

/// Decompresses gzip data, refusing to allocate more than `max_size` bytes.
pub fn gzip_decompress(data: &[u8], max_size: usize) -> Result<Vec<u8>, StorageError> {
    let decoder = GzDecoder::new(data);
    let mut out = Vec::new();
    decoder.take(max_size as u64 + 1).read_to_end(&mut out)?;
    if out.len() > max_size {
        return Err(StorageError::Region(format!("gzip data exceeds {} bytes", max_size)));
    }
    Ok(out)
}

/// Compresses bytes as a standard gzip NBT file.
pub fn encode_gzip_nbt(root_name: &str, value: &Compound) -> Result<Vec<u8>, StorageError> {
    gzip_compress(&aether_nbt::write_root(root_name, value))
}

/// Reads a gzip-compressed named-root NBT file.
pub fn read_gzip_nbt(path: &Path) -> Result<Compound, StorageError> {
    let raw = std::fs::read(path)?;
    let data = gzip_decompress(&raw, 64 * 1024 * 1024)?;
    Ok(aether_nbt::read_root(&data)?)
}

/// Writes bytes to `path` through a temporary file and an atomic rename.
pub fn write_atomic(path: &Path, data: &[u8]) -> Result<(), StorageError> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    std::fs::write(&tmp, data)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

/// Writes a gzip NBT file atomically.
pub fn write_gzip_nbt_atomic(path: &Path, root_name: &str, value: &Compound) -> Result<(), StorageError> {
    write_atomic(path, &encode_gzip_nbt(root_name, value)?)
}

/// Directory holding region files for the overworld in the 26.3 layout
/// (`dimensions/minecraft/overworld/region`).
pub fn overworld_region_dir(world_dir: &Path) -> PathBuf {
    world_dir.join("dimensions").join("minecraft").join("overworld").join("region")
}

/// Legacy pre-1.18 region directory, used only as a read fallback.
pub fn legacy_region_dir(world_dir: &Path) -> PathBuf {
    world_dir.join("region")
}

/// Player data file path for a UUID (`players/data/<uuid>.dat`).
pub fn player_data_path(world_dir: &Path, uuid: &str) -> PathBuf {
    world_dir.join("players").join("data").join(format!("{}.dat", uuid))
}

fn region_path(region_dir: &Path, rx: i32, rz: i32) -> PathBuf {
    region_dir.join(format!("r.{}.{}.mca", rx, rz))
}

fn chunk_index(cx: i32, cz: i32) -> usize {
    ((cx & 31) + (cz & 31) * 32) as usize
}

fn decompress_region_payload(compression: u8, data: &[u8]) -> Result<Vec<u8>, StorageError> {
    match compression {
        1 => gzip_decompress(data, 64 * 1024 * 1024),
        2 => Ok(aether_compression::decompress(data, 64 * 1024 * 1024)?),
        3 => Ok(data.to_vec()),
        other => Err(StorageError::Region(format!("unsupported compression type {}", other))),
    }
}

fn compress_region_payload(data: &[u8]) -> Result<Vec<u8>, StorageError> {
    Ok(aether_compression::compress(data, 6)?)
}

/// Reads one chunk from the region directory as a named-root NBT compound.
/// Checks `region_dir` first and the legacy `region/` directory as fallback.
pub fn read_chunk_from_dirs(region_dir: &Path, legacy_dir: &Path, cx: i32, cz: i32) -> Result<Option<Compound>, StorageError> {
    let rx = cx >> 5;
    let rz = cz >> 5;
    for dir in [region_dir, legacy_dir] {
        let path = region_path(dir, rx, rz);
        if !path.exists() {
            continue;
        }
        let raw = std::fs::read(&path)?;
        let Some(nbt) = read_region_chunk(&raw, cx, cz)? else {
            continue;
        };
        return Ok(Some(nbt));
    }
    Ok(None)
}

/// Reads one chunk from raw region file bytes.
pub fn read_region_chunk(region: &[u8], cx: i32, cz: i32) -> Result<Option<Compound>, StorageError> {
    if region.len() < REGION_SECTOR * REGION_HEADER_SECTORS {
        return Err(StorageError::Region("region file is shorter than its header".into()));
    }
    let idx = chunk_index(cx, cz);
    let loc = u32::from_be_bytes(region[idx * 4..idx * 4 + 4].try_into().unwrap());
    if loc == 0 {
        return Ok(None);
    }
    let offset = ((loc >> 8) as usize) * REGION_SECTOR;
    if offset + 5 > region.len() {
        return Err(StorageError::Region("chunk offset outside region file".into()));
    }
    let length = u32::from_be_bytes(region[offset..offset + 4].try_into().unwrap()) as usize;
    if length < 1 || offset + 4 + length > region.len() {
        return Err(StorageError::Region("chunk length outside region file".into()));
    }
    let compression = region[offset + 4];
    let payload = decompress_region_payload(compression, &region[offset + 5..offset + 4 + length])?;
    Ok(Some(aether_nbt::read_root(&payload)?))
}

/// Saves chunks (raw uncompressed NBT bytes, grouped by region) to the region
/// directory. Existing chunks in the touched region files are preserved. Each
/// region file is rewritten atomically.
pub fn save_chunks(region_dir: &Path, chunks: &[(i32, i32, Vec<u8>)]) -> Result<usize, StorageError> {
    if chunks.is_empty() {
        return Ok(0);
    }
    std::fs::create_dir_all(region_dir)?;
    let mut by_region: BTreeMap<(i32, i32), Vec<(usize, Vec<u8>)>> = BTreeMap::new();
    for (cx, cz, nbt) in chunks {
        let key = (*cx >> 5, *cz >> 5);
        by_region.entry(key).or_default().push((chunk_index(*cx, *cz), nbt.clone()));
    }
    let mut saved = 0;
    for ((rx, rz), updates) in by_region {
        let path = region_path(region_dir, rx, rz);
        let mut existing: BTreeMap<usize, Vec<u8>> = BTreeMap::new();
        if path.exists() {
            let raw = std::fs::read(&path)?;
            if raw.len() >= REGION_HEADER_SECTORS * REGION_SECTOR {
                for idx in 0..1024usize {
                    let loc = u32::from_be_bytes(raw[idx * 4..idx * 4 + 4].try_into().unwrap());
                    if loc == 0 {
                        continue;
                    }
                    let offset = ((loc >> 8) as usize) * REGION_SECTOR;
                    if offset + 5 > raw.len() {
                        continue;
                    }
                    let length = u32::from_be_bytes(raw[offset..offset + 4].try_into().unwrap()) as usize;
                    if length < 1 || offset + 4 + length > raw.len() {
                        continue;
                    }
                    let compression = raw[offset + 4];
                    if let Ok(payload) = decompress_region_payload(compression, &raw[offset + 5..offset + 4 + length]) {
                        existing.insert(idx, payload);
                    }
                }
            }
        }
        for (idx, nbt) in &updates {
            existing.insert(*idx, nbt.clone());
            saved += 1;
        }
        write_region_file(&path, &existing)?;
    }
    Ok(saved)
}

fn write_region_file(path: &Path, chunks: &BTreeMap<usize, Vec<u8>>) -> Result<(), StorageError> {
    let mut header = vec![0u8; REGION_HEADER_SECTORS * REGION_SECTOR];
    // Timestamps live in the second header sector.
    let timestamp = (aether_util::unix_seconds() as u32).to_be_bytes();
    for idx in 0..1024usize {
        header[REGION_SECTOR + idx * 4..REGION_SECTOR + idx * 4 + 4].copy_from_slice(&timestamp);
    }
    let mut body: Vec<u8> = Vec::new();
    let mut sector = REGION_HEADER_SECTORS as u32;
    for (idx, nbt) in chunks {
        let compressed = compress_region_payload(nbt)?;
        let length = 1 + compressed.len();
        let record_len = 5 + compressed.len();
        let sectors = record_len.div_ceil(REGION_SECTOR);
        if sectors > 255 {
            return Err(StorageError::Region(format!("chunk too large for a region sector count: {} bytes", nbt.len())));
        }
        let loc = (sector << 8) | sectors as u32;
        header[idx * 4..idx * 4 + 4].copy_from_slice(&loc.to_be_bytes());
        body.extend_from_slice(&(length as u32).to_be_bytes());
        body.push(2); // zlib
        body.extend_from_slice(&compressed);
        let pad = sectors * REGION_SECTOR - record_len;
        body.resize(body.len() + pad, 0);
        sector += sectors as u32;
    }
    let mut file = header;
    file.extend_from_slice(&body);
    write_atomic(path, &file)
}

/// Builds the `level.dat` root compound for a fresh 26.3 world.
pub fn default_level_root(
    level_name: &str,
    seed: i64,
    gamemode: u8,
    difficulty: u8,
    spawn: (i32, i32, i32),
) -> Compound {
    let mut data = Compound::new();
    let mut difficulty_settings = Compound::new();
    difficulty_settings.insert("difficulty", Tag::String(aether_config_difficulty_name(difficulty).to_string()));
    difficulty_settings.insert("hardcore", Tag::Byte(0));
    difficulty_settings.insert("locked", Tag::Byte(0));
    data.insert("difficulty_settings", Tag::Compound(difficulty_settings));
    data.insert("Time", Tag::Long(0));
    data.insert("version_history", Tag::List(vec![Tag::Int(5023)]));
    data.insert("GameType", Tag::Int(gamemode as i32));
    data.insert("ServerBrands", Tag::List(vec![Tag::String("aether".into())]));
    data.insert("version", Tag::Int(19133));
    data.insert("LastPlayed", Tag::Long(aether_util::unix_millis()));
    let mut spawn_compound = Compound::new();
    spawn_compound.insert(
        "pos",
        Tag::List(vec![Tag::Int(spawn.0), Tag::Int(spawn.1), Tag::Int(spawn.2)]),
    );
    spawn_compound.insert("pitch", Tag::Float(0.0));
    spawn_compound.insert("dimension", Tag::String("minecraft:overworld".into()));
    spawn_compound.insert("yaw", Tag::Float(0.0));
    data.insert("spawn", Tag::Compound(spawn_compound));
    let mut version = Compound::new();
    version.insert("Snapshot", Tag::Byte(0));
    version.insert("Series", Tag::String("main".into()));
    version.insert("Id", Tag::Int(5023));
    version.insert("Name", Tag::String("26.3".into()));
    data.insert("Version", Tag::Compound(version));
    data.insert("LevelName", Tag::String(level_name.to_string()));
    data.insert("initialized", Tag::Byte(1));
    data.insert("WasModded", Tag::Byte(0));
    data.insert("DataVersion", Tag::Int(5023));
    data.insert("allowCommands", Tag::Byte(0));
    data.insert("RandomSeed", Tag::Long(seed));
    let mut datapacks = Compound::new();
    datapacks.insert("Enabled", Tag::List(vec![Tag::String("vanilla".into())]));
    datapacks.insert("Disabled", Tag::List(vec![]));
    data.insert("DataPacks", Tag::Compound(datapacks));
    let mut root = Compound::new();
    root.insert("Data", Tag::Compound(data));
    root
}

fn aether_config_difficulty_name(id: u8) -> &'static str {
    match id {
        0 => "peaceful",
        1 => "easy",
        2 => "normal",
        3 => "hard",
        _ => "easy",
    }
}

/// Returns the `Data` compound of a `level.dat` root.
pub fn level_data(root: &Compound) -> Option<&Compound> {
    root.get_compound("Data")
}

/// Mutable `Data` compound of a `level.dat` root.
pub fn level_data_mut(root: &mut Compound) -> Option<&mut Compound> {
    root.get_mut("Data").and_then(|t| t.as_compound_mut())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gzip_roundtrip_and_limit() {
        let data = b"aether level data".repeat(50);
        let packed = gzip_compress(&data).unwrap();
        assert_eq!(gzip_decompress(&packed, 1 << 20).unwrap(), data);
        assert!(gzip_decompress(&packed, 10).is_err());
    }

    #[test]
    fn region_save_and_read_roundtrip() {
        let dir = std::env::temp_dir().join(format!("aether-storage-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let region_dir = dir.join("region");

        let mut chunk = Compound::new();
        chunk.insert("xPos", Tag::Int(3));
        chunk.insert("zPos", Tag::Int(-5));
        chunk.insert("DataVersion", Tag::Int(5023));
        let bytes = aether_nbt::write_root("", &chunk);

        assert_eq!(save_chunks(&region_dir, &[(3, -5, bytes.clone())]).unwrap(), 1);
        // Roundtrip through a fresh read.
        let read = read_chunk_from_dirs(&region_dir, &dir.join("legacy"), 3, -5).unwrap().unwrap();
        assert_eq!(read.get_i32("xPos"), Some(3));
        assert_eq!(read.get_i32("zPos"), Some(-5));
        assert_eq!(read.get_i32("DataVersion"), Some(5023));

        // Save a second chunk in the same region and make sure the first stays.
        let mut other = Compound::new();
        other.insert("xPos", Tag::Int(4));
        other.insert("zPos", Tag::Int(-5));
        let bytes2 = aether_nbt::write_root("", &other);
        save_chunks(&region_dir, &[(4, -5, bytes2.clone())]).unwrap();
        let read = read_chunk_from_dirs(&region_dir, &dir.join("legacy"), 3, -5).unwrap().unwrap();
        assert_eq!(read.get_i32("xPos"), Some(3));
        let read = read_chunk_from_dirs(&region_dir, &dir.join("legacy"), 4, -5).unwrap().unwrap();
        assert_eq!(read.get_i32("xPos"), Some(4));
        assert!(read_chunk_from_dirs(&region_dir, &dir.join("legacy"), 5, -5).unwrap().is_none());
        // File size is a multiple of 4096.
        let region_file = std::fs::read(region_dir.join("r.0.-1.mca")).unwrap();
        assert_eq!(region_file.len() % REGION_SECTOR, 0);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn level_root_has_26_3_fields() {
        let root = default_level_root("world", 42, 0, 1, (0, -60, 0));
        let data = level_data(&root).unwrap();
        assert_eq!(data.get_i32("DataVersion"), Some(5023));
        assert_eq!(data.get_str("LevelName"), Some("world"));
        assert_eq!(data.get_i64("RandomSeed"), Some(42));
        let version = data.get_compound("Version").unwrap();
        assert_eq!(version.get_str("Name"), Some("26.3"));
        assert_eq!(version.get_i32("Id"), Some(5023));
        let diff = data.get_compound("difficulty_settings").unwrap();
        assert_eq!(diff.get_str("difficulty"), Some("easy"));
        let spawn = data.get_compound("spawn").unwrap();
        assert_eq!(
            spawn.get("pos").unwrap().as_list().unwrap(),
            &[Tag::Int(0), Tag::Int(-60), Tag::Int(0)]
        );
    }
}
