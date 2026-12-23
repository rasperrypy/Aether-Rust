//! Vanilla 26.3 noise implementations: `GradientNoise`, `PerlinNoise`,
//! `SmearedPerlinNoise`, `NoiseStack`, `NormalNoise` and `BlendedNoise`.

use super::rng::XoroshiroRandomSource;
use super::volume::{floor_i32, DensityBuffer, Volume};

const GRADIENT: [(i32, i32, i32); 16] = [
    (1, 1, 0),
    (-1, 1, 0),
    (1, -1, 0),
    (-1, -1, 0),
    (1, 0, 1),
    (-1, 0, 1),
    (1, 0, -1),
    (-1, 0, -1),
    (0, 1, 1),
    (0, -1, 1),
    (0, 1, -1),
    (0, -1, -1),
    (1, 1, 0),
    (0, -1, 1),
    (-1, 1, 0),
    (0, -1, -1),
];

#[inline]
fn smoothstep(x: f32) -> f32 {
    x * x * x * (x * (x * 6.0f32 - 15.0f32) + 10.0f32)
}

#[inline]
fn lerp(alpha: f32, p0: f32, p1: f32) -> f32 {
    p0 + alpha * (p1 - p0)
}

#[inline]
fn lerp2(a1: f32, a2: f32, x00: f32, x10: f32, x01: f32, x11: f32) -> f32 {
    lerp(a2, lerp(a1, x00, x10), lerp(a1, x01, x11))
}

#[inline]
fn lerp3(
    a1: f32,
    a2: f32,
    a3: f32,
    x000: f32,
    x100: f32,
    x010: f32,
    x110: f32,
    x001: f32,
    x101: f32,
    x011: f32,
    x111: f32,
) -> f32 {
    lerp(
        a3,
        lerp2(a1, a2, x000, x100, x010, x110),
        lerp2(a1, a2, x001, x101, x011, x111),
    )
}

#[inline]
fn grad_dot(hash: usize, x: f32, y: f32, z: f32) -> f32 {
    let g = GRADIENT[hash & 0xF];
    g.0 as f32 * x + g.1 as f32 * y + g.2 as f32 * z
}

#[inline]
fn dot_xz(g: (i32, i32, i32), x: f32, z: f32) -> f32 {
    g.0 as f32 * x + g.2 as f32 * z
}

const HALF_ROUND_OFF: f64 = f64::from_bits(16777216.0f64.to_bits() - 1);
const ROUND_OFF: f64 = 33554432.0;

/// `GradientNoise.wrap`.
#[inline]
fn wrap(x: f64) -> f64 {
    if (-HALF_ROUND_OFF..HALF_ROUND_OFF).contains(&x) {
        x
    } else {
        x - (x / ROUND_OFF + 0.5).floor() * ROUND_OFF
    }
}

/// Shared gradient-noise state (offset + permutation table).
#[derive(Clone, Debug)]
pub struct GradientState {
    perms: [u8; 256],
    offset_x: f64,
    offset_y: f64,
    offset_z: f64,
}

impl GradientState {
    fn new(random: &mut XoroshiroRandomSource) -> Self {
        let offset_x = random.next_double() * 256.0;
        let offset_y = random.next_double() * 256.0;
        let offset_z = random.next_double() * 256.0;
        let mut perms = [0u8; 256];
        for (i, p) in perms.iter_mut().enumerate() {
            *p = i as u8;
        }
        for i in 0..256 {
            let offset = random.next_int_bound((256 - i) as i32) as usize;
            let tmp = perms[i];
            perms[i] = perms[offset + i];
            perms[offset + i] = tmp;
        }
        GradientState { perms, offset_x, offset_y, offset_z }
    }

    #[inline]
    fn permute(&self, x: i32) -> usize {
        self.perms[(x & 0xFF) as usize] as usize
    }

    #[inline]
    fn permute_to_grad(&self, x: i32) -> (i32, i32, i32) {
        GRADIENT[self.permute(x) & 0xF]
    }

