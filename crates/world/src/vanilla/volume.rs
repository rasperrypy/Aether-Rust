//! Sampling volume and float buffer mirroring vanilla `DensityVolume` and
//! `DensityBuffer` (index order: y fastest, then x, then z).

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Volume {
    pub size_x: usize,
    pub size_y: usize,
    pub size_z: usize,
    pub min_block_x: i32,
    pub min_block_y: i32,
    pub min_block_z: i32,
    pub step_x: i32,
    pub step_y: i32,
    pub step_z: i32,
}

impl Volume {
    pub fn new(
        size_x: usize,
        size_y: usize,
        size_z: usize,
        min_block_x: i32,
        min_block_y: i32,
        min_block_z: i32,
    ) -> Self {
        Volume {
            size_x,
            size_y,
            size_z,
            min_block_x,
            min_block_y,
            min_block_z,
            step_x: 1,
            step_y: 1,
            step_z: 1,
        }
    }

    pub fn with_steps(
        size_x: usize,
        size_y: usize,
        size_z: usize,
        min_block_x: i32,
        min_block_y: i32,
        min_block_z: i32,
        step_x: i32,
        step_y: i32,
        step_z: i32,
    ) -> Self {
        Volume {
            size_x,
            size_y,
            size_z,
            min_block_x,
            min_block_y,
            min_block_z,
            step_x,
            step_y,
            step_z,
        }
    }

    pub fn size(&self) -> usize {
        self.size_x * self.size_y * self.size_z
    }

    pub fn index(&self, x: usize, y: usize, z: usize) -> usize {
        y + (x + z * self.size_x) * self.size_y
    }

    pub fn block_x(&self, x: usize) -> i32 {
        self.min_block_x + x as i32 * self.step_x
    }

    pub fn block_y(&self, y: usize) -> i32 {
        self.min_block_y + y as i32 * self.step_y
    }

    pub fn block_z(&self, z: usize) -> i32 {
        self.min_block_z + z as i32 * self.step_z
    }

    pub fn max_block_x(&self) -> i32 {
        self.min_block_x + self.size_x as i32 * self.step_x - 1
    }

    pub fn max_block_y(&self) -> i32 {
        self.min_block_y + self.size_y as i32 * self.step_y - 1
    }

    pub fn max_block_z(&self) -> i32 {
        self.min_block_z + self.size_z as i32 * self.step_z - 1
    }
}

#[derive(Clone, Debug)]
pub struct DensityBuffer {
    pub values: Vec<f32>,
}

impl DensityBuffer {
    pub fn new(size: usize) -> Self {
        DensityBuffer { values: vec![0.0; size] }
    }

    pub fn zeros(&mut self) {
        self.values.fill(0.0);
    }

    pub fn fill(&mut self, value: f32) {
        self.values.fill(value);
    }

    pub fn get(&self, index: usize) -> f32 {
        self.values[index]
    }

    pub fn set(&mut self, index: usize, value: f32) {
        self.values[index] = value;
    }

    pub fn add_to(&mut self, index: usize, value: f32) {
        self.values[index] += value;
    }
}

/// Java `Mth.floor(double)` as `i32`.
#[inline]
pub fn floor_i32(v: f64) -> i32 {
    v.floor() as i32
}

/// Java `Math.floorDiv(int, int)`.
#[inline]
pub fn floor_div(a: i32, b: i32) -> i32 {
    a.div_euclid(b)
}

/// Java `Math.floorMod(int, int)`.
#[inline]
pub fn floor_mod(a: i32, b: i32) -> i32 {
    a.rem_euclid(b)
}
