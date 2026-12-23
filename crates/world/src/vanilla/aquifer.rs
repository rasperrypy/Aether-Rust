//! Vanilla 26.3 `NoiseBasedAquifer` port used to turn the density field into
//! blocks (solid / water / lava) with flooded caves and lava aquifers.

use std::collections::HashMap;

use super::density::Worldgen;
use super::rng::XoshiroPositionalRandomFactory;
use super::volume::Volume;

pub const WAY_BELOW_MIN_Y: i32 = -32512;
pub const FLOWING_UPDATE_SIMILARITY: f64 = 1.0 - (12.0 * 12.0 - 10.0 * 10.0) / 25.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FluidType {
    Air,
    Water,
    Lava,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FluidStatus {
    pub fluid_level: i32,
    pub fluid_type: FluidType,
}

impl FluidStatus {
    pub fn at(&self, block_y: i32) -> FluidType {
        if block_y < self.fluid_level {
            self.fluid_type
        } else {
            FluidType::Air
        }
    }
}

/// Result of `NoiseBasedAquifer.computeSubstance`: solid default block or one
/// of the three fluid/air block states.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AquiferBlock {
    Solid,
    Air,
    Water,
    Lava,
}

/// `NoiseBasedChunkGenerator.createFluidPicker` for the overworld.
fn fluid_for_y(sea_level: i32, y: i32) -> FluidStatus {
    if y < (-54).min(sea_level) {
        FluidStatus { fluid_level: -54, fluid_type: FluidType::Lava }
    } else {
        FluidStatus { fluid_level: sea_level, fluid_type: FluidType::Water }
    }
}

#[inline]
fn block_of(fluid: FluidType) -> AquiferBlock {
    match fluid {
        FluidType::Air => AquiferBlock::Air,
        FluidType::Water => AquiferBlock::Water,
        FluidType::Lava => AquiferBlock::Lava,
    }
}

const SURFACE_SAMPLING_OFFSETS_IN_CHUNKS: [[i32; 2]; 13] = [
    [0, 0],
    [-2, -1],
    [-1, -1],
    [0, -1],
    [1, -1],
    [-3, 0],
    [-2, 0],
    [-1, 0],
    [1, 0],
    [-2, 1],
    [-1, 1],
    [0, 1],
    [1, 1],
];

#[inline]
fn grid_x(block_coord: i32) -> i32 {
    block_coord >> 4
}

#[inline]
fn from_grid_x(grid_coord: i32, block_offset: i32) -> i32 {
    (grid_coord << 4) + block_offset
}

#[inline]
fn grid_y(block_coord: i32) -> i32 {
    block_coord.div_euclid(12)
}

#[inline]
fn from_grid_y(grid_coord: i32, block_offset: i32) -> i32 {
    grid_coord * 12 + block_offset
}

#[inline]
fn grid_z(block_coord: i32) -> i32 {
    block_coord >> 4
}

#[inline]
fn from_grid_z(grid_coord: i32, block_offset: i32) -> i32 {
    (grid_coord << 4) + block_offset
}

#[inline]
fn quart_floor(block_coord: i32) -> i32 {
    block_coord >> 2
}

#[inline]
fn similarity(distance_sqr1: i32, distance_sqr2: i32) -> f64 {
    1.0 - (distance_sqr2 - distance_sqr1) as f64 / 25.0
}

#[inline]
fn clamp_double(value: f64, min: f64, max: f64) -> f64 {
    if value < min {
        min
    } else if value > max {
        max
    } else {
        value
    }
}

#[inline]
fn clamped_map(value: f64, from_min: f64, from_max: f64, to_min: f64, to_max: f64) -> f64 {
    let factor = clamp_double((value - from_min) / (from_max - from_min), 0.0, 1.0);
    to_min + factor * (to_max - to_min)
}

#[inline]
fn map(value: f64, from_min: f64, from_max: f64, to_min: f64, to_max: f64) -> f64 {
    let factor = (value - from_min) / (from_max - from_min);
    to_min + factor * (to_max - to_min)
}

#[inline]
fn floor_f64(v: f64) -> i32 {
    v.floor() as i32
}

pub struct NoiseBasedAquifer {
    sea_level: i32,
    random_factory: XoshiroPositionalRandomFactory,
    min_grid_x: i32,
    min_grid_y: i32,
    min_grid_z: i32,
    grid_size_x: i32,
    grid_size_z: i32,
    locations: Vec<Option<(i32, i32, i32)>>,
    cache: Vec<Option<FluidStatus>>,
    surface_level_cache: HashMap<i64, i32>,
    skip_sampling_above_y: i32,
    should_schedule_fluid_update: bool,
}