    fn sample_and_lerp(
        &self,
        x: i32,
        y: i32,
        z: i32,
        relative_x: f32,
        relative_y: f32,
        relative_z: f32,
        original_relative_y: f32,
    ) -> f32 {
        let x0 = self.permute(x) as i32;
        let x1 = self.permute(x.wrapping_add(1)) as i32;
        let xy00 = self.permute(x0.wrapping_add(y)) as i32;
        let xy01 = self.permute(x0.wrapping_add(y).wrapping_add(1)) as i32;
        let xy10 = self.permute(x1.wrapping_add(y)) as i32;
        let xy11 = self.permute(x1.wrapping_add(y).wrapping_add(1)) as i32;
        let d000 = grad_dot(self.permute(xy00.wrapping_add(z)), relative_x, relative_y, relative_z);
        let d100 = grad_dot(
            self.permute(xy10.wrapping_add(z)),
            relative_x - 1.0,
            relative_y,
            relative_z,
        );
        let d010 = grad_dot(
            self.permute(xy01.wrapping_add(z)),
            relative_x,
            relative_y - 1.0,
            relative_z,
        );
        let d110 = grad_dot(
            self.permute(xy11.wrapping_add(z)),
            relative_x - 1.0,
            relative_y - 1.0,
            relative_z,
        );
        let d001 = grad_dot(
            self.permute(xy00.wrapping_add(z).wrapping_add(1)),
            relative_x,
            relative_y,
            relative_z - 1.0,
        );
        let d101 = grad_dot(
            self.permute(xy10.wrapping_add(z).wrapping_add(1)),
            relative_x - 1.0,
            relative_y,
            relative_z - 1.0,
        );
        let d011 = grad_dot(
            self.permute(xy01.wrapping_add(z).wrapping_add(1)),
            relative_x,
            relative_y - 1.0,
            relative_z - 1.0,
        );
        let d111 = grad_dot(
            self.permute(xy11.wrapping_add(z).wrapping_add(1)),
            relative_x - 1.0,
            relative_y - 1.0,
            relative_z - 1.0,
        );
        let x_alpha = smoothstep(relative_x);
        let y_alpha = smoothstep(original_relative_y);
        let z_alpha = smoothstep(relative_z);
        lerp3(
            x_alpha, y_alpha, z_alpha, d000, d100, d010, d110, d001, d101, d011, d111,
        )
    }
}

/// `PerlinNoise` (modern gradient noise with wrapping).
#[derive(Clone, Debug)]
pub struct PerlinNoise {
    state: GradientState,
}

impl PerlinNoise {
    pub fn new(random: &mut XoroshiroRandomSource) -> Self {
        PerlinNoise { state: GradientState::new(random) }
    }

    pub fn get(&self, _x: f64, _y: f64, _z: f64) -> f32 {
        let st = &self.state;
        let x = wrap(_x) + st.offset_x;
        let y = wrap(_y) + st.offset_y;
        let z = wrap(_z) + st.offset_z;
        let floor_x = floor_i32(x);
        let floor_y = floor_i32(y);
        let floor_z = floor_i32(z);
        let relative_x = (x - floor_x as f64) as f32;
        let relative_y = (y - floor_y as f64) as f32;
        let relative_z = (z - floor_z as f64) as f32;
        st.sample_and_lerp(
            floor_x,
            floor_y,
            floor_z,
            relative_x,
            relative_y,
            relative_z,
            relative_y,
        )
    }

