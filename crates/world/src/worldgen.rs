//! Vanilla-style overworld generator for `level_type = "default"`.
//!
//! The generator replaces the earlier plains-only noise hills with a
//! multi-biome overworld modelled on vanilla 26.3:
//!
//! - climate fields (continentalness, erosion, temperature, humidity,
//!   weirdness and rivers) select from 44 overworld biomes;
//! - terrain height follows continental shelves, coastal plains, rolling
//!   hills, windswept mountains and snowy peaks, with sea level at y = 63;
//! - columns have biome-aware surface layers (grass and dirt, sand and
//!   sandstone, red sand and terracotta bands, snow, gravel, stone, mycelium,
//!   clay and podzol) over stone with deepslate below y = 0 and bedrock at
//!   y = -64;
//! - cell-interpolated 3D noise carves cheese caves and spaghetti tunnels,
//!   with lava below y = -54 and water in caves under oceans;
//! - ores use vanilla-like vein counts, sizes and triangular height
//!   distributions, with deepslate variants below y = 0 and emerald ore only
//!   in mountains;
//! - trees, giant mushrooms, cacti, flowers, grass, ferns, dead bushes,
//!   seagrass and ice are placed per biome.
//!
//! This is not Mojang's noise router: the climate and density noises are
//! Aether's own Perlin fields, so a seed does not produce the same blocks as
//! vanilla. Vanilla's worldgen data was consulted for biome layout, heights,
//! strata, ore bands and vegetation. See `KNOWN_LIMITATIONS.md`.

use aether_data as data;

use crate::{Chunk, KnownIds, MAX_Y, MIN_Y, SECTIONS, SECTION_VOLUME};

pub const SEA_LEVEL: i32 = 63;
const CAVE_Y0: i32 = -56;
const CAVE_STEP_Y: i32 = 8;
const CAVE_Y_LEVELS: usize = 34;
const CAVE_MAX_Y: i32 = 200;

/// Overworld biomes produced by the climate table.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Biome {
    Ocean,
    DeepOcean,
    ColdOcean,
    DeepColdOcean,
    FrozenOcean,
    LukewarmOcean,
    DeepLukewarmOcean,
    WarmOcean,
    Beach,
    SnowyBeach,
    StonyShore,
    River,
    FrozenRiver,
    Plains,
    SunflowerPlains,
    Forest,
    FlowerForest,
    BirchForest,
    DarkForest,
    Taiga,
    SnowyPlains,
    SnowyTaiga,
    IceSpikes,
    Desert,
    Savanna,
    SavannaPlateau,
    Badlands,
    WoodedBadlands,
    ErodedBadlands,
    Jungle,
    SparseJungle,
    BambooJungle,
    Swamp,
    CherryGrove,
    Meadow,
    MushroomFields,
    WindsweptHills,
    WindsweptForest,
    WindsweptGravellyHills,
    Grove,
    SnowySlopes,
    FrozenPeaks,
    JaggedPeaks,
    StonyPeaks,
    DappledForest,
    DeepDark,
    DripstoneCaves,
    DeepFrozenOcean,
    LushCaves,
    MangroveSwamp,
    OldGrowthBirchForest,
    OldGrowthPineTaiga,
    OldGrowthSpruceTaiga,
    PaleGarden,
    SulfurCaves,
    WindsweptSavanna,
}

impl Biome {
    pub fn name(self) -> &'static str {
        use Biome::*;
        match self {
            Ocean => "minecraft:ocean",
            DeepOcean => "minecraft:deep_ocean",
            ColdOcean => "minecraft:cold_ocean",
            DeepColdOcean => "minecraft:deep_cold_ocean",
            FrozenOcean => "minecraft:frozen_ocean",
            LukewarmOcean => "minecraft:lukewarm_ocean",
            DeepLukewarmOcean => "minecraft:deep_lukewarm_ocean",
            WarmOcean => "minecraft:warm_ocean",
            Beach => "minecraft:beach",
            SnowyBeach => "minecraft:snowy_beach",
            StonyShore => "minecraft:stony_shore",
            River => "minecraft:river",
            FrozenRiver => "minecraft:frozen_river",
            Plains => "minecraft:plains",
            SunflowerPlains => "minecraft:sunflower_plains",
            Forest => "minecraft:forest",
            FlowerForest => "minecraft:flower_forest",
            BirchForest => "minecraft:birch_forest",
            DarkForest => "minecraft:dark_forest",
            Taiga => "minecraft:taiga",
            SnowyPlains => "minecraft:snowy_plains",
            SnowyTaiga => "minecraft:snowy_taiga",
            IceSpikes => "minecraft:ice_spikes",
            Desert => "minecraft:desert",
            Savanna => "minecraft:savanna",
            SavannaPlateau => "minecraft:savanna_plateau",
            Badlands => "minecraft:badlands",
            WoodedBadlands => "minecraft:wooded_badlands",
            ErodedBadlands => "minecraft:eroded_badlands",
            Jungle => "minecraft:jungle",
            SparseJungle => "minecraft:sparse_jungle",
            BambooJungle => "minecraft:bamboo_jungle",
            Swamp => "minecraft:swamp",
            CherryGrove => "minecraft:cherry_grove",
            Meadow => "minecraft:meadow",
            MushroomFields => "minecraft:mushroom_fields",
            WindsweptHills => "minecraft:windswept_hills",
            WindsweptForest => "minecraft:windswept_forest",
            WindsweptGravellyHills => "minecraft:windswept_gravelly_hills",
            Grove => "minecraft:grove",
            SnowySlopes => "minecraft:snowy_slopes",
            FrozenPeaks => "minecraft:frozen_peaks",
            JaggedPeaks => "minecraft:jagged_peaks",
            StonyPeaks => "minecraft:stony_peaks",
            DappledForest => "minecraft:dappled_forest",
            DeepDark => "minecraft:deep_dark",
            DripstoneCaves => "minecraft:dripstone_caves",
            DeepFrozenOcean => "minecraft:deep_frozen_ocean",
            LushCaves => "minecraft:lush_caves",
            MangroveSwamp => "minecraft:mangrove_swamp",
            OldGrowthBirchForest => "minecraft:old_growth_birch_forest",
            OldGrowthPineTaiga => "minecraft:old_growth_pine_taiga",
            OldGrowthSpruceTaiga => "minecraft:old_growth_spruce_taiga",
            PaleGarden => "minecraft:pale_garden",
            SulfurCaves => "minecraft:sulfur_caves",
            WindsweptSavanna => "minecraft:windswept_savanna",
        }
    }

    pub fn from_name(name: &str) -> Option<Biome> {
        ALL_BIOMES.iter().copied().find(|biome| biome.name() == name)
    }

    pub fn id(self) -> u16 {
        data::biome_id(self.name()).unwrap_or(data::biome_id("minecraft:plains").unwrap_or(41)) as u16
    }

    fn is_mountain(self) -> bool {
        use Biome::*;
        matches!(
            self,
            WindsweptHills
                | WindsweptForest
                | WindsweptGravellyHills
                | Grove
                | SnowySlopes
                | FrozenPeaks
                | JaggedPeaks
                | StonyPeaks
                | Meadow
        )
    }
}

/// All biomes the generator can emit, used by tests.
pub const ALL_BIOMES: &[Biome] = &[
    Biome::Ocean,
    Biome::DeepOcean,
    Biome::ColdOcean,
    Biome::DeepColdOcean,
    Biome::FrozenOcean,
    Biome::LukewarmOcean,
    Biome::DeepLukewarmOcean,
    Biome::WarmOcean,
    Biome::Beach,
    Biome::SnowyBeach,
    Biome::StonyShore,
    Biome::River,
    Biome::FrozenRiver,
    Biome::Plains,
    Biome::SunflowerPlains,
    Biome::Forest,
    Biome::FlowerForest,
    Biome::BirchForest,
    Biome::DarkForest,
    Biome::Taiga,
    Biome::SnowyPlains,
    Biome::SnowyTaiga,
    Biome::IceSpikes,
    Biome::Desert,
    Biome::Savanna,
    Biome::SavannaPlateau,
    Biome::Badlands,
    Biome::WoodedBadlands,
    Biome::ErodedBadlands,
    Biome::Jungle,
    Biome::SparseJungle,
    Biome::BambooJungle,
    Biome::Swamp,
    Biome::CherryGrove,
    Biome::Meadow,
    Biome::MushroomFields,
    Biome::WindsweptHills,
    Biome::WindsweptForest,
    Biome::WindsweptGravellyHills,
    Biome::Grove,
    Biome::SnowySlopes,
    Biome::FrozenPeaks,
    Biome::JaggedPeaks,
    Biome::StonyPeaks,
    Biome::DappledForest,
    Biome::DeepDark,
    Biome::DripstoneCaves,
    Biome::DeepFrozenOcean,
    Biome::LushCaves,
    Biome::MangroveSwamp,
    Biome::OldGrowthBirchForest,
    Biome::OldGrowthPineTaiga,
    Biome::OldGrowthSpruceTaiga,
    Biome::PaleGarden,
    Biome::SulfurCaves,
    Biome::WindsweptSavanna,
];