impl NoiseBasedAquifer {
    pub fn new(wg: &Worldgen, volume: &Volume) -> Self {
        let min_grid_x = grid_x(volume.min_block_x + -5);
        let max_grid_x = grid_x(volume.max_block_x() + -5) + 1;
        let grid_size_x = max_grid_x - min_grid_x + 1;
        let min_grid_y = grid_y(volume.min_block_y + 1) + -1;
        let max_grid_y = grid_y(volume.max_block_y() + 1) + 1;
        let grid_size_y = max_grid_y - min_grid_y + 1;
        let min_grid_z = grid_z(volume.min_block_z + -5);
        let max_grid_z = grid_z(volume.max_block_z() + -5) + 1;
        let grid_size_z = max_grid_z - min_grid_z + 1;
        let total = (grid_size_x * grid_size_y * grid_size_z) as usize;
        let mut random = wg.root.from_hash_of("minecraft:aquifer");
        let random_factory = random.fork_positional();
        let mut aquifer = NoiseBasedAquifer {
            sea_level: wg.sea_level,
            random_factory,
            min_grid_x,
            min_grid_y,
            min_grid_z,
            grid_size_x,
            grid_size_z,
            locations: vec![None; total],
            cache: vec![None; total],
            surface_level_cache: HashMap::new(),
            skip_sampling_above_y: 0,
            should_schedule_fluid_update: false,
        };
        let raw_surface = aquifer.max_surface_level(
            wg,
            from_grid_x(min_grid_x, 0),
            from_grid_z(min_grid_z, 0),
            from_grid_x(max_grid_x, 9),
            from_grid_z(max_grid_z, 9),
        );
        let max_adjusted_surface = aquifer.adjust_surface_level(raw_surface);
        let skip_grid_y = grid_y(max_adjusted_surface + 12) - -1;
        aquifer.skip_sampling_above_y = from_grid_y(skip_grid_y, 11) - 1;
        aquifer
    }

    fn surface_level(&mut self, wg: &Worldgen, block_x: i32, block_z: i32) -> i32 {
        let quantized_x = quart_floor(block_x) << 2;
        let quantized_z = quart_floor(block_z) << 2;
        let key = ((quantized_x as i64) << 32) | (quantized_z as u32 as i64);
        if let Some(&level) = self.surface_level_cache.get(&key) {
            return level;
        }
        let level = floor_f64(wg.sample(wg.aquifer.surface_level, quantized_x, 0, quantized_z) as f64);
        self.surface_level_cache.insert(key, level);
        level
    }

    fn max_surface_level(
        &mut self,
        wg: &Worldgen,
        min_block_x: i32,
        min_block_z: i32,
        max_block_x: i32,
        max_block_z: i32,
    ) -> i32 {
        let min_quart_x = quart_floor(min_block_x);
        let max_quart_x = quart_floor(max_block_x);
        let min_quart_z = quart_floor(min_block_z);
        let max_quart_z = quart_floor(max_block_z);
        let volume = Volume::with_steps(
            (max_quart_x - min_quart_x + 1) as usize,
            1,
            (max_quart_z - min_quart_z + 1) as usize,
            min_quart_x << 2,
            0,
            min_quart_z << 2,
            4,
            1,
            4,
        );
        let buffer = wg.sample_named_volume(wg.aquifer.surface_level, &volume);
        let mut max_y = i32::MIN;
        for z in 0..volume.size_z {
            for x in 0..volume.size_x {
                let index = volume.index(x, 0, z);
                let level = floor_f64(buffer.get(index) as f64);
                let key = ((volume.block_x(x) as i64) << 32)
                    | (volume.block_z(z) as u32 as i64);
                self.surface_level_cache.insert(key, level);
                if level > max_y {
                    max_y = level;
                }
            }
        }
        max_y
    }

    fn index(&self, grid_x: i32, grid_y: i32, grid_z: i32) -> usize {
        let x = grid_x - self.min_grid_x;
        let y = grid_y - self.min_grid_y;
        let z = grid_z - self.min_grid_z;
        ((y * self.grid_size_z + z) * self.grid_size_x + x) as usize
    }

    fn location(&mut self, index: usize, grid_x: i32, grid_y: i32, grid_z: i32) -> (i32, i32, i32) {
        if let Some(loc) = self.locations[index] {
            return loc;
        }
        let mut random = self.random_factory.at(grid_x, grid_y, grid_z);
        let dx = random.next_int_bound(10);
        let dy = random.next_int_bound(9);
        let dz = random.next_int_bound(10);
        let loc = (
            from_grid_x(grid_x, dx),
            from_grid_y(grid_y, dy),
            from_grid_z(grid_z, dz),
        );
        self.locations[index] = Some(loc);
        loc
    }