    pub fn add_to_volume(
        &self,
        buffer: &mut DensityBuffer,
        volume: &Volume,
        xz_scale: f64,
        y_scale: f64,
        amplitude: f32,
    ) {
        let st = &self.state;
        let mut index = 0usize;
        for iz in 0..volume.size_z {
            let z = wrap(volume.block_z(iz) as f64 * xz_scale) + st.offset_z;
            let floor_z = floor_i32(z);
            let relative_z = (z - floor_z as f64) as f32;
            let alpha_z = smoothstep(relative_z);
            for ix in 0..volume.size_x {
                let x = wrap(volume.block_x(ix) as f64 * xz_scale) + st.offset_x;
                let floor_x = floor_i32(x);
                let relative_x = (x - floor_x as f64) as f32;
                let x0 = st.permute(floor_x) as i32;
                let x1 = st.permute(floor_x.wrapping_add(1)) as i32;
                let alpha_x = smoothstep(relative_x);
                let mut last_floor_y = i32::MIN;
                let mut d000xz = 0.0f32;
                let mut d100xz = 0.0f32;
                let mut d010xz = 0.0f32;
                let mut d110xz = 0.0f32;
                let mut d001xz = 0.0f32;
                let mut d101xz = 0.0f32;
                let mut d011xz = 0.0f32;
                let mut d111xz = 0.0f32;
                let mut g000y = 0.0f32;
                let mut g100y = 0.0f32;
                let mut g010y = 0.0f32;
                let mut g110y = 0.0f32;
                let mut g001y = 0.0f32;
                let mut g101y = 0.0f32;
                let mut g011y = 0.0f32;
                let mut g111y = 0.0f32;
                for iy in 0..volume.size_y {
                    let y = wrap(volume.block_y(iy) as f64 * y_scale) + st.offset_y;
                    let floor_y = floor_i32(y);
                    let relative_y = (y - floor_y as f64) as f32;
                    let alpha_y = smoothstep(relative_y);
                    if last_floor_y != floor_y {
                        let xy00 = st.permute(x0.wrapping_add(floor_y)) as i32;
                        let xy01 = st.permute(x0.wrapping_add(floor_y).wrapping_add(1)) as i32;
                        let xy10 = st.permute(x1.wrapping_add(floor_y)) as i32;
                        let xy11 = st.permute(x1.wrapping_add(floor_y).wrapping_add(1)) as i32;
                        let g000 = st.permute_to_grad(xy00.wrapping_add(floor_z));
                        d000xz = dot_xz(g000, relative_x, relative_z);
                        g000y = g000.1 as f32;
                        let g100 = st.permute_to_grad(xy10.wrapping_add(floor_z));
                        d100xz = dot_xz(g100, relative_x - 1.0, relative_z);
                        g100y = g100.1 as f32;
                        let g010 = st.permute_to_grad(xy01.wrapping_add(floor_z));
                        d010xz = dot_xz(g010, relative_x, relative_z);
                        g010y = g010.1 as f32;
                        let g110 = st.permute_to_grad(xy11.wrapping_add(floor_z));
                        d110xz = dot_xz(g110, relative_x - 1.0, relative_z);
                        g110y = g110.1 as f32;
                        let g001 = st.permute_to_grad(xy00.wrapping_add(floor_z).wrapping_add(1));
                        d001xz = dot_xz(g001, relative_x, relative_z - 1.0);
                        g001y = g001.1 as f32;
                        let g101 = st.permute_to_grad(xy10.wrapping_add(floor_z).wrapping_add(1));
                        d101xz = dot_xz(g101, relative_x - 1.0, relative_z - 1.0);
                        g101y = g101.1 as f32;
                        let g011 = st.permute_to_grad(xy01.wrapping_add(floor_z).wrapping_add(1));
                        d011xz = dot_xz(g011, relative_x, relative_z - 1.0);
                        g011y = g011.1 as f32;
                        let g111 = st.permute_to_grad(xy11.wrapping_add(floor_z).wrapping_add(1));
                        d111xz = dot_xz(g111, relative_x - 1.0, relative_z - 1.0);
                        g111y = g111.1 as f32;
                        last_floor_y = floor_y;
                    }
                    let value = lerp3(
                        alpha_x,
                        alpha_y,
                        alpha_z,
                        d000xz + g000y * relative_y,
                        d100xz + g100y * relative_y,
                        d010xz + g010y * (relative_y - 1.0),
                        d110xz + g110y * (relative_y - 1.0),
                        d001xz + g001y * relative_y,
                        d101xz + g101y * relative_y,
                        d011xz + g011y * (relative_y - 1.0),
                        d111xz + g111y * (relative_y - 1.0),
                    );
                    buffer.add_to(index, amplitude * value);
                    index += 1;
                }
            }
        }
    }
}

/// `SmearedPerlinNoise` used by `BlendedNoise`.
#[derive(Clone, Debug)]
pub struct SmearedPerlinNoise {
    state: GradientState,
    fudge_y_scale: f64,
}

impl SmearedPerlinNoise {
    pub fn new(random: &mut XoroshiroRandomSource, fudge_y_scale: f64) -> Self {
        SmearedPerlinNoise { state: GradientState::new(random), fudge_y_scale }
    }

    fn compute_fudge_y(&self, original_y: f64, relative_y: f64) -> f64 {
        let fudge_limit = if original_y >= 0.0 && original_y < relative_y {
            original_y
        } else {
            relative_y
        };
        (fudge_limit / self.fudge_y_scale + 1.0e-7f32 as f64).floor() * self.fudge_y_scale
    }