// ---------------------------------------------------------------------------
// Hashing and noise
// ---------------------------------------------------------------------------

fn mix(mut h: u32) -> u32 {
    h ^= h >> 15;
    h = h.wrapping_mul(0x85eb_ca6b);
    h ^= h >> 13;
    h = h.wrapping_mul(0xc2b2_ae35);
    h ^ (h >> 16)
}

fn hash2d(x: i32, z: i32, seed: i64) -> u32 {
    mix((x as u32)
        .wrapping_mul(0x27d4_eb2d)
        ^ (z as u32).wrapping_mul(0x1656_67b1)
        ^ (seed as u32).wrapping_mul(0x9e37_79b9))
}

fn hash3d(x: i32, y: i32, z: i32, seed: i64) -> u32 {
    mix((x as u32)
        .wrapping_mul(0x27d4_eb2d)
        ^ (y as u32).wrapping_mul(0x85eb_ca6b)
        ^ (z as u32).wrapping_mul(0x1656_67b1)
        ^ (seed as u32).wrapping_mul(0x9e37_79b9))
}

#[inline]
fn fade(t: f64) -> f64 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

fn smoothstep(edge0: f64, edge1: f64, x: f64) -> f64 {
    if (edge1 - edge0).abs() < f64::EPSILON {
        return if x < edge0 { 0.0 } else { 1.0 };
    }
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn lerp(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

const GRAD2: [(f64, f64); 8] = [
    (1.0, 0.0),
    (-1.0, 0.0),
    (0.0, 1.0),
    (0.0, -1.0),
    (0.707_106_78, 0.707_106_78),
    (-0.707_106_78, 0.707_106_78),
    (0.707_106_78, -0.707_106_78),
    (-0.707_106_78, -0.707_106_78),
];

const GRAD3: [[f64; 3]; 12] = [
    [1.0, 1.0, 0.0],
    [-1.0, 1.0, 0.0],
    [1.0, -1.0, 0.0],
    [-1.0, -1.0, 0.0],
    [1.0, 0.0, 1.0],
    [-1.0, 0.0, 1.0],
    [1.0, 0.0, -1.0],
    [-1.0, 0.0, -1.0],
    [0.0, 1.0, 1.0],
    [0.0, -1.0, 1.0],
    [0.0, 1.0, -1.0],
    [0.0, -1.0, -1.0],
];

/// 2D gradient (Perlin) noise, roughly in `-1..=1`.
fn perlin2(x: f64, z: f64, seed: i64) -> f64 {
    let xi = x.floor() as i32;
    let zi = z.floor() as i32;
    let fx = x - xi as f64;
    let fz = z - zi as f64;
    let u = fade(fx);
    let v = fade(fz);
    let corner = |dx: i32, dz: i32, ox: f64, oz: f64| -> f64 {
        let (gx, gz) = GRAD2[(hash2d(xi + dx, zi + dz, seed) & 7) as usize];
        gx * ox + gz * oz
    };
    let a = lerp(corner(0, 0, fx, fz), corner(1, 0, fx - 1.0, fz), u);
    let b = lerp(corner(0, 1, fx, fz - 1.0), corner(1, 1, fx - 1.0, fz - 1.0), u);
    lerp(a, b, v) * 1.4142
}

fn fbm2(x: f64, z: f64, seed: i64, octaves: u32) -> f64 {
    let mut amp = 1.0;
    let mut freq = 1.0;
    let mut sum = 0.0;
    let mut norm = 0.0;
    for octave in 0..octaves {
        sum += perlin2(x * freq, z * freq, seed.wrapping_add(7919u64.wrapping_mul(octave as u64 + 1) as i64)) * amp;
        norm += amp;
        amp *= 0.5;
        freq *= 2.0;
    }
    (sum / norm * 1.55).clamp(-1.0, 1.0)
}

/// 3D gradient (Perlin) noise, roughly in `-1..=1`.
fn perlin3(x: f64, y: f64, z: f64, seed: i64) -> f64 {
    let xi = x.floor() as i32;
    let yi = y.floor() as i32;
    let zi = z.floor() as i32;
    let fx = x - xi as f64;
    let fy = y - yi as f64;
    let fz = z - zi as f64;
    let u = fade(fx);
    let v = fade(fy);
    let w = fade(fz);
    let corner = |dx: i32, dy: i32, dz: i32| -> f64 {
        let g = GRAD3[(hash3d(xi + dx, yi + dy, zi + dz, seed) % 12) as usize];
        g[0] * (fx - dx as f64) + g[1] * (fy - dy as f64) + g[2] * (fz - dz as f64)
    };
    let x00 = lerp(corner(0, 0, 0), corner(1, 0, 0), u);
    let x10 = lerp(corner(0, 1, 0), corner(1, 1, 0), u);
    let x01 = lerp(corner(0, 0, 1), corner(1, 0, 1), u);
    let x11 = lerp(corner(0, 1, 1), corner(1, 1, 1), u);
    let y0 = lerp(x00, x10, v);
    let y1 = lerp(x01, x11, v);
    lerp(y0, y1, w) * 1.15
}

// ---------------------------------------------------------------------------
// Climate and terrain shape
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
struct Climate {
    continentalness: f64,
    erosion: f64,
    temperature: f64,
    humidity: f64,
    weirdness: f64,
    river_strength: f64,
}

#[derive(Clone, Copy)]
pub struct ColumnInfo {
    pub height: i32,
    pub biome: Biome,
    pub temperature: f64,
    pub ruggedness: f64,
}

fn climate(seed: i64, wx: i32, wz: i32) -> Climate {
    let x = wx as f64;
    let z = wz as f64;
    let continentalness = (fbm2(x / 1700.0, z / 1700.0, seed ^ 0x000c_0a51, 5) * 1.15 + 0.06).clamp(-1.0, 1.0);
    let erosion = (fbm2(x / 1150.0, z / 1150.0, seed ^ 0x00e0_5101, 4) * 1.25).clamp(-1.0, 1.0);
    let temperature = (fbm2(x / 2300.0, z / 2300.0, seed ^ 0x007e_3a7e, 4) * 1.4).clamp(-1.0, 1.0);
    let humidity = (fbm2(x / 1450.0, z / 1450.0, seed ^ 0x00b0_1d17, 4) * 1.3).clamp(-1.0, 1.0);
    let weirdness = (fbm2(x / 820.0, z / 820.0, seed ^ 0x00e1_2d6e, 4) * 1.35).clamp(-1.0, 1.0);
    let river_noise = perlin2(x / 950.0 + 31.7, z / 950.0 - 12.3, seed ^ 0x00a1_7e12);
    let river_strength = if continentalness > -0.10 && continentalness < 0.80 {
        1.0 - smoothstep(0.0, 0.040, river_noise.abs())
    } else {
        0.0
    };
    Climate { continentalness, erosion, temperature, humidity, weirdness, river_strength }
}

fn terrain_height_from(c: &Climate, seed: i64, wx: i32, wz: i32, rugged: f64) -> i32 {
    let x = wx as f64;
    let z = wz as f64;
    let cont = c.continentalness;
    let mut h: f64 = if cont < -0.20 {
        let deep = ((-0.20 - cont) / 0.55).clamp(0.0, 1.0);
        57.0 - deep * 25.0
    } else if cont < -0.10 {
        let f = ((-0.10 - cont) / 0.10).clamp(0.0, 1.0);
        64.0 - f * 7.0
    } else {
        let inland = ((cont + 0.10) / 0.50).clamp(0.0, 1.0);
        66.0 + inland * 6.0
    };
    if cont > -0.20 {
        let hills = fbm2(x / 230.0, z / 230.0, seed ^ 0x00a1_1155, 4);
        let hill_scale = if cont < -0.10 { 0.45 } else { 1.0 };
        h += hills * (3.5 + 7.0 * rugged) * hill_scale;
        if cont > -0.10 {
            let peaks = (1.0 - c.weirdness.abs()).powi(2);
            let mountain = smoothstep(0.58, 0.95, rugged);
            let inland_mask = smoothstep(-0.10, 0.12, cont);
            h += mountain * peaks * 70.0 * inland_mask;
            h += mountain * peaks * fbm2(x / 75.0, z / 75.0, seed ^ 0x00b1_d6e5, 3) * 11.0;
        }
    } else {
        h += fbm2(x / 150.0, z / 150.0, seed ^ 0x00f1_0001, 3) * 3.0;
    }
    if c.river_strength > 0.0 {
        h = lerp(h, 61.0, c.river_strength);
    }
    (h.round() as i32).clamp(12, 220)
}

fn select_biome(c: &Climate, height: i32, rugged: f64) -> Biome {
    use Biome::*;
    let t = c.temperature;
    let hum = c.humidity;
    let w = c.weirdness;
    let cont = c.continentalness;

    if c.river_strength > 0.35 && height <= 62 {
        return if t < -0.35 { FrozenRiver } else { River };
    }
    if height < SEA_LEVEL {
        let deep = cont < -0.42 || height < 42;
        if t < -0.45 {
            return FrozenOcean;
        }
        if t < -0.15 {
            return if deep { DeepColdOcean } else { ColdOcean };
        }
        if t > 0.62 {
            return WarmOcean;
        }
        if t > 0.32 {
            return if deep { DeepLukewarmOcean } else { LukewarmOcean };
        }
        return if deep { DeepOcean } else { Ocean };
    }
    // Shores.
    if cont < -0.10 || height <= 65 {
        if rugged > 0.78 && height > 68 {
            return StonyShore;
        }
        return if t < -0.35 { SnowyBeach } else { Beach };
    }
    // Mountains and highlands.
    let mountain_band = height > 98 || (rugged > 0.74 && height > 86);
    if mountain_band {
        if height > 132 {
            if t < -0.25 {
                return FrozenPeaks;
            }
            if rugged > 0.78 {
                return JaggedPeaks;
            }
            return StonyPeaks;
        }
        if height > 106 {
            if t < -0.40 {
                return FrozenPeaks;
            }
            if t < -0.10 {
                return SnowySlopes;
            }
            if t < 0.15 && hum > 0.0 {
                return Grove;
            }
            if rugged > 0.84 {
                return StonyPeaks;
            }
            return if hum > 0.10 { WindsweptForest } else { WindsweptHills };
        }
        if rugged > 0.74 {
            if hum < -0.28 {
                return WindsweptGravellyHills;
            }
            if hum > 0.20 {
                return WindsweptForest;
            }
            return WindsweptHills;
        }
        return if t > -0.25 && t < 0.25 { Meadow } else { WindsweptHills };
    }
    // Cold climates.
    if t < -0.35 {
        if hum < -0.38 {
            return if w > 0.62 { IceSpikes } else { SnowyPlains };
        }
        if hum > 0.12 {
            return SnowyTaiga;
        }
        return if w > 0.1 { SnowyTaiga } else { SnowyPlains };
    }
    // Hot climates.
    if t > 0.28 {
        if hum < -0.28 {
            if w > 0.48 {
                return if w > 0.76 {
                    ErodedBadlands
                } else if hum > -0.50 {
                    WoodedBadlands
                } else {
                    Badlands
                };
            }
            return Desert;
        }
        if hum < 0.12 {
            return if rugged > 0.55 && height > 82 { SavannaPlateau } else { Savanna };
        }
        if hum < 0.48 {
            if w < -0.52 {
                return BambooJungle;
            }
            if w > 0.48 {
                return SparseJungle;
            }
            return Jungle;
        }
        if height < 71 && rugged < 0.45 {
            return Swamp;
        }
        return Jungle;
    }
    // Temperate climates.
    if w < -0.78 && hum > 0.32 && cont > 0.25 {
        return MushroomFields;
    }
    if w > 0.62 && hum > 0.05 && t > -0.15 && rugged > 0.35 {
        return CherryGrove;
    }
    if hum < -0.32 {
        return if w > 0.5 { SunflowerPlains } else { Plains };
    }
    if hum < 0.04 {
        return if w < 0.08 { Plains } else { Forest };
    }
    if hum < 0.30 {
        if w < -0.28 {
            return BirchForest;
        }
        if w > 0.45 {
            return FlowerForest;
        }
        return Forest;
    }
    if w > 0.10 {
        return DarkForest;
    }
    if height < 71 && rugged < 0.42 {
        return Swamp;
    }
    Forest
}

pub fn column_info(seed: i64, wx: i32, wz: i32) -> ColumnInfo {
    let wg = vanilla::worldgen_for_seed(seed);
    let height = vanilla::chunk::base_column_top(&wg, wx, wz);
    let qx = wx.div_euclid(4);
    let qy = height.max(MIN_Y).div_euclid(4).clamp(-16, 79);
    let qz = wz.div_euclid(4);
    let target = wg.climate_target_scalar(qx, qy, qz);
    let name = vanilla::biome::find_biome(&target);
    let biome = Biome::from_name(name).unwrap_or(Biome::Plains);
    ColumnInfo {
        height,
        biome,
        temperature: target.temperature as f64 / 10000.0,
        ruggedness: (0.5 - target.erosion as f64 / 20000.0).clamp(0.0, 1.0),
    }
}

/// Height of the top terrain block at `(x, z)` for the default generator.
pub fn terrain_height(seed: i64, x: i32, z: i32) -> i32 {
    column_info(seed, x, z).height
}

/// Name of the biome at `(x, z)` (surface climate biome).
pub fn biome_name_at(seed: i64, x: i32, z: i32) -> &'static str {
    column_info(seed, x, z).biome.name()
}

/// True for temperate grassy biomes preferred for the world spawn point.
pub fn is_spawn_biome(biome: Biome) -> bool {
    use Biome::*;
    matches!(
        biome,
        Plains
            | SunflowerPlains
            | Forest
            | FlowerForest
            | BirchForest
            | DarkForest
            | Taiga
            | Meadow
            | Savanna
            | SavannaPlateau
            | Jungle
            | SparseJungle
            | CherryGrove
            | DappledForest
            | OldGrowthBirchForest
            | OldGrowthPineTaiga
            | OldGrowthSpruceTaiga
            | WindsweptSavanna
    )
}

/// Finds a grassy, dry spawn column near the origin using vanilla climate.
pub fn find_spawn_column(seed: i64, ids: &KnownIds) -> (i32, i32, i32) {
    let wg = vanilla::worldgen_for_seed(seed);
    let step = 64i32;
    for ring in 0..=32i32 {
        let mut ring_candidates: Vec<(i64, i32, i32)> = Vec::new();
        for gz in -ring..=ring {
            for gx in -ring..=ring {
                if ring > 0 && gx.abs() != ring && gz.abs() != ring {
                    continue;
                }
                let dx = gx * step;
                let dz = gz * step;
                let name = wg.biome_at_quart_scalar(dx.div_euclid(4), 16, dz.div_euclid(4));
                let Some(biome) = Biome::from_name(name) else { continue };
                if !is_spawn_biome(biome) {
                    continue;
                }
                ring_candidates.push((dx as i64 * dx as i64 + dz as i64 * dz as i64, dx, dz));
            }
        }
        ring_candidates.sort_by_key(|c| c.0);
        for (_, dx, dz) in ring_candidates.into_iter().take(24) {
            let col = column_info(seed, dx, dz);
            if col.height <= SEA_LEVEL || !is_spawn_biome(col.biome) {
                continue;
            }
            if surface_for(col.biome, col.temperature, seed, dx, dz) != Surface::Grass {
                continue;
            }
            let chunk = Chunk::new_terrain(dx.div_euclid(16), dz.div_euclid(16), ids, seed);
            let top = col.height;
            if chunk.get(dx, top, dz) == Some(ids.grass_block)
                && chunk.get(dx, top + 1, dz) == Some(ids.air)
                && chunk.get(dx, top + 2, dz) == Some(ids.air)
            {
                return (dx, top + 1, dz);
            }
        }
    }
    let col = column_info(seed, 0, 0);
    (0, (col.height + 2).clamp(65, MAX_Y - 2), 0)
}

/// Y where a falling block dropped from the sky lands on this column:
/// one block above the highest block that is not air, water, lava or a plant.
pub fn terrain_landing_y(seed: i64, x: i32, z: i32) -> i32 {
    let ids = KnownIds::load();
    let cx = x.div_euclid(16);
    let cz = z.div_euclid(16);
    let chunk = Chunk::new_terrain(cx, cz, &ids, seed);
    let mut y = chunk.top_y(x, z, &ids);
    while y >= MIN_Y {
        let Some(state) = chunk.get(x, y, z) else { break };
        if is_sand_passable(state) {
            y -= 1;
        } else {
            return y + 1;
        }
    }
    MIN_Y + 1
}

fn is_sand_passable(state: u32) -> bool {
    matches!(
        data::block_name(state),
        Some(
            "minecraft:air"
                | "minecraft:cave_air"
                | "minecraft:void_air"
                | "minecraft:water"
                | "minecraft:lava"
                | "minecraft:short_grass"
                | "minecraft:fern"
                | "minecraft:dead_bush"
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
                | "minecraft:red_mushroom"
                | "minecraft:brown_mushroom"
                | "minecraft:seagrass"
        )
    )
}

// ---------------------------------------------------------------------------
// Block palette
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
struct Blocks {
    air: u16,
    water: u16,
    lava: u16,
    ice: u16,
    stone: u16,
    deepslate: u16,
    bedrock: u16,
    dirt: u16,
    grass: u16,
    podzol: u16,
    mycelium: u16,
    sand: u16,
    red_sand: u16,
    sandstone: u16,
    gravel: u16,
    clay: u16,
    snow_block: u16,
    terracotta: [u16; 12],
    oak_log: u16,
    oak_leaves: u16,
    birch_log: u16,
    birch_leaves: u16,
    spruce_log: u16,
    spruce_leaves: u16,
    dark_oak_log: u16,
    dark_oak_leaves: u16,
    acacia_log: u16,
    acacia_leaves: u16,
    jungle_log: u16,
    jungle_leaves: u16,
    cherry_log: u16,
    cherry_leaves: u16,
    cactus: u16,
    dead_bush: u16,
    red_mushroom_block: u16,
    brown_mushroom_block: u16,
    mushroom_stem: u16,
    red_mushroom: u16,
    brown_mushroom: u16,
    short_grass: u16,
    fern: u16,
    seagrass: u16,
    flowers: [u16; 8],
}

impl Blocks {
    fn new(ids: &KnownIds) -> Blocks {
        let b = |name: &str| data::block_default(name).unwrap_or(ids.stone) as u16;
        Blocks {
            air: ids.air as u16,
            water: data::block_default("minecraft:water").unwrap_or(ids.air) as u16,
            lava: data::block_default("minecraft:lava").unwrap_or(ids.air) as u16,
            ice: b("minecraft:ice"),
            stone: ids.stone as u16,
            deepslate: b("minecraft:deepslate"),
            bedrock: ids.bedrock as u16,
            dirt: ids.dirt as u16,
            grass: ids.grass_block as u16,
            podzol: b("minecraft:podzol"),
            mycelium: b("minecraft:mycelium"),
            sand: b("minecraft:sand"),
            red_sand: b("minecraft:red_sand"),
            sandstone: b("minecraft:sandstone"),
            gravel: b("minecraft:gravel"),
            clay: b("minecraft:clay"),
            snow_block: b("minecraft:snow_block"),
            terracotta: [
                b("minecraft:terracotta"),
                b("minecraft:white_terracotta"),
                b("minecraft:orange_terracotta"),
                b("minecraft:light_gray_terracotta"),
                b("minecraft:yellow_terracotta"),
                b("minecraft:brown_terracotta"),
                b("minecraft:red_terracotta"),
                b("minecraft:terracotta"),
                b("minecraft:white_terracotta"),
                b("minecraft:pink_terracotta"),
                b("minecraft:light_gray_terracotta"),
                b("minecraft:orange_terracotta"),
            ],
            oak_log: b("minecraft:oak_log"),
            oak_leaves: b("minecraft:oak_leaves"),
            birch_log: b("minecraft:birch_log"),
            birch_leaves: b("minecraft:birch_leaves"),
            spruce_log: b("minecraft:spruce_log"),
            spruce_leaves: b("minecraft:spruce_leaves"),
            dark_oak_log: b("minecraft:dark_oak_log"),
            dark_oak_leaves: b("minecraft:dark_oak_leaves"),
            acacia_log: b("minecraft:acacia_log"),
            acacia_leaves: b("minecraft:acacia_leaves"),
            jungle_log: b("minecraft:jungle_log"),
            jungle_leaves: b("minecraft:jungle_leaves"),
            cherry_log: b("minecraft:cherry_log"),
            cherry_leaves: b("minecraft:cherry_leaves"),
            cactus: b("minecraft:cactus"),
            dead_bush: b("minecraft:dead_bush"),
            red_mushroom_block: b("minecraft:red_mushroom_block"),
            brown_mushroom_block: b("minecraft:brown_mushroom_block"),
            mushroom_stem: b("minecraft:mushroom_stem"),
            red_mushroom: b("minecraft:red_mushroom"),
            brown_mushroom: b("minecraft:brown_mushroom"),
            short_grass: b("minecraft:short_grass"),
            fern: b("minecraft:fern"),
            seagrass: b("minecraft:seagrass"),
            flowers: [
                b("minecraft:poppy"),
                b("minecraft:dandelion"),
                b("minecraft:oxeye_daisy"),
                b("minecraft:cornflower"),
                b("minecraft:allium"),
                b("minecraft:azure_bluet"),
                b("minecraft:lily_of_the_valley"),
                b("minecraft:blue_orchid"),
            ],
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Surface {
    Grass,
    Podzol,
    Mycelium,
    Sand,
    SnowSand,
    Badlands,
    Gravel,
    Clay,
    SnowDirt,
    SnowStone,
    Stone,
}

fn surface_for(biome: Biome, temp: f64, seed: i64, wx: i32, wz: i32) -> Surface {
    use Biome::*;
    match biome {
        Ocean | DeepOcean | ColdOcean | DeepColdOcean | LukewarmOcean | DeepLukewarmOcean | WarmOcean | FrozenOcean => {
            let roll = hash2d(wx, wz, seed ^ 0x5a4d) % 100;
            match biome {
                WarmOcean | LukewarmOcean | DeepLukewarmOcean => Surface::Sand,
                FrozenOcean | DeepColdOcean | ColdOcean => {
                    if roll < 22 {
                        Surface::Clay
                    } else {
                        Surface::Gravel
                    }
                }
                DeepOcean => {
                    if roll < 25 {
                        Surface::Clay
                    } else if roll < 65 {
                        Surface::Gravel
                    } else {
                        Surface::Sand
                    }
                }
                _ => {
                    if roll < 62 {
                        Surface::Sand
                    } else if roll < 82 {
                        Surface::Gravel
                    } else {
                        Surface::Clay
                    }
                }
            }
        }
        Beach => Surface::Sand,
        SnowyBeach => Surface::SnowSand,
        StonyShore => Surface::Gravel,
        River => Surface::Sand,
        FrozenRiver => Surface::Gravel,
        Desert => Surface::Sand,
        Badlands | ErodedBadlands => Surface::Badlands,
        WoodedBadlands => Surface::Badlands,
        WindsweptGravellyHills => Surface::Gravel,
        SnowyPlains | SnowyTaiga | IceSpikes => Surface::SnowDirt,
        Grove | SnowySlopes | FrozenPeaks | JaggedPeaks => Surface::SnowStone,
        StonyPeaks => Surface::Stone,
        MushroomFields => Surface::Mycelium,
        Taiga => {
            if hash2d(wx, wz, seed ^ 0x00b0_d20d) % 100 < 22 {
                Surface::Podzol
            } else {
                Surface::Grass
            }
        }
        _ => {
            if temp < -0.35 {
                Surface::SnowDirt
            } else {
                Surface::Grass
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Chunk generation
// ---------------------------------------------------------------------------

struct Gen {
    seed: i64,
    cx: i32,
    cz: i32,
    b: Blocks,
    blocks: Vec<u16>,
    columns: Vec<ColumnInfo>,
    biomes: Vec<u16>,
}

fn local_index(xx: i32, y: i32, zz: i32) -> Option<usize> {
    let section = Chunk::section_of(y)?;
    Some(section * SECTION_VOLUME + Chunk::within_index(xx, y, zz))
}

pub fn generate_chunk(cx: i32, cz: i32, ids: &KnownIds, seed: i64) -> Chunk {
    let mut gen = Gen {
        seed,
        cx,
        cz,
        b: Blocks::new(ids),
        blocks: vec![ids.air as u16; SECTIONS * SECTION_VOLUME],
        columns: vec![
            ColumnInfo { height: 64, biome: Biome::Plains, temperature: 0.0, ruggedness: 0.5 };
            256
        ],
        biomes: vec![data::biome_id("minecraft:plains").unwrap_or(41) as u16; SECTIONS * 64],
    };
    gen.build_columns();
    gen.fill_biomes();
    gen.carve_caves();
    gen.place_ores();
    gen.place_features();
    Chunk {
        x: cx,
        z: cz,
        blocks: gen.blocks,
        biomes: gen.biomes,
        light: None,
        entities: Vec::new(),
        had_entities: false,
        block_entities: Vec::new(),
        had_block_entities: false,
        dirty: false,
        original: None,
    }
}

impl Gen {
    fn set(&mut self, xx: i32, y: i32, zz: i32, state: u16) -> bool {
        if !(0..16).contains(&xx) || !(0..16).contains(&zz) {
            return false;
        }
        let Some(idx) = local_index(xx, y, zz) else { return false };
        if self.blocks[idx] == state {
            return false;
        }
        self.blocks[idx] = state;
        true
    }

    fn get(&self, xx: i32, y: i32, zz: i32) -> u16 {
        if !(0..16).contains(&xx) || !(0..16).contains(&zz) {
            return self.b.air;
        }
        local_index(xx, y, zz).map(|idx| self.blocks[idx]).unwrap_or(self.b.air)
    }

    fn col(&self, xx: i32, zz: i32) -> ColumnInfo {
        self.columns[(zz.clamp(0, 15) * 16 + xx.clamp(0, 15)) as usize]
    }

    fn base_stone(&self, y: i32) -> u16 {
        if y <= 0 {
            self.b.deepslate
        } else {
            self.b.stone
        }
    }

    fn build_columns(&mut self) {
        let mut cols = Vec::with_capacity(256);
        for zz in 0..16i32 {
            for xx in 0..16i32 {
                let wx = self.cx * 16 + xx;
                let wz = self.cz * 16 + zz;
                cols.push(column_info(self.seed, wx, wz));
            }
        }
        self.columns = cols;
        for zz in 0..16i32 {
            for xx in 0..16i32 {
                let col = self.columns[(zz * 16 + xx) as usize];
                let wx = self.cx * 16 + xx;
                let wz = self.cz * 16 + zz;
                self.fill_column(xx, zz, wx, wz, col);
            }
        }
    }

    fn fill_column(&mut self, xx: i32, zz: i32, wx: i32, wz: i32, col: ColumnInfo) {
        let h = col.height;
        let surface = surface_for(col.biome, col.temperature, self.seed, wx, wz);
        // Bedrock: always at -64, random extra layers just above.
        self.set(xx, MIN_Y, zz, self.b.bedrock);
        for y in (MIN_Y + 1)..=(MIN_Y + 4) {
            let odds = 1u32 << (y - MIN_Y);
            if hash3d(wx, y, wz, self.seed ^ 0x00bed_0c4) % odds == 0 {
                self.set(xx, y, zz, self.b.bedrock);
            }
        }
        let band_offset = (hash2d(wx >> 3, wz >> 3, self.seed ^ 0x00ba_d5) % 5) as i32;
        for y in (MIN_Y + 1)..=h {
            let depth = h - y;
            let state = match surface {
                Surface::Grass => {
                    if depth == 0 {
                        self.b.grass
                    } else if depth <= 3 {
                        self.b.dirt
                    } else {
                        self.base_stone(y)
                    }
                }
                Surface::Podzol => {
                    if depth == 0 {
                        self.b.podzol
                    } else if depth <= 3 {
                        self.b.dirt
                    } else {
                        self.base_stone(y)
                    }
                }
                Surface::Mycelium => {
                    if depth == 0 {
                        self.b.mycelium
                    } else if depth <= 3 {
                        self.b.dirt
                    } else {
                        self.base_stone(y)
                    }
                }
                Surface::Sand => {
                    if depth <= 2 {
                        self.b.sand
                    } else if depth <= 5 {
                        self.b.sandstone
                    } else {
                        self.base_stone(y)
                    }
                }
                Surface::SnowSand => {
                    if depth == 0 {
                        self.b.snow_block
                    } else if depth <= 2 {
                        self.b.sand
                    } else if depth <= 4 {
                        self.b.sandstone
                    } else {
                        self.base_stone(y)
                    }
                }
                Surface::Badlands => {
                    if depth <= 1 {
                        self.b.red_sand
                    } else if depth <= 20 {
                        let band = (y.div_euclid(3) + band_offset).rem_euclid(self.b.terracotta.len() as i32) as usize;
                        self.b.terracotta[band]
                    } else {
                        self.base_stone(y)
                    }
                }
                Surface::Gravel => {
                    if depth <= 2 {
                        self.b.gravel
                    } else {
                        self.base_stone(y)
                    }
                }
                Surface::Clay => {
                    if depth <= 2 {
                        self.b.clay
                    } else {
                        self.base_stone(y)
                    }
                }
                Surface::SnowDirt => {
                    if depth == 0 {
                        self.b.snow_block
                    } else if depth <= 3 {
                        self.b.dirt
                    } else {
                        self.base_stone(y)
                    }
                }
                Surface::SnowStone => {
                    if depth == 0 {
                        self.b.snow_block
                    } else {
                        self.base_stone(y)
                    }
                }
                Surface::Stone => {
                    if depth <= 1 {
                        self.b.stone
                    } else {
                        self.base_stone(y)
                    }
                }
            };
            self.set(xx, y, zz, state);
        }
        if h < SEA_LEVEL {
            for y in (h + 1)..=SEA_LEVEL {
                self.set(xx, y, zz, self.b.water);
            }
            if matches!(col.biome, Biome::FrozenOcean | Biome::FrozenRiver) {
                self.set(xx, SEA_LEVEL, zz, self.b.ice);
            }
        }
    }

    /// Stores the biome of each 4×4 column in every 4×4×4 section cell.
    fn fill_biomes(&mut self) {
        for section in 0..SECTIONS {
            for y4 in 0..4i32 {
                for z4 in 0..4i32 {
                    for x4 in 0..4i32 {
                        let xx = x4 * 4 + 2;
                        let zz = z4 * 4 + 2;
                        let biome = self.columns[(zz * 16 + xx) as usize].biome.id();
                        let idx = section * 64 + (y4 * 16 + z4 * 4 + x4) as usize;
                        self.biomes[idx] = biome;
                    }
                }
            }
        }
    }

    fn cave_sample(&self, wx: i32, y: i32, wz: i32) -> [f64; 3] {
        let x = wx as f64;
        let yy = y as f64;
        let z = wz as f64;
        let cheese = perlin3(x / 78.0, yy / 42.0, z / 78.0, self.seed ^ 0x00ca_7e11) * 1.5;
        let a = perlin3(x / 42.0 + 13.0, yy / 28.0, z / 42.0 - 7.0, self.seed ^ 0x00a1_7a11);
        let b = perlin3(x / 42.0 - 5.0, yy / 28.0 + 9.0, z / 42.0 + 11.0, self.seed ^ 0x00b2_7b22);
        [cheese, a, b]
    }

    fn carve_caves(&mut self) {
        // 5×5 grid of 4-block cells horizontally and 8-block cells vertically.
        let n = 5usize;
        let grid = |ix: usize, iz: usize, iy: usize| -> [f64; 3] {
            let wx = self.cx * 16 + ix as i32 * 4;
            let wz = self.cz * 16 + iz as i32 * 4;
            let y = CAVE_Y0 + iy as i32 * CAVE_STEP_Y;
            self.cave_sample(wx, y, wz)
        };
        let mut values: Vec<[f64; 3]> = Vec::with_capacity(n * n * CAVE_Y_LEVELS);
        for iz in 0..n {
            for ix in 0..n {
                for iy in 0..CAVE_Y_LEVELS {
                    values.push(grid(ix, iz, iy));
                }
            }
        }
        let at = |ix: usize, iz: usize, iy: usize| values[(iz * n + ix) * CAVE_Y_LEVELS + iy];

        for zz in 0..16i32 {
            for xx in 0..16i32 {
                let col = self.col(xx, zz);
                let top = (col.height - 5).min(CAVE_MAX_Y);
                let wet_column = col.height < SEA_LEVEL;
                let ix = (xx >> 2) as usize;
                let iz = (zz >> 2) as usize;
                let fx = (xx & 3) as f64 / 4.0;
                let fz = (zz & 3) as f64 / 4.0;
                for y in ((MIN_Y + 4)..=top).rev() {
                    let Some(idx) = local_index(xx, y, zz) else { continue };
                    let state = self.blocks[idx];
                    if state != self.b.stone && state != self.b.deepslate {
                        continue;
                    }
                    let gy = (y - CAVE_Y0) as f64 / CAVE_STEP_Y as f64;
                    let iy = gy.floor() as usize;
                    if iy + 1 >= CAVE_Y_LEVELS {
                        continue;
                    }
                    let fy = gy - iy as f64;
                    let mut c = [0.0f64; 3];
                    for (k, slot) in c.iter_mut().enumerate() {
                        let x00 = lerp(at(ix, iz, iy)[k], at(ix + 1, iz, iy)[k], fx);
                        let x10 = lerp(at(ix, iz + 1, iy)[k], at(ix + 1, iz + 1, iy)[k], fx);
                        let x01 = lerp(at(ix, iz, iy + 1)[k], at(ix + 1, iz, iy + 1)[k], fx);
                        let x11 = lerp(at(ix, iz + 1, iy + 1)[k], at(ix + 1, iz + 1, iy + 1)[k], fx);
                        let y0 = lerp(x00, x10, fz);
                        let y1 = lerp(x01, x11, fz);
                        *slot = lerp(y0, y1, fy);
                    }
                    let cheese = c[0] > 0.46;
                    let tunnel = c[1] * c[1] + c[2] * c[2] < 0.0075;
                    if !cheese && !tunnel {
                        continue;
                    }
                    let fill = if y <= -54 {
                        self.b.lava
                    } else if wet_column {
                        self.b.water
                    } else {
                        self.b.air
                    };
                    self.blocks[idx] = fill;
                }
            }
        }
    }

    fn place_ores(&mut self) {
        struct Ore {
            name: &'static str,
            deep: &'static str,
            veins: u32,
            size: u32,
            min_y: i32,
            max_y: i32,
            peak: i32,
            salt: i64,
            mountains_only: bool,
        }
        const ORES: &[Ore] = &[
            Ore { name: "minecraft:coal_ore", deep: "minecraft:deepslate_coal_ore", veins: 20, size: 12, min_y: 0, max_y: 192, peak: 96, salt: 0x0c0a_1001, mountains_only: false },
            Ore { name: "minecraft:iron_ore", deep: "minecraft:deepslate_iron_ore", veins: 10, size: 7, min_y: -24, max_y: 56, peak: 16, salt: 0x0c0a_1002, mountains_only: false },
            Ore { name: "minecraft:iron_ore", deep: "minecraft:deepslate_iron_ore", veins: 8, size: 3, min_y: -60, max_y: 64, peak: 20, salt: 0x0c0a_1003, mountains_only: false },
            Ore { name: "minecraft:copper_ore", deep: "minecraft:deepslate_copper_ore", veins: 12, size: 8, min_y: -16, max_y: 112, peak: 48, salt: 0x0c0a_1004, mountains_only: false },
            Ore { name: "minecraft:gold_ore", deep: "minecraft:deepslate_gold_ore", veins: 4, size: 8, min_y: -60, max_y: 32, peak: -16, salt: 0x0c0a_1005, mountains_only: false },
            Ore { name: "minecraft:redstone_ore", deep: "minecraft:deepslate_redstone_ore", veins: 8, size: 7, min_y: -60, max_y: 15, peak: -50, salt: 0x0c0a_1006, mountains_only: false },
            Ore { name: "minecraft:lapis_ore", deep: "minecraft:deepslate_lapis_ore", veins: 2, size: 6, min_y: -60, max_y: 64, peak: 0, salt: 0x0c0a_1007, mountains_only: false },
            Ore { name: "minecraft:diamond_ore", deep: "minecraft:deepslate_diamond_ore", veins: 6, size: 5, min_y: -60, max_y: 16, peak: -50, salt: 0x0c0a_1008, mountains_only: false },
            Ore { name: "minecraft:emerald_ore", deep: "minecraft:deepslate_emerald_ore", veins: 5, size: 2, min_y: -16, max_y: 200, peak: 80, salt: 0x0c0a_1009, mountains_only: true },
        ];
        // A few stone-variant blobs for vanilla-like underground variety.
        const BLOBS: &[(&str, u32, u32, i32, i32, i64)] = &[
            ("minecraft:andesite", 2, 12, 0, 80, 0x0a0d_0001),
            ("minecraft:diorite", 2, 12, 0, 80, 0x0d10_0002),
            ("minecraft:granite", 2, 12, 0, 80, 0x0a0e_0003),
            ("minecraft:tuff", 3, 12, -60, -4, 0x0f0f_0004),
            ("minecraft:dirt", 2, 10, 0, 110, 0x0d12_0005),
            ("minecraft:gravel", 2, 10, 0, 110, 0x0a0e_0006),
        ];
        let mountain_share = self.columns.iter().filter(|c| c.biome.is_mountain()).count() >= 64;

        for (spec_index, ore) in ORES.iter().enumerate() {
            if ore.mountains_only && !mountain_share {
                continue;
            }
            let ore_id = data::block_default(ore.name).unwrap_or(self.b.stone as u32) as u16;
            let deep_id = data::block_default(ore.deep).unwrap_or(ore_id as u32) as u16;
            for v in 0..ore.veins {
                let r0 = hash3d(self.cx, v as i32 * 31 + spec_index as i32 * 7, self.cz, self.seed ^ ore.salt);
                let r1 = hash3d(self.cx * 3 + 11, v as i32 * 17 + spec_index as i32, self.cz * 5 - 3, self.seed ^ ore.salt.rotate_left(7));
                let r2 = hash3d(self.cx - 5, v as i32, self.cz + 9, self.seed ^ ore.salt.rotate_left(13));
                let lx = (r0 & 15) as i32;
                let lz = ((r0 >> 4) & 15) as i32;
                let h = self.col(lx, lz).height;
                let hi = ore.max_y.min(h - 4);
                if hi < ore.min_y {
                    continue;
                }
                let u = (r1 as f64 / u32::MAX as f64).clamp(0.0, 1.0);
                let y = triangular(ore.min_y as f64, hi as f64, ore.peak.clamp(ore.min_y, hi) as f64, u).round() as i32;
                let mut px = lx;
                let mut py = y;
                let mut pz = lz;
                let steps = ore.size + (r2 % 3);
                for step in 0..steps {
                    if (0..16).contains(&px) && (0..16).contains(&pz) {
                        if let Some(idx) = local_index(px, py, pz) {
                            let current = self.blocks[idx];
                            if current == self.b.stone {
                                self.blocks[idx] = ore_id;
                            } else if current == self.b.deepslate {
                                self.blocks[idx] = deep_id;
                            }
                        }
                    }
                    let r = hash3d(
                        self.cx.wrapping_mul(3) + v as i32 * 13 + step as i32 * 5,
                        spec_index as i32 * 3 + step as i32,
                        self.cz.wrapping_sub(7) + step as i32 * 3,
                        self.seed ^ ore.salt ^ (step as i64 + 1),
                    );
                    match r % 6 {
                        0 => px += 1,
                        1 => px -= 1,
                        2 => pz += 1,
                        3 => pz -= 1,
                        4 => py += 1,
                        _ => py -= 1,
                    }
                    if py < MIN_Y + 2 || py > MAX_Y - 2 {
                        break;
                    }
                }
            }
        }
        for (bi, &(name, veins, size, min_y, max_y, salt)) in BLOBS.iter().enumerate() {
            let block_id = data::block_default(name).unwrap_or(self.b.stone as u32) as u16;
            for v in 0..veins {
                let r0 = hash3d(self.cx + bi as i32 * 3, v as i32 * 19, self.cz - bi as i32, self.seed ^ salt);
                let r1 = hash3d(self.cx * 7, v as i32 * 5 + bi as i32, self.cz * 3 + 1, self.seed ^ salt.rotate_left(9));
                let mut px = (r0 & 15) as i32;
                let mut pz = ((r0 >> 4) & 15) as i32;
                let h = self.col(px, pz).height;
                let hi = max_y.min(h - 5);
                if hi < min_y {
                    continue;
                }
                let mut py = min_y + ((r1 as i64 % (hi - min_y + 1) as i64) as i32);
                for _ in 0..size {
                    if (0..16).contains(&px) && (0..16).contains(&pz) {
                        if let Some(idx) = local_index(px, py, pz) {
                            let current = self.blocks[idx];
                            if current == self.b.stone || (current == self.b.deepslate && name == "minecraft:tuff") {
                                self.blocks[idx] = block_id;
                            }
                        }
                    }
                    let r = hash3d(px + v as i32, py + bi as i32, pz + v as i32, self.seed ^ salt ^ 0x55);
                    match r % 6 {
                        0 => px += 1,
                        1 => px -= 1,
                        2 => pz += 1,
                        3 => pz -= 1,
                        4 => py += 1,
                        _ => py -= 1,
                    }
                    if py < MIN_Y + 2 || py > MAX_Y - 2 {
                        break;
                    }
                }
            }
        }
    }

    fn place_features(&mut self) {
        let mut trunks: Vec<(i32, i32, i32)> = Vec::new();
        for zz in 3..=12i32 {
            for xx in 3..=12i32 {
                let wx = self.cx * 16 + xx;
                let wz = self.cz * 16 + zz;
                let col = self.col(xx, zz);
                let Some((kind, permille, clearance, chance_extra)) = tree_chance(col.biome) else { continue };
                let roll = hash2d(wx, wz, self.seed ^ 0x7ee5) % 1000;
                if roll >= permille as u32 {
                    continue;
                }
                if trunks.iter().any(|&(tx, tz, r)| (tx - xx).abs() <= r && (tz - zz).abs() <= r) {
                    continue;
                }
                let ground = self.get(xx, col.height, zz);
                if !tree_ground_ok(kind, ground, &self.b) {
                    continue;
                }
                let pick = hash2d(wx * 3 + 1, wz * 5 - 2, self.seed ^ 0xee5) % 100;
                self.place_tree(kind, xx, zz, col.height + 1, pick, chance_extra, roll);
                trunks.push((xx, zz, clearance));
            }
        }
        self.place_ground_cover();
    }

    fn leaf(&mut self, xx: i32, y: i32, zz: i32, leaves: u16) {
        if self.get(xx, y, zz) == self.b.air {
            self.set(xx, y, zz, leaves);
        }
    }

    fn place_tree(&mut self, kind: TreeKind, xx: i32, zz: i32, base: i32, pick: u32, extra: u32, roll: u32) {
        let b = self.b;
        match kind {
            TreeKind::Oak | TreeKind::Birch | TreeKind::SwampOak => {
                let birch = kind == TreeKind::Birch || (kind == TreeKind::Oak && pick < extra && extra > 0);
                let (log, leaves) = if birch { (b.birch_log, b.birch_leaves) } else { (b.oak_log, b.oak_leaves) };
                let trunk = if kind == TreeKind::SwampOak { 4 + (roll % 2) as i32 } else { 4 + (pick % 3) as i32 };
                let top = base + trunk - 1;
                if top + 2 > MAX_Y {
                    return;
                }
                for y in base..=top {
                    self.set(xx, y, zz, log);
                }
                let _ = extra;
                for dy in -2..=1i32 {
                    let radius: i32 = if dy >= 0 { 1 } else { 2 };
                    for dz in -radius..=radius {
                        for dx in -radius..=radius {
                            if dx == 0 && dz == 0 && dy <= 0 {
                                continue;
                            }
                            if dx.abs() == radius && dz.abs() == radius {
                                if dy == 1 || ((pick as i32 + dx * 7 + dz * 13) & 3) == 0 {
                                    continue;
                                }
                            }
                            self.leaf(xx + dx, top + dy, zz + dz, leaves);
                        }
                    }
                }
                self.leaf(xx, top + 1, zz, leaves);
            }
            TreeKind::Spruce => {
                let trunk = 6 + (pick % 4) as i32;
                let top = base + trunk - 1;
                if top + 2 > MAX_Y {
                    return;
                }
                for y in base..=top {
                    self.set(xx, y, zz, b.spruce_log);
                }
                for k in 0..=5i32 {
                    let y = top + 1 - k;
                    let radius: i32 = match k {
                        0 => 0,
                        1 | 2 => 1,
                        3 | 4 => 2,
                        _ => 1,
                    };
                    if k == 0 {
                        self.leaf(xx, y, zz, b.spruce_leaves);
                        continue;
                    }
                    for dz in -radius..=radius {
                        for dx in -radius..=radius {
                            if dx == 0 && dz == 0 && y <= top {
                                continue;
                            }
                            if dx.abs() == radius && dz.abs() == radius && (k >= 3 || (pick as i32 + dx + dz) & 1 == 0) {
                                continue;
                            }
                            self.leaf(xx + dx, y, zz + dz, b.spruce_leaves);
                        }
                    }
                }
            }
            TreeKind::DarkOak => {
                let trunk = 6 + (pick % 3) as i32;
                let top = base + trunk - 1;
                if top + 3 > MAX_Y {
                    return;
                }
                for y in base..=top {
                    self.set(xx, y, zz, b.dark_oak_log);
                }
                for dy in -2..=1i32 {
                    let radius: i32 = if dy == 1 { 2 } else { 3 };
                    for dz in -radius..=radius {
                        for dx in -radius..=radius {
                            if dx == 0 && dz == 0 && dy <= 0 {
                                continue;
                            }
                            if dx.abs() == radius && dz.abs() == radius {
                                if dy == 1 || ((pick as i32 + dx * 5 + dz * 11) & 1) == 0 {
                                    continue;
                                }
                            }
                            self.leaf(xx + dx, top + dy, zz + dz, b.dark_oak_leaves);
                        }
                    }
                }
                self.leaf(xx, top + 1, zz, b.dark_oak_leaves);
            }
            TreeKind::Acacia => {
                let trunk = 4 + (pick % 2) as i32;
                let top = base + trunk - 1;
                if top + 3 > MAX_Y {
                    return;
                }
                for y in base..=top {
                    self.set(xx, y, zz, b.acacia_log);
                }
                for dz in -3i32..=3 {
                    for dx in -3i32..=3 {
                        if dx.abs() == 3 && dz.abs() == 3 {
                            continue;
                        }
                        self.leaf(xx + dx, top + 1, zz + dz, b.acacia_leaves);
                    }
                }
                for dz in -2i32..=2 {
                    for dx in -2i32..=2 {
                        if dx.abs() == 2 && dz.abs() == 2 {
                            continue;
                        }
                        self.leaf(xx + dx, top + 2, zz + dz, b.acacia_leaves);
                    }
                }
            }
            TreeKind::Jungle => {
                let trunk = 7 + (pick % 5) as i32;
                let top = base + trunk - 1;
                if top + 2 > MAX_Y {
                    return;
                }
                for y in base..=top {
                    self.set(xx, y, zz, b.jungle_log);
                }
                for dy in -1..=1i32 {
                    let radius: i32 = if dy == 0 { 3 } else { 2 };
                    for dz in -radius..=radius {
                        for dx in -radius..=radius {
                            if dx == 0 && dz == 0 && dy <= 0 {
                                continue;
                            }
                            if dx.abs() == radius && dz.abs() == radius {
                                if dy == 1 || ((pick as i32 + dx * 3 + dz * 7) & 1) == 0 {
                                    continue;
                                }
                            }
                            self.leaf(xx + dx, top + dy, zz + dz, b.jungle_leaves);
                        }
                    }
                }
            }
            TreeKind::Cherry => {
                let trunk = 4 + (pick % 3) as i32;
                let top = base + trunk - 1;
                if top + 2 > MAX_Y {
                    return;
                }
                for y in base..=top {
                    self.set(xx, y, zz, b.cherry_log);
                }
                for dy in -1..=1i32 {
                    let radius: i32 = 2;
                    for dz in -radius..=radius {
                        for dx in -radius..=radius {
                            if dx == 0 && dz == 0 && dy <= 0 {
                                continue;
                            }
                            if dx.abs() == radius && dz.abs() == radius && (dy == 1 || ((pick as i32 + dx + dz) & 1) == 0) {
                                continue;
                            }
                            self.leaf(xx + dx, top + dy, zz + dz, b.cherry_leaves);
                        }
                    }
                }
                self.leaf(xx, top + 1, zz, b.cherry_leaves);
            }
            TreeKind::Cactus => {
                let height = 1 + (roll % 3) as i32;
                if base + height > MAX_Y {
                    return;
                }
                for y in base..base + height {
                    self.set(xx, y, zz, b.cactus);
                }
            }
            TreeKind::RedMushroom | TreeKind::BrownMushroom => {
                let red = kind == TreeKind::RedMushroom;
                let cap = if red { b.red_mushroom_block } else { b.brown_mushroom_block };
                let stem = 4 + (pick % 3) as i32;
                let top = base + stem - 1;
                if top + 3 > MAX_Y {
                    return;
                }
                for y in base..=top {
                    self.set(xx, y, zz, b.mushroom_stem);
                }
                if red {
                    for dy in 0..=2i32 {
                        let radius: i32 = if dy == 2 { 1 } else { 2 };
                        for dz in -radius..=radius {
                            for dx in -radius..=radius {
                                if dx == 0 && dz == 0 && dy < 2 {
                                    continue;
                                }
                                if dx.abs() == radius && dz.abs() == radius {
                                    continue;
                                }
                                self.leaf(xx + dx, top + dy, zz + dz, cap);
                            }
                        }
                    }
                } else {
                    for dz in -2i32..=2 {
                        for dx in -2i32..=2 {
                            if dx.abs() == 2 && dz.abs() == 2 {
                                continue;
                            }
                            self.leaf(xx + dx, top + 1, zz + dz, cap);
                        }
                    }
                    for dz in -1i32..=1 {
                        for dx in -1i32..=1 {
                            self.leaf(xx + dx, top + 2, zz + dz, cap);
                        }
                    }
                }
            }
        }
    }

    fn place_ground_cover(&mut self) {
        for zz in 0..16i32 {
            for xx in 0..16i32 {
                let col = self.col(xx, zz);
                let wx = self.cx * 16 + xx;
                let wz = self.cz * 16 + zz;
                let h = col.height;
                if h + 1 > MAX_Y {
                    continue;
                }
                if self.get(xx, h + 1, zz) != self.b.air {
                    continue;
                }
                let top = self.get(xx, h, zz);
                let roll = hash2d(wx * 7 + 3, wz * 11 - 5, self.seed ^ 0x9eef) % 1000;
                // Seagrass on ocean and river floors.
                if h < SEA_LEVEL && self.get(xx, h + 1, zz) == self.b.air {
                    if matches!(col.biome, Biome::Ocean | Biome::DeepOcean | Biome::ColdOcean | Biome::DeepColdOcean | Biome::LukewarmOcean | Biome::DeepLukewarmOcean | Biome::WarmOcean | Biome::River)
                        && (top == self.b.sand || top == self.b.gravel || top == self.b.clay)
                        && roll < 70
                    {
                        self.set(xx, h + 1, zz, self.b.seagrass);
                    }
                    continue;
                }
                let Some(plant) = self.cover_for(col.biome, top, roll) else { continue };
                self.set(xx, h + 1, zz, plant);
            }
        }
    }

    fn cover_for(&self, biome: Biome, top: u16, roll: u32) -> Option<u16> {
        let b = &self.b;
        let grass_like = top == b.grass || top == b.podzol || top == b.mycelium;
        let sandy = top == b.sand || top == b.red_sand;
        let f = &b.flowers;
        use Biome::*;
        match biome {
            Plains => self.pick_cover(grass_like, roll, 320, &[f[0], f[1], f[2], f[3]]),
            SunflowerPlains => self.pick_cover(grass_like, roll, 340, &[f[1], f[0], f[2]]),
            Meadow => self.pick_cover(grass_like, roll, 160, &[f[4], f[5], f[2], f[3], f[0], f[1], f[6]]),
            Forest | FlowerForest => {
                let flower_share = if biome == FlowerForest { 160 } else { 30 };
                if !grass_like {
                    return None;
                }
                if roll < flower_share {
                    let kinds: &[u16] = &[f[0], f[1], f[2], f[3], f[4], f[5], f[6]];
                    return Some(kinds[(roll as usize / 47) % kinds.len()]);
                }
                if roll < flower_share + 220 {
                    return Some(b.short_grass);
                }
                None
            }
            BirchForest | DarkForest | CherryGrove => {
                if !grass_like {
                    return None;
                }
                if biome == DarkForest && roll < 8 {
                    return Some(if roll & 1 == 0 { b.red_mushroom } else { b.brown_mushroom });
                }
                if roll < 180 {
                    return Some(b.short_grass);
                }
                if biome == CherryGrove && roll < 230 {
                    return Some(f[7 - 3]);
                }
                if roll < 215 && biome != DarkForest {
                    return Some(f[(roll as usize / 29) % 6]);
                }
                None
            }
            Taiga => {
                if !grass_like {
                    return None;
                }
                if roll < 110 {
                    return Some(b.short_grass);
                }
                if roll < 200 {
                    return Some(b.fern);
                }
                if roll >= 200 && roll < 206 {
                    return Some(if roll & 1 == 0 { b.red_mushroom } else { b.brown_mushroom });
                }
                None
            }
            SnowyPlains | SnowyTaiga | IceSpikes | Grove => {
                if biome == SnowyTaiga && top == b.snow_block && roll < 60 {
                    return Some(b.fern);
                }
                None
            }
            Desert | Badlands | ErodedBadlands | WoodedBadlands => {
                if sandy && roll < 10 {
                    return Some(b.dead_bush);
                }
                None
            }
            Savanna | SavannaPlateau => self.pick_cover(grass_like, roll, 260, &[f[1]]),
            Jungle | SparseJungle | BambooJungle => {
                if !grass_like {
                    return None;
                }
                if roll < 300 {
                    return Some(b.short_grass);
                }
                if roll < 390 {
                    return Some(b.fern);
                }
                if roll < 400 {
                    return Some(f[7]);
                }
                None
            }
            Swamp => {
                if !grass_like {
                    return None;
                }
                if roll < 180 {
                    return Some(b.short_grass);
                }
                if roll < 192 {
                    return Some(if roll & 1 == 0 { b.red_mushroom } else { b.brown_mushroom });
                }
                if roll < 205 {
                    return Some(f[7]);
                }
                None
            }
            MushroomFields => {
                if roll < 14 {
                    return Some(if roll & 1 == 0 { b.red_mushroom } else { b.brown_mushroom });
                }
                None
            }
            WindsweptHills | WindsweptForest | WindsweptGravellyHills | StonyPeaks | SnowySlopes | FrozenPeaks | JaggedPeaks => {
                if grass_like && roll < 90 {
                    return Some(b.short_grass);
                }
                None
            }
            _ => None,
        }
    }

    fn pick_cover(&self, allowed: bool, roll: u32, grass_limit: u32, flowers: &[u16]) -> Option<u16> {
        if !allowed {
            return None;
        }
        if roll < grass_limit {
            return Some(self.b.short_grass);
        }
        if roll >= grass_limit && roll < grass_limit + 45 && !flowers.is_empty() {
            let idx = (roll as usize - grass_limit as usize) % flowers.len();
            return Some(flowers[idx]);
        }
        None
    }
}

fn triangular(min: f64, max: f64, mode: f64, u: f64) -> f64 {
    if max <= min {
        return min;
    }
    let mode = mode.clamp(min, max);
    let c = (mode - min) / (max - min);
    if u < c {
        min + ((max - min) * (mode - min) * u).sqrt()
    } else {
        max - ((max - min) * (max - mode) * (1.0 - u)).sqrt()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TreeKind {
    Oak,
    Birch,
    Spruce,
    DarkOak,
    Acacia,
    Jungle,
    Cherry,
    Cactus,
    RedMushroom,
    BrownMushroom,
    SwampOak,
}

/// Returns `(kind, chance per 1000, extra clearance, mixed-birch chance)`
/// for a biome. Trees only consider columns 3..=12 of each chunk.
fn tree_chance(biome: Biome) -> Option<(TreeKind, u32, i32, u32)> {
    use Biome::*;
    Some(match biome {
        Plains => (TreeKind::Oak, 8, 2, 0),
        SunflowerPlains => (TreeKind::Oak, 4, 2, 0),
        Forest => (TreeKind::Oak, 72, 2, 25),
        FlowerForest => (TreeKind::Oak, 44, 2, 35),
        BirchForest => (TreeKind::Birch, 62, 2, 0),
        DarkForest => (TreeKind::DarkOak, 56, 3, 0),
        Taiga => (TreeKind::Spruce, 52, 2, 0),
        SnowyTaiga => (TreeKind::Spruce, 34, 2, 0),
        SnowyPlains | Grove => (TreeKind::Spruce, 5, 2, 0),
        Desert | Badlands | ErodedBadlands => (TreeKind::Cactus, 7, 1, 0),
        WoodedBadlands => (TreeKind::Oak, 8, 2, 0),
        Savanna | SavannaPlateau => (TreeKind::Acacia, 18, 3, 0),
        Jungle | BambooJungle => (TreeKind::Jungle, 72, 4, 0),
        SparseJungle => (TreeKind::Jungle, 16, 4, 0),
        Swamp => (TreeKind::SwampOak, 18, 3, 0),
        CherryGrove => (TreeKind::Cherry, 34, 2, 0),
        Meadow => (TreeKind::Oak, 4, 2, 0),
        MushroomFields => {
            if hash_bool(biome) {
                (TreeKind::RedMushroom, 14, 3, 0)
            } else {
                (TreeKind::BrownMushroom, 14, 3, 0)
            }
        }
        WindsweptForest => (TreeKind::Spruce, 42, 2, 0),
        WindsweptHills => (TreeKind::Spruce, 7, 2, 0),
        WindsweptGravellyHills => (TreeKind::Spruce, 3, 2, 0),
        _ => return None,
    })
}

fn hash_bool(biome: Biome) -> bool {
    // Fixed per-biome choice so a mushroom field chunk uses one giant type.
    (biome.id() & 1) == 0
}

fn tree_ground_ok(kind: TreeKind, ground: u16, b: &Blocks) -> bool {
    match kind {
        TreeKind::Spruce => ground == b.grass || ground == b.podzol || ground == b.snow_block || ground == b.dirt,
        TreeKind::Cactus => ground == b.sand || ground == b.red_sand,
        TreeKind::Oak | TreeKind::Birch | TreeKind::DarkOak | TreeKind::Acacia | TreeKind::Jungle | TreeKind::Cherry | TreeKind::SwampOak => {
            ground == b.grass || ground == b.podzol || ground == b.mycelium || ground == b.dirt
        }
        TreeKind::RedMushroom | TreeKind::BrownMushroom => ground == b.mycelium || ground == b.grass || ground == b.podzol,
    }
}
