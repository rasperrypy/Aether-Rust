//! Base (pre-surface, pre-feature) chunk generation from the vanilla 26.3
//! density field and `NoiseBasedAquifer`.

use super::aquifer::{AquiferBlock, NoiseBasedAquifer};
use super::density::Worldgen;
use super::volume::Volume;

pub struct BaseChunk {
    /// 16 × height × 16 blocks in vanilla volume index order (y fastest).
    pub blocks: Vec<AquiferBlock>,
    /// 4 × (height/4) × 4 biome cells in quart index order (y fastest).
    pub biomes: Vec<&'static str>,
}

/// Runs `final_density` and the noise aquifer for one overworld chunk.
pub fn generate_base_chunk(wg: &Worldgen, chunk_x: i32, chunk_z: i32) -> BaseChunk {
    let size_y = wg.height as usize;
    let volume = Volume::new(16, size_y, 16, chunk_x * 16, wg.min_y, chunk_z * 16);
    let density = wg.sample_named_volume(wg.router.final_density, &volume);
    let mut aquifer = NoiseBasedAquifer::new(wg, &volume);
    let mut blocks = vec![AquiferBlock::Air; volume.size()];
    for z in 0..16 {
        for x in 0..16 {
            let block_x = volume.block_x(x);
            let block_z = volume.block_z(z);
            for y in 0..size_y {
                let index = volume.index(x, y, z);
                let block_y = volume.block_y(y);
                blocks[index] = aquifer.compute_substance(
                    wg,
                    block_x,
                    block_y,
                    block_z,
                    density.get(index) as f64,
                );
            }
        }
    }
    let biomes = wg.biome_cells_volume(chunk_x, chunk_z);
    BaseChunk { blocks, biomes }
}

/// Highest solid (stone-default) block y in one column, matching the base
/// chunk generator at this `(block_x, block_z)`. Returns `min_y - 1` when the
/// column has no solid block.
pub fn base_column_top(wg: &Worldgen, block_x: i32, block_z: i32) -> i32 {
    let size_y = wg.height as usize;
    let volume = Volume::new(1, size_y, 1, block_x, wg.min_y, block_z);
    let density = wg.sample_named_volume(wg.router.final_density, &volume);
    let mut aquifer = NoiseBasedAquifer::new(wg, &volume);
    for y in (0..size_y).rev() {
        let block_y = volume.block_y(y);
        let index = volume.index(0, y, 0);
        let state = aquifer.compute_substance(
            wg,
            block_x,
            block_y,
            block_z,
            density.get(index) as f64,
        );
        if state == AquiferBlock::Solid {
            return block_y;
        }
    }
    wg.min_y - 1
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::data;

    fn decode_states(encoded: &str) -> Vec<char> {
        let mut out = Vec::with_capacity(16 * 384 * 16);
        for run in encoded.split(',') {
            let (count, ch) = run.split_at(run.len() - 1);
            let count: usize = count.parse().expect("run length");
            let ch = ch.chars().next().unwrap();
            for _ in 0..count {
                out.push(ch);
            }
        }
        out
    }

    fn decode_biomes(encoded: &str) -> Vec<String> {
        let mut out = Vec::with_capacity(4 * 96 * 4);
        for run in encoded.split(',') {
            let (count, name) = run.split_once(' ').expect("biome run");
            let count: usize = count.parse().expect("run length");
            for _ in 0..count {
                out.push(format!("minecraft:{name}"));
            }
        }
        out
    }

    fn state_char(block: AquiferBlock) -> char {
        match block {
            AquiferBlock::Solid => 'S',
            AquiferBlock::Air => 'A',
            AquiferBlock::Water => 'W',
            AquiferBlock::Lava => 'L',
        }
    }

    #[test]
    fn base_chunk_blocks_and_biomes_match_vanilla_26_3_reference() {
        let wg = Worldgen::new(12345);
        let lines: Vec<&str> = data::CHUNK_REFERENCE.lines().collect();
        let mut checked = 0;
        let mut i = 0;
        while i + 2 < lines.len() {
            let header = lines[i];
            if !header.starts_with("chunk ") {
                i += 1;
                continue;
            }
            let f: Vec<&str> = header.split_whitespace().collect();
            let chunk_x: i32 = f[1].parse().unwrap();
            let chunk_z: i32 = f[2].parse().unwrap();
            let expected_states = decode_states(lines[i + 1].strip_prefix("states ").unwrap());
            let expected_biomes = decode_biomes(lines[i + 2].strip_prefix("biomes ").unwrap());
            let got = generate_base_chunk(&wg, chunk_x, chunk_z);
            assert_eq!(got.blocks.len(), expected_states.len());
            let mut mismatches = 0;
            for (index, (block, &want)) in got.blocks.iter().zip(&expected_states).enumerate() {
                let got_ch = state_char(*block);
                if got_ch != want {
                    if mismatches < 5 {
                        let y = index % 384;
                        let x = (index / 384) % 16;
                        let z = index / (384 * 16);
                        eprintln!(
                            "chunk ({chunk_x},{chunk_z}) block ({x},{},{z}) idx {index}: got {got_ch} want {want}",
                            y as i32 - 64
                        );
                    }
                    mismatches += 1;
                }
            }
            assert_eq!(mismatches, 0, "block mismatches in chunk ({chunk_x},{chunk_z})");
            assert_eq!(got.biomes, expected_biomes, "biome cells in chunk ({chunk_x},{chunk_z})");
            checked += 1;
            i += 3;
        }
        assert_eq!(checked, 3, "expected three reference chunks");
    }
}