    pub fn get(&self, _x: f64, _y: f64, _z: f64) -> f32 {
        let st = &self.state;
        let x = wrap(_x) + st.offset_x;
        let y = wrap(_y) + st.offset_y;
        let z = wrap(_z) + st.offset_z;
        let floor_x = floor_i32(x);
        let floor_y = floor_i32(y);
        let floor_z = floor_i32(z);
        let relative_x = (x - floor_x as f64) as f32;
        let relative_y = y - floor_y as f64;
        let relative_z = (z - floor_z as f64) as f32;
        let fudged_relative_y = (relative_y - self.compute_fudge_y(_y, relative_y)) as f32;
        st.sample_and_lerp(
            floor_x,
            floor_y,
            floor_z,
            relative_x,
            fudged_relative_y,
            relative_z,
            relative_y as f32,
        )
    }

    pub fn add_to_volume(
        &self,
        buffer: &mut DensityBuffer,
        volume: &Volume,
        xz_scale: f64,
        y_scale: f64,
        amplitude: f32,
    ) {
        let st = &self.state;
        let mut index = 0usize;
        for iz in 0..volume.size_z {
            let z = wrap(volume.block_z(iz) as f64 * xz_scale) + st.offset_z;
            let floor_z = floor_i32(z);
            let relative_z = (z - floor_z as f64) as f32;
            let alpha_z = smoothstep(relative_z);
            for ix in 0..volume.size_x {
                let x = wrap(volume.block_x(ix) as f64 * xz_scale) + st.offset_x;
                let floor_x = floor_i32(x);
                let relative_x = (x - floor_x as f64) as f32;
                let x0 = st.permute(floor_x) as i32;
                let x1 = st.permute(floor_x.wrapping_add(1)) as i32;
                let alpha_x = smoothstep(relative_x);
                let mut last_floor_y = i32::MIN;
                let mut d000xz = 0.0f32;
                let mut d100xz = 0.0f32;
                let mut d010xz = 0.0f32;
                let mut d110xz = 0.0f32;
                let mut d001xz = 0.0f32;
                let mut d101xz = 0.0f32;
                let mut d011xz = 0.0f32;
                let mut d111xz = 0.0f32;
                let mut g000y = 0.0f32;
                let mut g100y = 0.0f32;
                let mut g010y = 0.0f32;
                let mut g110y = 0.0f32;
                let mut g001y = 0.0f32;
                let mut g101y = 0.0f32;
                let mut g011y = 0.0f32;
                let mut g111y = 0.0f32;
                for iy in 0..volume.size_y {
                    let original_y = volume.block_y(iy) as f64 * y_scale;
                    let y = wrap(original_y) + st.offset_y;
                    let floor_y = floor_i32(y);
                    let relative_y = y - floor_y as f64;
                    let alpha_y = smoothstep(relative_y as f32);
                    if last_floor_y != floor_y {
                        let xy00 = st.permute(x0.wrapping_add(floor_y)) as i32;
                        let xy01 = st.permute(x0.wrapping_add(floor_y).wrapping_add(1)) as i32;
                        let xy10 = st.permute(x1.wrapping_add(floor_y)) as i32;
                        let xy11 = st.permute(x1.wrapping_add(floor_y).wrapping_add(1)) as i32;
                        let g000 = st.permute_to_grad(xy00.wrapping_add(floor_z));
                        d000xz = dot_xz(g000, relative_x, relative_z);
                        g000y = g000.1 as f32;
                        let g100 = st.permute_to_grad(xy10.wrapping_add(floor_z));
                        d100xz = dot_xz(g100, relative_x - 1.0, relative_z);
                        g100y = g100.1 as f32;
                        let g010 = st.permute_to_grad(xy01.wrapping_add(floor_z));
                        d010xz = dot_xz(g010, relative_x, relative_z);
                        g010y = g010.1 as f32;
                        let g110 = st.permute_to_grad(xy11.wrapping_add(floor_z));
                        d110xz = dot_xz(g110, relative_x - 1.0, relative_z);
                        g110y = g110.1 as f32;
                        let g001 = st.permute_to_grad(xy00.wrapping_add(floor_z).wrapping_add(1));
                        d001xz = dot_xz(g001, relative_x, relative_z - 1.0);
                        g001y = g001.1 as f32;
                        let g101 = st.permute_to_grad(xy10.wrapping_add(floor_z).wrapping_add(1));
                        d101xz = dot_xz(g101, relative_x - 1.0, relative_z - 1.0);
                        g101y = g101.1 as f32;
                        let g011 = st.permute_to_grad(xy01.wrapping_add(floor_z).wrapping_add(1));
                        d011xz = dot_xz(g011, relative_x, relative_z - 1.0);
                        g011y = g011.1 as f32;
                        let g111 = st.permute_to_grad(xy11.wrapping_add(floor_z).wrapping_add(1));
                        d111xz = dot_xz(g111, relative_x - 1.0, relative_z - 1.0);
                        g111y = g111.1 as f32;
                        last_floor_y = floor_y;
                    }
                    let fudged_relative_y =
                        (relative_y - self.compute_fudge_y(original_y, relative_y)) as f32;
                    let value = lerp3(
                        alpha_x,
                        alpha_y,
                        alpha_z,
                        d000xz + g000y * fudged_relative_y,
                        d100xz + g100y * fudged_relative_y,
                        d010xz + g010y * (fudged_relative_y - 1.0),
                        d110xz + g110y * (fudged_relative_y - 1.0),
                        d001xz + g001y * fudged_relative_y,
                        d101xz + g101y * fudged_relative_y,
                        d011xz + g011y * (fudged_relative_y - 1.0),
                        d111xz + g111y * (fudged_relative_y - 1.0),
                    );
                    buffer.add_to(index, amplitude * value);
                    index += 1;
                }
            }
        }
    }
}