    fn get_aquifer_status(&mut self, wg: &Worldgen, index: usize) -> FluidStatus {
        if let Some(status) = self.cache[index] {
            return status;
        }
        let loc = self.locations[index].expect("aquifer location must exist before status");
        let status = self.compute_fluid(wg, loc.0, loc.1, loc.2);
        self.cache[index] = Some(status);
        status
    }

    fn compute_fluid(&mut self, wg: &Worldgen, x: i32, y: i32, z: i32) -> FluidStatus {
        let global_fluid = fluid_for_y(self.sea_level, y);
        let mut lowest_preliminary_surface = i32::MAX;
        let top_of_aquifer_cell = y + 12;
        let bottom_of_aquifer_cell = y - 12;
        let mut surface_at_center_is_under_global_fluid_level = false;
        for offset in SURFACE_SAMPLING_OFFSETS_IN_CHUNKS {
            let sample_x = x + offset[0] * 16;
            let sample_z = z + offset[1] * 16;
            let surface_level = self.surface_level(wg, sample_x, sample_z);
            let adjusted_surface_level = self.adjust_surface_level(surface_level);
            let start = offset[0] == 0 && offset[1] == 0;
            if start && bottom_of_aquifer_cell > adjusted_surface_level {
                return global_fluid;
            }
            let top_pokes_above_surface = top_of_aquifer_cell > adjusted_surface_level;
            if top_pokes_above_surface || start {
                let fluid_at_surface = fluid_for_y(self.sea_level, adjusted_surface_level);
                if fluid_at_surface.at(adjusted_surface_level) != FluidType::Air {
                    if start {
                        surface_at_center_is_under_global_fluid_level = true;
                    }
                    if top_pokes_above_surface {
                        return fluid_at_surface;
                    }
                }
            }
            lowest_preliminary_surface = lowest_preliminary_surface.min(surface_level);
        }
        let fluid_surface_level = self.compute_surface_level(
            wg,
            x,
            y,
            z,
            global_fluid,
            lowest_preliminary_surface,
            surface_at_center_is_under_global_fluid_level,
        );
        let fluid_type = self.compute_fluid_type(wg, x, y, z, global_fluid, fluid_surface_level);
        FluidStatus { fluid_level: fluid_surface_level, fluid_type }
    }

    fn adjust_surface_level(&self, preliminary_surface_level: i32) -> i32 {
        preliminary_surface_level + 8
    }

    fn compute_surface_level(
        &mut self,
        wg: &Worldgen,
        x: i32,
        y: i32,
        z: i32,
        global_fluid: FluidStatus,
        lowest_surface_level: i32,
        surface_at_center_is_under_global_fluid_level: bool,
    ) -> i32 {
        let (partially_floodedness, fully_floodedness);
        if wg.sample(wg.aquifer.exclusion, x, y, z) as f64 > 0.0 {
            partially_floodedness = -1.0;
            fully_floodedness = -1.0;
        } else {
            let distance_below_surface = self.adjust_surface_level(lowest_surface_level) - y;
            let floodedness_factor = if surface_at_center_is_under_global_fluid_level {
                clamped_map(distance_below_surface as f64, 0.0, 64.0, 1.0, 0.0)
            } else {
                0.0
            };
            let floodedness_noise = clamp_double(
                wg.sample(wg.aquifer.fluid_level_floodedness, x, y, z) as f64,
                -1.0,
                1.0,
            );
            let fully_threshold = map(floodedness_factor, 1.0, 0.0, -0.3, 0.8);
            let partially_threshold = map(floodedness_factor, 1.0, 0.0, -0.8, 0.4);
            partially_floodedness = floodedness_noise - partially_threshold;
            fully_floodedness = floodedness_noise - fully_threshold;
        }
        if fully_floodedness > 0.0 {
            global_fluid.fluid_level
        } else if partially_floodedness > 0.0 {
            self.compute_randomized_fluid_surface_level(wg, x, y, z, lowest_surface_level)
        } else {
            WAY_BELOW_MIN_Y
        }
    }

    fn compute_randomized_fluid_surface_level(
        &mut self,
        wg: &Worldgen,
        x: i32,
        y: i32,
        z: i32,
        lowest_surface_level: i32,
    ) -> i32 {
        let cell_x = x.div_euclid(16);
        let cell_y = y.div_euclid(40);
        let cell_z = z.div_euclid(16);
        let middle_y = cell_y * 40 + 20;
        let spread = (wg.sample(wg.aquifer.fluid_level_spread, cell_x, cell_y, cell_z) * 10.0f32) as f64;
        let quantized = (spread / 3.0).floor() as i32 * 3;
        let target = middle_y + quantized;
        lowest_surface_level.min(target)
    }