/// Noise stack layer (`NoiseStack.Layer`).
#[derive(Clone, Debug)]
pub struct NoiseLayer {
    pub noise: LayerNoise,
    pub frequency: f64,
    pub amplitude: f32,
}

#[derive(Clone, Debug)]
pub enum LayerNoise {
    Perlin(PerlinNoise),
    Smeared(SmearedPerlinNoise),
}

impl LayerNoise {
    pub fn get(&self, x: f64, y: f64, z: f64) -> f32 {
        match self {
            LayerNoise::Perlin(n) => n.get(x, y, z),
            LayerNoise::Smeared(n) => n.get(x, y, z),
        }
    }

    pub fn add_to_volume(
        &self,
        buffer: &mut DensityBuffer,
        volume: &Volume,
        xz_scale: f64,
        y_scale: f64,
        amplitude: f32,
    ) {
        match self {
            LayerNoise::Perlin(n) => n.add_to_volume(buffer, volume, xz_scale, y_scale, amplitude),
            LayerNoise::Smeared(n) => n.add_to_volume(buffer, volume, xz_scale, y_scale, amplitude),
        }
    }
}

/// `NoiseStack` (the `Perlin`/`SmearedPerlin` optimizations give the same
/// arithmetic order as the generic implementation).
#[derive(Clone, Debug)]
pub struct NoiseStack {
    pub layers: Vec<NoiseLayer>,
}

impl NoiseStack {
    pub fn get(&self, x: f64, y: f64, z: f64) -> f32 {
        let mut value = 0.0f32;
        for layer in &self.layers {
            let frequency = layer.frequency;
            value += layer.amplitude * layer.noise.get(x * frequency, y * frequency, z * frequency);
        }
        value
    }

    pub fn add_to_volume(
        &self,
        buffer: &mut DensityBuffer,
        volume: &Volume,
        xz_scale: f64,
        y_scale: f64,
        amplitude: f32,
    ) {
        for layer in &self.layers {
            let frequency = layer.frequency;
            layer.noise.add_to_volume(
                buffer,
                volume,
                xz_scale * frequency,
                y_scale * frequency,
                amplitude * layer.amplitude,
            );
        }
    }
}

/// Normalization mode from `NormalNoise.Parameters`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Normalization {
    Disabled,
    Enabled,
    Legacy,
}

/// `NormalNoise.Parameters` parsed from `noise/*.json`.
#[derive(Clone, Debug)]
pub struct NormalNoiseParameters {
    pub base_amplitude: f64,
    pub base_octave: i32,
    pub octave_count: i32,
    pub normalize: Normalization,
    pub amplitude_modifiers: Vec<f64>,
}

impl Default for NormalNoiseParameters {
    fn default() -> Self {
        NormalNoiseParameters {
            base_amplitude: 1.0,
            base_octave: 0,
            octave_count: 1,
            normalize: Normalization::Enabled,
            amplitude_modifiers: Vec::new(),
        }
    }
}

#[derive(Clone, Debug)]
struct OctaveInfo {
    octave_index: i32,
    frequency: f64,
    amplitude: f64,
}

fn amplitude_modifier(modifiers: &[f64], index: usize) -> f64 {
    modifiers.get(index).copied().unwrap_or(1.0)
}

fn build_octaves(params: &NormalNoiseParameters, base_amplitude: f64) -> Vec<OctaveInfo> {
    let normalize = params.normalize != Normalization::Disabled;
    let (base_octave, octave_count) = (params.base_octave, params.octave_count);
    let mut frequency = 2.0f64.powi(base_octave);
    let mut amplitude = base_amplitude;
    if normalize {
        amplitude *=
            0.5f64.powi(-(octave_count - 1)) / (0.5f64.powi(-octave_count) - 1.0);
    }
    let mut octaves = Vec::new();
    for i in 0..octave_count {
        let modifier = amplitude_modifier(&params.amplitude_modifiers, i as usize);
        if modifier != 0.0 {
            octaves.push(OctaveInfo {
                octave_index: base_octave + i,
                frequency,
                amplitude: amplitude * modifier,
            });
        }
        frequency *= 2.0;
        amplitude *= 0.5;
    }
    octaves
}

fn estimate_deviation(octaves: &[OctaveInfo]) -> f64 {
    let mut variance = 0.0f64;
    for octave in octaves {
        let layer_deviation = 0.2702247831245211 * octave.amplitude.abs();
        variance += layer_deviation * layer_deviation;
    }
    variance.sqrt()
}

fn compute_normalization_factor(target_amplitude: f64, octaves: &[OctaveInfo]) -> f64 {
    let input_deviation = estimate_deviation(octaves);
    if input_deviation == 0.0 {
        return 0.0;
    }
    let input_sum_deviation = input_deviation * 2.0f64.sqrt();
    let target_deviation = target_amplitude * 0.3333333333333333;
    target_deviation / input_sum_deviation
}

fn parity_expected_deviation(octave_span: i32) -> f64 {
    0.1 * (1.0 + 1.0 / (octave_span + 1) as f64)
}

fn compute_parity_normalization_factor(params: &NormalNoiseParameters, base_amplitude: f64) -> f64 {
    let mut min_octave = i32::MAX;
    let mut max_octave = i32::MIN;
    for i in 0..params.octave_count {
        if amplitude_modifier(&params.amplitude_modifiers, i as usize) == 0.0 {
            continue;
        }
        min_octave = min_octave.min(i);
        max_octave = max_octave.max(i);
    }
    base_amplitude * 0.5 * 0.3333333333333333
        / parity_expected_deviation(max_octave - min_octave)
}

/// `NormalNoise`: builds normalized multi-octave Perlin noise stacks.
#[derive(Clone, Debug)]
pub struct NormalNoise {
    octaves: Vec<OctaveInfo>,
    normalization_factor: f64,
}

impl NormalNoise {
    pub fn new(parameters: NormalNoiseParameters) -> Self {
        let octaves = build_octaves(&parameters, parameters.base_amplitude);
        let mut target_amplitude: f64 = octaves.iter().map(|o| o.amplitude.abs()).sum();
        let mut normalization_factor = compute_normalization_factor(target_amplitude, &octaves);
        if parameters.normalize == Normalization::Legacy && normalization_factor != 0.0 {
            let parity = compute_parity_normalization_factor(&parameters, parameters.base_amplitude);
            target_amplitude *= parity / normalization_factor;
            normalization_factor = parity;
        }
        let _ = target_amplitude;
        NormalNoise { octaves, normalization_factor }
    }

    pub fn create(&self, random: &mut XoroshiroRandomSource) -> NoiseStack {
        let first_random = random.fork_positional();
        let second_random = random.fork_positional();
        let mut layers = Vec::new();
        for octave in &self.octaves {
            let seed = format!("octave_{}", octave.octave_index);
            let mut r1 = first_random.from_hash_of(&seed);
            let mut r2 = second_random.from_hash_of(&seed);
            let first_noise = PerlinNoise::new(&mut r1);
            let second_noise = PerlinNoise::new(&mut r2);
            let value_factor = (self.normalization_factor * octave.amplitude) as f32;
            layers.push(NoiseLayer {
                noise: LayerNoise::Perlin(first_noise),
                frequency: octave.frequency,
                amplitude: value_factor,
            });
            layers.push(NoiseLayer {
                noise: LayerNoise::Perlin(second_noise),
                frequency: octave.frequency * 1.0181268882175227,
                amplitude: value_factor,
            });
        }
        NoiseStack { layers }
    }
}