    fn compute_fluid_type(
        &mut self,
        wg: &Worldgen,
        x: i32,
        y: i32,
        z: i32,
        global_fluid: FluidStatus,
        fluid_surface_level: i32,
    ) -> FluidType {
        let mut fluid_type = global_fluid.fluid_type;
        if fluid_surface_level <= -10
            && fluid_surface_level != WAY_BELOW_MIN_Y
            && fluid_type != FluidType::Lava
        {
            let cell_x = x.div_euclid(64);
            let cell_y = y.div_euclid(40);
            let cell_z = z.div_euclid(64);
            let lava_noise =
                wg.sample(wg.aquifer.lava, cell_x, cell_y, cell_z) as f64;
            if lava_noise.abs() > 0.3 {
                fluid_type = FluidType::Lava;
            }
        }
        fluid_type
    }

    fn calculate_pressure(
        &self,
        wg: &Worldgen,
        block_x: i32,
        block_y: i32,
        block_z: i32,
        barrier_noise_value: &mut Option<f64>,
        status1: FluidStatus,
        status2: FluidStatus,
    ) -> f64 {
        let type1 = status1.at(block_y);
        let type2 = status2.at(block_y);
        if (type1 == FluidType::Lava && type2 == FluidType::Water)
            || (type1 == FluidType::Water && type2 == FluidType::Lava)
        {
            return 2.0;
        }
        let fluid_y_diff = (status1.fluid_level - status2.fluid_level).abs();
        if fluid_y_diff == 0 {
            return 0.0;
        }
        let average_fluid_y = 0.5 * (status1.fluid_level + status2.fluid_level) as f64;
        let how_far_above_average_fluid_point = block_y as f64 + 0.5 - average_fluid_y;
        let base_value = fluid_y_diff as f64 / 2.0;
        let distance_from_barrier_edge_towards_middle =
            base_value - how_far_above_average_fluid_point.abs();
        let gradient = if how_far_above_average_fluid_point > 0.0 {
            let center_point = 0.0 + distance_from_barrier_edge_towards_middle;
            if center_point > 0.0 { center_point / 1.5 } else { center_point / 2.5 }
        } else {
            let center_point = 3.0 + distance_from_barrier_edge_towards_middle;
            if center_point > 0.0 { center_point / 3.0 } else { center_point / 10.0 }
        };
        let noise_value = if gradient < -2.0 || gradient > 2.0 {
            0.0
        } else if let Some(value) = *barrier_noise_value {
            value
        } else {
            let value = wg.sample(wg.aquifer.barrier, block_x, block_y, block_z) as f64;
            *barrier_noise_value = Some(value);
            value
        };
        2.0 * (noise_value + gradient)
    }