/// Parse `NormalNoise.Parameters` from a vanilla noise JSON value.
pub fn parse_normal_noise_parameters(value: &serde_json::Value) -> NormalNoiseParameters {
    let normalize = match value.get("normalize") {
        None => Normalization::Enabled,
        Some(v) if v.as_bool() == Some(false) => Normalization::Disabled,
        Some(v) if v.as_bool() == Some(true) => Normalization::Enabled,
        Some(v) if v.as_str() == Some("legacy") => Normalization::Legacy,
        Some(_) => panic!("invalid normalize value"),
    };
    NormalNoiseParameters {
        base_amplitude: value.get("base_amplitude").and_then(|v| v.as_f64()).unwrap_or(1.0),
        base_octave: value
            .get("base_octave")
            .and_then(|v| v.as_i64())
            .expect("base_octave") as i32,
        octave_count: value.get("octave_count").and_then(|v| v.as_i64()).unwrap_or(1) as i32,
        normalize,
        amplitude_modifiers: value
            .get("amplitude_modifiers")
            .and_then(|v| v.as_array())
            .map(|a| a.iter().map(|v| v.as_f64().expect("modifier")).collect())
            .unwrap_or_default(),
    }
}

/// `BlendedNoise` ("old_blended_noise" density function).
#[derive(Clone, Debug)]
pub struct BlendedNoise {
    pub xz_scale: f64,
    pub y_scale: f64,
    pub xz_factor: f64,
    pub y_factor: f64,
    pub smear_scale_multiplier: f64,
    pub min_limit_noise: NoiseStack,
    pub max_limit_noise: NoiseStack,
    pub main_noise: NoiseStack,
    pub xz_multiplier: f64,
    pub y_multiplier: f64,
    pub main_xz_scale: f64,
    pub main_y_scale: f64,
}

impl BlendedNoise {
    pub fn new(
        xz_scale: f64,
        y_scale: f64,
        xz_factor: f64,
        y_factor: f64,
        smear_scale_multiplier: f64,
        random: &mut XoroshiroRandomSource,
    ) -> Self {
        let xz_multiplier = 684.412 * xz_scale;
        let y_multiplier = 684.412 * y_scale;
        let limit_smear_scale_y = y_multiplier * smear_scale_multiplier;
        let main_smear_scale_y = limit_smear_scale_y / y_factor;
        let min_limit_noise =
            Self::create_fbm(random, -15, limit_smear_scale_y, 0.9999847412109375);
        let max_limit_noise =
            Self::create_fbm(random, -15, limit_smear_scale_y, 0.9999847412109375);
        let main_noise = Self::create_fbm(random, -7, main_smear_scale_y, 12.75);
        BlendedNoise {
            xz_scale,
            y_scale,
            xz_factor,
            y_factor,
            smear_scale_multiplier,
            min_limit_noise,
            max_limit_noise,
            main_noise,
            xz_multiplier,
            y_multiplier,
            main_xz_scale: xz_multiplier / xz_factor,
            main_y_scale: y_multiplier / y_factor,
        }
    }

    pub fn create_fbm(
        random: &mut XoroshiroRandomSource,
        first_octave: i32,
        smear_scale_y: f64,
        mut value_factor: f64,
    ) -> NoiseStack {
        let octaves = -first_octave + 1;
        let mut factor = 1.0f64;
        value_factor /= 2.0f64.powi(octaves) - 1.0;
        let mut layers = Vec::with_capacity(octaves as usize);
        for _ in (0..octaves).rev() {
            let noise = SmearedPerlinNoise::new(random, smear_scale_y * factor);
            layers.push(NoiseLayer {
                noise: LayerNoise::Smeared(noise),
                frequency: factor,
                amplitude: value_factor as f32,
            });
            factor /= 2.0;
            value_factor *= 2.0;
        }
        NoiseStack { layers }
    }

    pub fn get(&self, x: f64, y: f64, z: f64) -> f32 {
        let main = self
            .main_noise
            .get(x * self.main_xz_scale, y * self.main_y_scale, z * self.main_xz_scale)
            + 0.5f32;
        let alpha = main.clamp(0.0, 1.0);
        let min_limit = self
            .min_limit_noise
            .get(x * self.xz_multiplier, y * self.y_multiplier, z * self.xz_multiplier);
        let max_limit = self
            .max_limit_noise
            .get(x * self.xz_multiplier, y * self.y_multiplier, z * self.xz_multiplier);
        if alpha == 0.0 {
            min_limit
        } else if alpha == 1.0 {
            max_limit
        } else {
            lerp(alpha, min_limit, max_limit)
        }
    }

    pub fn sample_volume(&self, output: &mut DensityBuffer, volume: &Volume) {
        let n = volume.size();
        let mut main_buf = DensityBuffer::new(n);
        self.main_noise.add_to_volume(
            &mut main_buf,
            volume,
            self.main_xz_scale,
            self.main_y_scale,
            1.0f32,
        );
        let mut min_buf = DensityBuffer::new(n);
        self.min_limit_noise.add_to_volume(
            &mut min_buf,
            volume,
            self.xz_multiplier,
            self.y_multiplier,
            1.0f32,
        );
        let mut max_buf = DensityBuffer::new(n);
        self.max_limit_noise.add_to_volume(
            &mut max_buf,
            volume,
            self.xz_multiplier,
            self.y_multiplier,
            1.0f32,
        );
        for i in 0..n {
            let alpha = (main_buf.get(i) + 0.5f32).clamp(0.0, 1.0);
            let min_limit = min_buf.get(i);
            let max_limit = max_buf.get(i);
            let value = if alpha == 0.0 {
                min_limit
            } else if alpha == 1.0 {
                max_limit
            } else {
                lerp(alpha, min_limit, max_limit)
            };
            output.set(i, value);
        }
    }
}

/// Noise sampler context: owns the lazily created noise instances.
pub struct NoiseSamplerSet {
    /// Noise instances indexed by their canonical name (`minecraft:<name>`).
    instances: std::collections::HashMap<String, NoiseStack>,
    /// Compiled blended-noise instances, also keyed by canonical name.
    blended: std::collections::HashMap<String, BlendedNoise>,
}

impl NoiseSamplerSet {
    pub fn empty() -> Self {
        NoiseSamplerSet {
            instances: std::collections::HashMap::new(),
            blended: std::collections::HashMap::new(),
        }
    }

    pub fn insert(&mut self, name: String, noise: NoiseStack) {
        self.instances.insert(name, noise);
    }

    pub fn insert_blended(&mut self, name: String, noise: BlendedNoise) {
        self.blended.insert(name, noise);
    }

    pub fn get(&self, name: &str) -> &NoiseStack {
        self.instances.get(name).unwrap_or_else(|| panic!("unknown noise {name}"))
    }

    pub fn get_blended(&self, name: &str) -> &BlendedNoise {
        self.blended.get(name).unwrap_or_else(|| panic!("unknown blended noise {name}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vanilla::data;
    use crate::vanilla::rng::worldgen_root;

    fn normal_noise(name: &str) -> NoiseStack {
        let mut root = worldgen_root(12345);
        let mut random = root.from_hash_of(&format!("minecraft:{name}"));
        let value = data::parse(data::noise_json(name).expect("embedded noise"));
        NormalNoise::new(parse_normal_noise_parameters(&value)).create(&mut random)
    }

    #[test]
    fn normal_noise_matches_vanilla_26_3() {
        let noise = normal_noise("temperature");
        let samples = [
            (noise.get(12.25, 34.5, -7.75), -0.0320772380f32),
            (noise.get(0.0, 0.0, 0.0), -0.0247344710f32),
            (noise.get(-1000.125, 64.0, 2500.5), 0.0346867591f32),
        ];
        for (got, want) in samples {
            assert!((got - want).abs() < 1e-7, "got {got} want {want}");
        }
        let cave = normal_noise("cave_cheese");
        assert!((cave.get(12.25, 34.5, -7.75) - 0.723529458).abs() < 1e-7);
    }

    #[test]
    fn blended_noise_is_deterministic_and_position_dependent() {
        let mut root = worldgen_root(12345);
        let mut random = root.from_hash_of("minecraft:terrain");
        let a = BlendedNoise::new(0.25, 0.125, 80.0, 160.0, 8.0, &mut random);
        let mut root = worldgen_root(12345);
        let mut random = root.from_hash_of("minecraft:terrain");
        let b = BlendedNoise::new(0.25, 0.125, 80.0, 160.0, 8.0, &mut random);
        let points = [(1.5, 70.25, -3.75), (0.0, 0.0, 0.0), (-123.25, -40.5, 987.125)];
        let mut values = Vec::new();
        for (x, y, z) in points {
            let va = a.get(x, y, z);
            let vb = b.get(x, y, z);
            assert_eq!(va, vb, "blended noise must be deterministic at {x},{y},{z}");
            assert!(va.is_finite(), "blended noise must be finite at {x},{y},{z}");
            values.push(va);
        }
        assert!(
            values.iter().any(|&v| (v - values[0]).abs() > 1.0e-4),
            "blended noise must vary with position: {values:?}"
        );
    }
}