    /// `NoiseBasedAquifer.computeSubstance`: `Solid` means the default block,
    /// otherwise the returned state is air, water or lava.
    pub fn compute_substance(
        &mut self,
        wg: &Worldgen,
        block_x: i32,
        block_y: i32,
        block_z: i32,
        density: f64,
    ) -> AquiferBlock {
        if density > 0.0 {
            self.should_schedule_fluid_update = false;
            return AquiferBlock::Solid;
        }
        let global_fluid = fluid_for_y(self.sea_level, block_y);
        if block_y > self.skip_sampling_above_y {
            self.should_schedule_fluid_update = false;
            return block_of(global_fluid.at(block_y));
        }
        if global_fluid.at(block_y) == FluidType::Lava {
            self.should_schedule_fluid_update = false;
            return AquiferBlock::Lava;
        }
        let x_anchor = grid_x(block_x + -5);
        let y_anchor = grid_y(block_y + 1);
        let z_anchor = grid_z(block_z + -5);
        let mut distance_sqr1 = i32::MAX;
        let mut distance_sqr2 = i32::MAX;
        let mut distance_sqr3 = i32::MAX;
        let mut distance_sqr4 = i32::MAX;
        let mut closest_index1 = 0usize;
        let mut closest_index2 = 0usize;
        let mut closest_index3 = 0usize;
        let mut closest_index4 = 0usize;
        for x1 in 0..=1 {
            for y1 in -1..=1 {
                for z1 in 0..=1 {
                    let spaced_grid_x = x_anchor + x1;
                    let spaced_grid_y = y_anchor + y1;
                    let spaced_grid_z = z_anchor + z1;
                    let index = self.index(spaced_grid_x, spaced_grid_y, spaced_grid_z);
                    let (lx, ly, lz) = self.location(
                        index,
                        spaced_grid_x,
                        spaced_grid_y,
                        spaced_grid_z,
                    );
                    let dx = lx - block_x;
                    let dy = ly - block_y;
                    let dz = lz - block_z;
                    let new_distance = dx * dx + dy * dy + dz * dz;
                    if distance_sqr1 >= new_distance {
                        closest_index4 = closest_index3;
                        closest_index3 = closest_index2;
                        closest_index2 = closest_index1;
                        closest_index1 = index;
                        distance_sqr4 = distance_sqr3;
                        distance_sqr3 = distance_sqr2;
                        distance_sqr2 = distance_sqr1;
                        distance_sqr1 = new_distance;
                    } else if distance_sqr2 >= new_distance {
                        closest_index4 = closest_index3;
                        closest_index3 = closest_index2;
                        closest_index2 = index;
                        distance_sqr4 = distance_sqr3;
                        distance_sqr3 = distance_sqr2;
                        distance_sqr2 = new_distance;
                    } else if distance_sqr3 >= new_distance {
                        closest_index4 = closest_index3;
                        closest_index3 = index;
                        distance_sqr4 = distance_sqr3;
                        distance_sqr3 = new_distance;
                    } else if distance_sqr4 >= new_distance {
                        closest_index4 = index;
                        distance_sqr4 = new_distance;
                    }
                }
            }
        }
        let closest_status1 = self.get_aquifer_status(wg, closest_index1);
        let similarity12 = similarity(distance_sqr1, distance_sqr2);
        let fluid_state = closest_status1.at(block_y);
        let actual_fluid_state = fluid_state;
        if similarity12 <= 0.0 {
            self.should_schedule_fluid_update = if similarity12 >= FLOWING_UPDATE_SIMILARITY {
                let closest_status2 = self.get_aquifer_status(wg, closest_index2);
                closest_status1 != closest_status2
            } else {
                false
            };
            return block_of(actual_fluid_state);
        }
        if fluid_state == FluidType::Water
            && fluid_for_y(self.sea_level, block_y - 1).at(block_y - 1) == FluidType::Lava
        {
            self.should_schedule_fluid_update = true;
            return block_of(actual_fluid_state);
        }
        let mut barrier_noise_value: Option<f64> = None;
        let closest_status2 = self.get_aquifer_status(wg, closest_index2);
        let barrier12 = similarity12
            * self.calculate_pressure(
                wg,
                block_x,
                block_y,
                block_z,
                &mut barrier_noise_value,
                closest_status1,
                closest_status2,
            );
        if density + barrier12 > 0.0 {
            self.should_schedule_fluid_update = false;
            return AquiferBlock::Solid;
        }
        let closest_status3 = self.get_aquifer_status(wg, closest_index3);
        let similarity13 = similarity(distance_sqr1, distance_sqr3);
        if similarity13 > 0.0
            && density
                + (similarity12
                    * similarity13
                    * self.calculate_pressure(
                        wg,
                        block_x,
                        block_y,
                        block_z,
                        &mut barrier_noise_value,
                        closest_status1,
                        closest_status3,
                    ))
                > 0.0
        {
            self.should_schedule_fluid_update = false;
            return AquiferBlock::Solid;
        }
        let similarity23 = similarity(distance_sqr2, distance_sqr3);
        if similarity23 > 0.0
            && density
                + (similarity12
                    * similarity23
                    * self.calculate_pressure(
                        wg,
                        block_x,
                        block_y,
                        block_z,
                        &mut barrier_noise_value,
                        closest_status2,
                        closest_status3,
                    ))
                > 0.0
        {
            self.should_schedule_fluid_update = false;
            return AquiferBlock::Solid;
        }
        let may_flow12 = closest_status1 != closest_status2;
        let may_flow23 =
            similarity23 >= FLOWING_UPDATE_SIMILARITY && closest_status2 != closest_status3;
        let may_flow13 =
            similarity13 >= FLOWING_UPDATE_SIMILARITY && closest_status1 != closest_status3;
        self.should_schedule_fluid_update = if may_flow12 || may_flow23 || may_flow13 {
            true
        } else {
            let status4 = self.get_aquifer_status(wg, closest_index4);
            similarity13 >= FLOWING_UPDATE_SIMILARITY
                && similarity(distance_sqr1, distance_sqr4) >= FLOWING_UPDATE_SIMILARITY
                && closest_status1 != status4
        };
        block_of(actual_fluid_state)
    }

    pub fn should_schedule_fluid_update(&self) -> bool {
        self.should_schedule_fluid_update
    }
}
