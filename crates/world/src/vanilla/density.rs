//! Vanilla 26.3 density-function graph (the overworld noise router).
//!
//! The embedded official JSON files are parsed into a flat arena. Sampling
//! mirrors the vanilla `DensitySampler` contract: scalar `sampleValue` and
//! volume `sampleVolume` paths both exist because a few nodes (notably
//! `noise` with volume-aware Perlin evaluation and `interpolated`) differ in
//! floating-point rounding between the two paths.

use std::collections::HashMap;

use serde_json::Value;

use super::data;
use super::noise::{
    parse_normal_noise_parameters, BlendedNoise, NoiseStack, NormalNoise,
};
use super::rng::{worldgen_root, XoshiroPositionalRandomFactory};
use super::volume::{floor_div, floor_i32, floor_mod, DensityBuffer, Volume};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    X,
    Y,
    Z,
}

#[derive(Clone, Debug)]
pub enum Spline {
    Constant(f32),
    Multipoint {
        coordinate: usize,
        locations: Vec<f32>,
        derivatives: Vec<f32>,
        values: Vec<Spline>,
    },
}

impl Spline {
    fn sample_scalar(&self, wg: &Worldgen, x: i32, y: i32, z: i32) -> f32 {
        match self {
            Spline::Constant(v) => *v,
            Spline::Multipoint { coordinate, .. } => {
                let input = wg.sample(*coordinate, x, y, z);
                sample_multipoint(self, input, |s, c| s.sample_scalar(wg, x, y, z))
            }
        }
    }

    fn collect_coordinates(&self, out: &mut Vec<usize>) {
        if let Spline::Multipoint { coordinate, values, .. } = self {
            if !out.contains(coordinate) {
                out.push(*coordinate);
            }
            for v in values {
                v.collect_coordinates(out);
            }
        }
    }
}

fn binary_search(from: usize, to: usize, cond: impl Fn(usize) -> bool) -> usize {
    let mut from = from;
    let mut len = to - from;
    while len > 0 {
        let half = len / 2;
        let middle = from + half;
        if cond(middle) {
            len = half;
        } else {
            from = middle + 1;
            len -= half + 1;
        }
    }
    from
}

fn linear_extend(input: f32, locations: &[f32], value: f32, derivatives: &[f32], index: usize) -> f32 {
    let derivative = derivatives[index];
    if derivative == 0.0 {
        value
    } else {
        value + derivative * (input - locations[index])
    }
}

fn sample_multipoint<'a>(
    spline: &'a Spline,
    input: f32,
    mut sample_child: impl FnMut(&'a Spline, usize) -> f32,
) -> f32 {
    let Spline::Multipoint { locations, derivatives, values, .. } = spline else {
        return match spline {
            Spline::Constant(v) => *v,
            _ => unreachable!(),
        };
    };
    // `findIntervalStart` = binarySearch(0, len, |i| input < locations[i]) - 1
    let found = binary_search(0, locations.len(), |i| input < locations[i]);
    let last_index = locations.len() - 1;
    if found == 0 {
        let y = sample_child(&values[0], 0);
        return linear_extend(input, locations, y, derivatives, 0);
    }
    let start = found - 1;
    if start == last_index {
        let y = sample_child(&values[last_index], last_index);
        return linear_extend(input, locations, y, derivatives, last_index);
    }
    let x1 = locations[start];
    let x2 = locations[start + 1];
    let t = (input - x1) / (x2 - x1);
    let y1 = sample_child(&values[start], start);
    let y2 = sample_child(&values[start + 1], start + 1);
    let d1 = derivatives[start];
    let d2 = derivatives[start + 1];
    let a = d1 * (x2 - x1) - (y2 - y1);
    let b = -d2 * (x2 - x1) + (y2 - y1);
    let alpha = t;
    let p0 = y1;
    let p1 = y2;
    let base = p0 + alpha * (p1 - p0);
    base + t * (1.0f32 - t) * (a + t * (b - a))
}

// For buffered spline evaluation the child index is the volume index.
impl Spline {
    fn sample_buffered_at(
        &self,
        coords: &HashMap<usize, DensityBuffer>,
        index: usize,
    ) -> f32 {
        match self {
            Spline::Constant(v) => *v,
            Spline::Multipoint { coordinate, locations, derivatives, values } => {
                let input = coords[coordinate].get(index);
                let mut sample_child = |child: &Spline, _which: usize| -> f32 {
                    child.sample_buffered_at(coords, index)
                };
                let _ = (locations, derivatives, values);
                sample_multipoint(self, input, |child, _which| sample_child(child, 0))
            }
        }
    }
}

#[derive(Clone, Debug)]
pub enum DfNode {
    Constant(f32),
    Add(usize, usize),
    Mul(usize, usize),
    Min(usize, usize),
    Max(usize, usize),
    Sub(usize, usize),
    Div(usize, usize),
    Abs(usize),
    Square(usize),
    Cube(usize),
    HalfNegative(usize),
    QuarterNegative(usize),
    Squeeze(usize),
    Clamp { input: usize, min: f32, max: f32 },
    Lerp { alpha: usize, first: usize, second: usize },
    RangeChoice {
        input: usize,
        min_inclusive: f32,
        max_exclusive: f32,
        when_in_range: usize,
        when_out_of_range: usize,
    },
    Gradient {
        axis: Axis,
        from_coordinate: i32,
        min_coordinate: i32,
        max_coordinate: i32,
        from_value: f32,
        coordinate_factor: f32,
    },
    Noise {
        noise: usize,
        xz_scale: f64,
        y_scale: f64,
        shift_x: Option<usize>,
        shift_y: Option<usize>,
        shift_z: Option<usize>,
    },
    ShiftA { noise: usize },
    ShiftB { noise: usize },
    OldBlendedNoise { index: usize },
    IntervalSelect {
        input: usize,
        thresholds: Vec<f32>,
        functions: Vec<usize>,
    },
    Spline(Box<Spline>),
    Cache(usize),
    Interpolated { input: usize, cell_size_xz: i32, cell_size_y: i32 },
    BlendDensity(usize),
    Beardifier,
    BlendAlpha,
    BlendOffset,
    FindTopSurface {
        density: usize,
        upper_bound: usize,
        lower_bound: i32,
        cell_height: i32,
    },
}

#[derive(Clone, Copy, Debug)]
pub struct RouterIds {
    pub final_density: usize,
    pub temperature: usize,
    pub vegetation: usize,
    pub continents: usize,
    pub erosion: usize,
    pub depth: usize,
    pub ridges: usize,
    pub chunk_surface_level: usize,
}

#[derive(Clone, Copy, Debug)]
pub struct AquiferIds {
    pub barrier: usize,
    pub exclusion: usize,
    pub fluid_level_floodedness: usize,
    pub fluid_level_spread: usize,
    pub lava: usize,
    pub surface_level: usize,
}

/// Compiled overworld noise router for one seed.
pub struct Worldgen {
    pub seed: i64,
    pub nodes: Vec<DfNode>,
    pub noise_stacks: Vec<NoiseStack>,
    pub blended_noises: Vec<BlendedNoise>,
    pub router: RouterIds,
    pub aquifer: AquiferIds,
    pub sea_level: i32,
    pub min_y: i32,
    pub height: i32,
    pub root: XoshiroPositionalRandomFactory,
}

struct Builder {
    root: XoshiroPositionalRandomFactory,
    nodes: Vec<DfNode>,
    memo: HashMap<String, usize>,
    in_progress: Vec<String>,
    noise_memo: HashMap<String, usize>,
    noise_stacks: Vec<NoiseStack>,
    blended_noises: Vec<BlendedNoise>,
}

impl Builder {
    fn add(&mut self, node: DfNode) -> usize {
        self.nodes.push(node);
        self.nodes.len() - 1
    }

    fn noise_index(&mut self, raw_name: &str) -> usize {
        let path = raw_name.strip_prefix("minecraft:").unwrap_or(raw_name).to_string();
        if let Some(&idx) = self.noise_memo.get(&path) {
            return idx;
        }
        let json = data::noise_json(&path)
            .unwrap_or_else(|| panic!("missing embedded noise {path}"));
        let value = data::parse(json);
        let params = parse_normal_noise_parameters(&value);
        let normal = NormalNoise::new(params);
        let mut random = self.root.from_hash_of(&format!("minecraft:{path}"));
        let stack = normal.create(&mut random);
        self.noise_stacks.push(stack);
        let idx = self.noise_stacks.len() - 1;
        self.noise_memo.insert(path, idx);
        idx
    }

    fn parse_named(&mut self, raw: &str) -> usize {
        let name = raw.strip_prefix("minecraft:").unwrap_or(raw).to_string();
        if let Some(&idx) = self.memo.get(&name) {
            return idx;
        }
        assert!(
            !self.in_progress.iter().any(|n| n == &name),
            "cyclic density function reference {name}"
        );
        self.in_progress.push(name.clone());
        let json = data::density_function_json(&name);
        let value = data::parse(json);
        let idx = self.parse_value(&value);
        self.in_progress.pop();
        self.memo.insert(name, idx);
        idx
    }

    fn parse_value(&mut self, value: &Value) -> usize {
        if let Some(num) = value.as_f64() {
            return self.add(DfNode::Constant(num as f32));
        }
        if let Some(name) = value.as_str() {
            return self.parse_named(name);
        }
        let obj = value.as_object().expect("density function must be number, string or object");
        let ty = obj
            .get("type")
            .and_then(|v| v.as_str())
            .expect("density function type")
            .strip_prefix("minecraft:")
            .unwrap_or("");
        let child = |b: &mut Builder, key: &str| -> usize {
            b.parse_value(obj.get(key).unwrap_or_else(|| panic!("missing {key} in {ty}")))
        };
        match ty {
            "add" => {
                let l = child(self, "left");
                let r = child(self, "right");
                self.add(DfNode::Add(l, r))
            }
            "mul" => {
                let l = child(self, "left");
                let r = child(self, "right");
                self.add(DfNode::Mul(l, r))
            }
            "min" => {
                let l = child(self, "left");
                let r = child(self, "right");
                self.add(DfNode::Min(l, r))
            }
            "max" => {
                let l = child(self, "left");
                let r = child(self, "right");
                self.add(DfNode::Max(l, r))
            }
            "sub" => {
                let l = child(self, "left");
                let r = child(self, "right");
                self.add(DfNode::Sub(l, r))
            }
            "div" => {
                let l = child(self, "left");
                let r = child(self, "right");
                self.add(DfNode::Div(l, r))
            }
            "abs" => {
                let i = child(self, "input");
                self.add(DfNode::Abs(i))
            }
            "square" => {
                let i = child(self, "input");
                self.add(DfNode::Square(i))
            }
            "cube" => {
                let i = child(self, "input");
                self.add(DfNode::Cube(i))
            }
            "half_negative" => {
                let i = child(self, "input");
                self.add(DfNode::HalfNegative(i))
            }
            "quarter_negative" => {
                let i = child(self, "input");
                self.add(DfNode::QuarterNegative(i))
            }
            "squeeze" => {
                let i = child(self, "input");
                self.add(DfNode::Squeeze(i))
            }
            "clamp" => {
                let input = child(self, "input");
                let min = obj["min"].as_f64().expect("clamp min") as f32;
                let max = obj["max"].as_f64().expect("clamp max") as f32;
                self.add(DfNode::Clamp { input, min, max })
            }
            "lerp" => {
                let alpha = child(self, "alpha");
                let first = child(self, "first");
                let second = child(self, "second");
                self.add(DfNode::Lerp { alpha, first, second })
            }
            "range_choice" => {
                let input = child(self, "input");
                let min_inclusive = obj["min_inclusive"].as_f64().expect("min_inclusive") as f32;
                let max_exclusive = obj["max_exclusive"].as_f64().expect("max_exclusive") as f32;
                let when_in_range = child(self, "when_in_range");
                let when_out_of_range = child(self, "when_out_of_range");
                self.add(DfNode::RangeChoice {
                    input,
                    min_inclusive,
                    max_exclusive,
                    when_in_range,
                    when_out_of_range,
                })
            }
            "gradient" => {
                let axis = match obj.get("axis").and_then(|v| v.as_str()).unwrap_or("") {
                    "x" => Axis::X,
                    "y" => Axis::Y,
                    "z" => Axis::Z,
                    other => panic!("unknown gradient axis {other}"),
                };
                let tiling = obj.get("tiling").and_then(|v| v.as_str()).unwrap_or("clamp_to_edge");
                assert_eq!(tiling, "clamp_to_edge", "unsupported gradient tiling {tiling}");
                let from_coordinate = obj["from_coordinate"].as_i64().expect("from_coordinate") as i32;
                let to_coordinate = obj["to_coordinate"].as_i64().expect("to_coordinate") as i32;
                let from_value = obj["from_value"].as_f64().expect("from_value") as f32;
                let to_value = obj["to_value"].as_f64().expect("to_value") as f32;
                let coordinate_range = to_coordinate - from_coordinate;
                let coordinate_factor = (to_value - from_value) / coordinate_range as f32;
                self.add(DfNode::Gradient {
                    axis,
                    from_coordinate,
                    min_coordinate: from_coordinate.min(to_coordinate),
                    max_coordinate: from_coordinate.max(to_coordinate),
                    from_value,
                    coordinate_factor,
                })
            }
            "noise" => {
                let noise_name = obj.get("noise").and_then(|v| v.as_str()).expect("noise name");
                let noise = self.noise_index(noise_name);
                let xz_scale = obj.get("xz_scale").and_then(|v| v.as_f64()).unwrap_or(1.0);
                let y_scale = obj.get("y_scale").and_then(|v| v.as_f64()).unwrap_or(1.0);
                let shift_x = obj.get("shift_x").map(|v| self.parse_value(v));
                let shift_y = obj.get("shift_y").map(|v| self.parse_value(v));
                let shift_z = obj.get("shift_z").map(|v| self.parse_value(v));
                self.add(DfNode::Noise { noise, xz_scale, y_scale, shift_x, shift_y, shift_z })
            }
            "shift_a" => {
                let noise_name = obj.get("noise").and_then(|v| v.as_str()).expect("shift_a noise");
                let noise = self.noise_index(noise_name);
                self.add(DfNode::ShiftA { noise })
            }
            "shift_b" => {
                let noise_name = obj.get("noise").and_then(|v| v.as_str()).expect("shift_b noise");
                let noise = self.noise_index(noise_name);
                self.add(DfNode::ShiftB { noise })
            }
            "old_blended_noise" => {
                let xz_scale = obj["xz_scale"].as_f64().expect("xz_scale");
                let y_scale = obj["y_scale"].as_f64().expect("y_scale");
                let xz_factor = obj["xz_factor"].as_f64().expect("xz_factor");
                let y_factor = obj["y_factor"].as_f64().expect("y_factor");
                let smear = obj["smear_scale_multiplier"].as_f64().expect("smear_scale_multiplier");
                let mut random = self.root.from_hash_of("minecraft:terrain");
                let blended = BlendedNoise::new(
                    xz_scale, y_scale, xz_factor, y_factor, smear, &mut random,
                );
                self.blended_noises.push(blended);
                let index = self.blended_noises.len() - 1;
                self.add(DfNode::OldBlendedNoise { index })
            }
            "interval_select" => {
                let input = child(self, "input");
                let thresholds = obj["thresholds"]
                    .as_array()
                    .expect("thresholds")
                    .iter()
                    .map(|v| v.as_f64().expect("threshold") as f32)
                    .collect();
                let functions = obj["functions"]
                    .as_array()
                    .expect("functions")
                    .iter()
                    .map(|v| self.parse_value(v))
                    .collect();
                self.add(DfNode::IntervalSelect { input, thresholds, functions })
            }
            "spline" => {
                let spline = self.parse_spline(&obj["spline"]);
                self.add(DfNode::Spline(Box::new(spline)))
            }
            "cache" => {
                let input = child(self, "input");
                self.add(DfNode::Cache(input))
            }
            "interpolated" => {
                let input = child(self, "input");
                let cell_size_xz = obj["cell_size_xz"].as_i64().expect("cell_size_xz") as i32;
                let cell_size_y = obj["cell_size_y"].as_i64().expect("cell_size_y") as i32;
                self.add(DfNode::Interpolated { input, cell_size_xz, cell_size_y })
            }
            "blend_density" => {
                let input = child(self, "input");
                self.add(DfNode::BlendDensity(input))
            }
            "blend_alpha" => self.add(DfNode::BlendAlpha),
            "blend_offset" => self.add(DfNode::BlendOffset),
            "beardifier" => self.add(DfNode::Beardifier),
            "find_top_surface" => {
                let density = child(self, "density");
                let upper_bound = child(self, "upper_bound");
                let lower_bound = obj["lower_bound"].as_i64().expect("lower_bound") as i32;
                let cell_height = obj["cell_height"].as_i64().expect("cell_height") as i32;
                self.add(DfNode::FindTopSurface { density, upper_bound, lower_bound, cell_height })
            }
            other => panic!("unsupported density function type {other}"),
        }
    }

    fn parse_spline(&mut self, value: &Value) -> Spline {
        if let Some(num) = value.as_f64() {
            return Spline::Constant(num as f32);
        }
        let obj = value.as_object().expect("spline must be number or object");
        let coordinate = self.parse_value(obj.get("coordinate").expect("spline coordinate"));
        let points = obj.get("points").and_then(|v| v.as_array()).expect("spline points");
        let mut locations = Vec::with_capacity(points.len());
        let mut derivatives = Vec::with_capacity(points.len());
        let mut values = Vec::with_capacity(points.len());
        for p in points {
            locations.push(p["location"].as_f64().expect("location") as f32);
            derivatives.push(p["derivative"].as_f64().expect("derivative") as f32);
            values.push(self.parse_spline(&p["value"]));
        }
        Spline::Multipoint { coordinate, locations, derivatives, values }
    }
}

impl Worldgen {
    pub fn new(seed: i64) -> Self {
        let root = worldgen_root(seed);
        let settings = data::parse(data::OVERWORLD_SETTINGS);
        let mut b = Builder {
            root: root.clone(),
            nodes: Vec::new(),
            memo: HashMap::new(),
            in_progress: Vec::new(),
            noise_memo: HashMap::new(),
            noise_stacks: Vec::new(),
            blended_noises: Vec::new(),
        };
        let router_json = &settings["noise_router"];
        let router = RouterIds {
            final_density: b.parse_value(&router_json["final_density"]),
            temperature: b.parse_value(&router_json["temperature"]),
            vegetation: b.parse_value(&router_json["vegetation"]),
            continents: b.parse_value(&router_json["continents"]),
            erosion: b.parse_value(&router_json["erosion"]),
            depth: b.parse_value(&router_json["depth"]),
            ridges: b.parse_value(&router_json["ridges"]),
            chunk_surface_level: b.parse_value(&router_json["chunk_surface_level"]),
        };
        let aq = &settings["aquifers"];
        let aquifer = AquiferIds {
            barrier: b.parse_value(&aq["barrier"]),
            exclusion: b.parse_value(&aq["exclusion"]),
            fluid_level_floodedness: b.parse_value(&aq["fluid_level_floodedness"]),
            fluid_level_spread: b.parse_value(&aq["fluid_level_spread"]),
            lava: b.parse_value(&aq["lava"]),
            surface_level: b.parse_value(&aq["surface_level"]),
        };
        let min_y = settings["noise"]["min_y"].as_i64().expect("min_y") as i32;
        let height = settings["noise"]["height"].as_i64().expect("height") as i32;
        let sea_level = settings["sea_level"].as_i64().expect("sea_level") as i32;
        Worldgen {
            seed,
            nodes: b.nodes,
            noise_stacks: b.noise_stacks,
            blended_noises: b.blended_noises,
            router,
            aquifer,
            sea_level,
            min_y,
            height,
            root,
        }
    }

    #[inline]
    fn noise_get(&self, noise: usize, x: f64, y: f64, z: f64) -> f32 {
        self.noise_stacks[noise].get(x, y, z)
    }

    pub fn sample(&self, id: usize, x: i32, y: i32, z: i32) -> f32 {
        match &self.nodes[id] {
            DfNode::Constant(v) => *v,
            DfNode::Add(l, r) => self.sample(*l, x, y, z) + self.sample(*r, x, y, z),
            DfNode::Mul(l, r) => {
                let left = self.sample(*l, x, y, z);
                if left == 0.0 {
                    0.0
                } else {
                    left * self.sample(*r, x, y, z)
                }
            }
            DfNode::Min(l, r) => self.sample(*l, x, y, z).min(self.sample(*r, x, y, z)),
            DfNode::Max(l, r) => self.sample(*l, x, y, z).max(self.sample(*r, x, y, z)),
            DfNode::Sub(l, r) => self.sample(*l, x, y, z) - self.sample(*r, x, y, z),
            DfNode::Div(l, r) => {
                let left = self.sample(*l, x, y, z);
                if left == 0.0 {
                    0.0
                } else {
                    left / self.sample(*r, x, y, z)
                }
            }
            DfNode::Abs(i) => self.sample(*i, x, y, z).abs(),
            DfNode::Square(i) => {
                let v = self.sample(*i, x, y, z);
                v * v
            }
            DfNode::Cube(i) => {
                let v = self.sample(*i, x, y, z);
                v * v * v
            }
            DfNode::HalfNegative(i) => {
                let v = self.sample(*i, x, y, z);
                if v > 0.0 {
                    v
                } else {
                    v * 0.5f32
                }
            }
            DfNode::QuarterNegative(i) => {
                let v = self.sample(*i, x, y, z);
                if v > 0.0 {
                    v
                } else {
                    v * 0.25f32
                }
            }
            DfNode::Squeeze(i) => {
                let v = self.sample(*i, x, y, z).clamp(-1.0, 1.0);
                v / 2.0 - (v * v * v) / 24.0
            }
            DfNode::Clamp { input, min, max } => self.sample(*input, x, y, z).clamp(*min, *max),
            DfNode::Lerp { alpha, first, second } => {
                let a = self.sample(*alpha, x, y, z);
                if a == 0.0 {
                    return self.sample(*first, x, y, z);
                }
                if a == 1.0 {
                    return self.sample(*second, x, y, z);
                }
                let f = self.sample(*first, x, y, z);
                let s = self.sample(*second, x, y, z);
                f + a * (s - f)
            }
            DfNode::RangeChoice {
                input,
                min_inclusive,
                max_exclusive,
                when_in_range,
                when_out_of_range,
            } => {
                let value = self.sample(*input, x, y, z);
                if value >= *min_inclusive && value < *max_exclusive {
                    self.sample(*when_in_range, x, y, z)
                } else {
                    self.sample(*when_out_of_range, x, y, z)
                }
            }
            DfNode::Gradient {
                axis,
                from_coordinate,
                min_coordinate,
                max_coordinate,
                from_value,
                coordinate_factor,
            } => {
                let coord = match axis {
                    Axis::X => x,
                    Axis::Y => y,
                    Axis::Z => z,
                };
                let relative = coord.clamp(*min_coordinate, *max_coordinate) - from_coordinate;
                from_value + relative as f32 * coordinate_factor
            }
            DfNode::Noise { noise, xz_scale, y_scale, shift_x, shift_y, shift_z } => {
                let sx = shift_x.map(|s| self.sample(s, x, y, z) as f64).unwrap_or(0.0);
                let sy = shift_y.map(|s| self.sample(s, x, y, z) as f64).unwrap_or(0.0);
                let sz = shift_z.map(|s| self.sample(s, x, y, z) as f64).unwrap_or(0.0);
                let nx = x as f64 * xz_scale + sx;
                let ny = y as f64 * y_scale + sy;
                let nz = z as f64 * xz_scale + sz;
                self.noise_get(*noise, nx, ny, nz)
            }
            DfNode::ShiftA { noise } => self.noise_get(*noise, x as f64 * 0.25, 0.0, z as f64 * 0.25) * 4.0,
            DfNode::ShiftB { noise } => {
                self.noise_get(*noise, z as f64 * 0.25, x as f64 * 0.25, 0.0) * 4.0
            }
            DfNode::OldBlendedNoise { index } => {
                self.blended_noises[*index].get(x as f64, y as f64, z as f64)
            }
            DfNode::IntervalSelect { input, thresholds, functions } => {
                let value = self.sample(*input, x, y, z);
                let mut chosen = functions.len() - 1;
                for (i, threshold) in thresholds.iter().enumerate() {
                    if value < *threshold {
                        chosen = i;
                        break;
                    }
                }
                self.sample(functions[chosen], x, y, z)
            }
            DfNode::Spline(spline) => spline.sample_scalar(self, x, y, z),
            DfNode::Cache(input) | DfNode::BlendDensity(input) => self.sample(*input, x, y, z),
            DfNode::Beardifier => 0.0,
            DfNode::BlendAlpha => 1.0,
            DfNode::BlendOffset => 0.0,
            DfNode::Interpolated { input, cell_size_xz, cell_size_y } => {
                let x_in = floor_mod(x, *cell_size_xz);
                let y_in = floor_mod(y, *cell_size_y);
                let z_in = floor_mod(z, *cell_size_xz);
                if x_in == 0 && y_in == 0 && z_in == 0 {
                    return self.sample(*input, x, y, z);
                }
                let volume = Volume::with_steps(
                    2,
                    2,
                    2,
                    x - x_in,
                    y - y_in,
                    z - z_in,
                    *cell_size_xz,
                    *cell_size_y,
                    *cell_size_xz,
                );
                let mut buffer = DensityBuffer::new(volume.size());
                self.sample_volume(*input, &mut buffer, &volume);
                let get = |xi: usize, yi: usize, zi: usize| buffer.get(volume.index(xi, yi, zi));
                vanilla_lerp3(
                    x_in as f32 / *cell_size_xz as f32,
                    y_in as f32 / *cell_size_y as f32,
                    z_in as f32 / *cell_size_xz as f32,
                    get(0, 0, 0),
                    get(1, 0, 0),
                    get(0, 1, 0),
                    get(1, 1, 0),
                    get(0, 0, 1),
                    get(1, 0, 1),
                    get(0, 1, 1),
                    get(1, 1, 1),
                )
            }
            DfNode::FindTopSurface { density, upper_bound, lower_bound, cell_height } => {
                // Wrapped in SliceFunction.YSampler(0): Y is fixed to 0.
                self.find_top_surface(*density, *upper_bound, *lower_bound, *cell_height, x, z)
            }
        }
    }

    fn find_top_surface(
        &self,
        density: usize,
        upper_bound: usize,
        lower_bound: i32,
        cell_height: i32,
        x: i32,
        z: i32,
    ) -> f32 {
        let upper = self.sample(upper_bound, x, 0, z);
        let top_y = (upper / cell_height as f32).floor() as i32 * cell_height;
        if top_y <= lower_bound {
            return lower_bound as f32;
        }
        let mut probe = top_y;
        while probe >= lower_bound {
            if self.sample(density, x, probe, z) > 0.0 {
                return probe as f32;
            }
            probe -= cell_height;
        }
        lower_bound as f32
    }

    pub fn sample_volume(&self, id: usize, out: &mut DensityBuffer, volume: &Volume) {
        let n = volume.size();
        match &self.nodes[id] {
            DfNode::Constant(v) => out.fill(*v),
            DfNode::Add(l, r) | DfNode::Mul(l, r) | DfNode::Min(l, r) | DfNode::Max(l, r)
            | DfNode::Sub(l, r) | DfNode::Div(l, r) => {
                self.sample_volume(*l, out, volume);
                let mut right = DensityBuffer::new(n);
                self.sample_volume(*r, &mut right, volume);
                for i in 0..n {
                    let a = out.get(i);
                    let b = right.get(i);
                    let value = match &self.nodes[id] {
                        DfNode::Add(_, _) => a + b,
                        DfNode::Mul(_, _) => {
                            if a == 0.0 {
                                0.0
                            } else {
                                a * b
                            }
                        }
                        DfNode::Min(_, _) => a.min(b),
                        DfNode::Max(_, _) => a.max(b),
                        DfNode::Sub(_, _) => a - b,
                        DfNode::Div(_, _) => {
                            if a == 0.0 {
                                0.0
                            } else {
                                a / b
                            }
                        }
                        _ => unreachable!(),
                    };
                    out.set(i, value);
                }
            }
            DfNode::Abs(i) => {
                self.sample_volume(*i, out, volume);
                for v in out.values.iter_mut() {
                    *v = v.abs();
                }
            }
            DfNode::Square(i) => {
                self.sample_volume(*i, out, volume);
                for v in out.values.iter_mut() {
                    *v = *v * *v;
                }
            }
            DfNode::Cube(i) => {
                self.sample_volume(*i, out, volume);
                for v in out.values.iter_mut() {
                    *v = *v * *v * *v;
                }
            }
            DfNode::HalfNegative(i) => {
                self.sample_volume(*i, out, volume);
                for v in out.values.iter_mut() {
                    if !(*v > 0.0) {
                        *v *= 0.5f32;
                    }
                }
            }
            DfNode::QuarterNegative(i) => {
                self.sample_volume(*i, out, volume);
                for v in out.values.iter_mut() {
                    if !(*v > 0.0) {
                        *v *= 0.25f32;
                    }
                }
            }
            DfNode::Squeeze(i) => {
                self.sample_volume(*i, out, volume);
                for v in out.values.iter_mut() {
                    let clamped = v.clamp(-1.0, 1.0);
                    *v = clamped / 2.0 - (clamped * clamped * clamped) / 24.0;
                }
            }
            DfNode::Clamp { input, min, max } => {
                self.sample_volume(*input, out, volume);
                for v in out.values.iter_mut() {
                    *v = v.clamp(*min, *max);
                }
            }
            DfNode::Lerp { alpha, first, second } => {
                self.sample_volume(*alpha, out, volume);
                let mut first_buf = DensityBuffer::new(n);
                self.sample_volume(*first, &mut first_buf, volume);
                let mut second_buf = DensityBuffer::new(n);
                self.sample_volume(*second, &mut second_buf, volume);
                for i in 0..n {
                    let a = out.get(i);
                    let f = first_buf.get(i);
                    let s = second_buf.get(i);
                    let value = if a == 0.0 {
                        f
                    } else if a == 1.0 {
                        s
                    } else {
                        f + a * (s - f)
                    };
                    out.set(i, value);
                }
            }
            DfNode::RangeChoice {
                input,
                min_inclusive,
                max_exclusive,
                when_in_range,
                when_out_of_range,
            } => {
                let mut input_buf = DensityBuffer::new(n);
                self.sample_volume(*input, &mut input_buf, volume);
                let mut in_buf = DensityBuffer::new(n);
                self.sample_volume(*when_in_range, &mut in_buf, volume);
                let mut out_buf = DensityBuffer::new(n);
                self.sample_volume(*when_out_of_range, &mut out_buf, volume);
                for i in 0..n {
                    let v = input_buf.get(i);
                    let chosen = if v >= *min_inclusive && v < *max_exclusive {
                        in_buf.get(i)
                    } else {
                        out_buf.get(i)
                    };
                    out.set(i, chosen);
                }
            }
            DfNode::Gradient { .. } => {
                let node = &self.nodes[id];
                if let DfNode::Gradient {
                    axis,
                    from_coordinate,
                    min_coordinate,
                    max_coordinate,
                    from_value,
                    coordinate_factor,
                } = node
                {
                    let mut index = 0;
                    for iz in 0..volume.size_z {
                        let z = volume.block_z(iz);
                        for ix in 0..volume.size_x {
                            let x = volume.block_x(ix);
                            for iy in 0..volume.size_y {
                                let y = volume.block_y(iy);
                                let coord = match axis {
                                    Axis::X => x,
                                    Axis::Y => y,
                                    Axis::Z => z,
                                };
                                let relative =
                                    coord.clamp(*min_coordinate, *max_coordinate) - from_coordinate;
                                out.set(index, from_value + relative as f32 * coordinate_factor);
                                index += 1;
                            }
                        }
                    }
                }
            }
            DfNode::Noise { noise, xz_scale, y_scale, shift_x, shift_y, shift_z } => {
                if shift_x.is_none() && shift_y.is_none() && shift_z.is_none() {
                    out.fill(0.0);
                    self.noise_stacks[*noise].add_to_volume(
                        out, volume, *xz_scale, *y_scale, 1.0f32,
                    );
                } else {
                    let shift_x_id = shift_x.expect("xz noise must have shift_x");
                    let shift_z_id = shift_z.expect("xz noise must have shift_z");
                    self.sample_volume(shift_x_id, out, volume);
                    let mut shift_z_buf = DensityBuffer::new(n);
                    self.sample_volume(shift_z_id, &mut shift_z_buf, volume);
                    let stack = &self.noise_stacks[*noise];
                    let mut index = 0;
                    for iz in 0..volume.size_z {
                        let base_noise_z = volume.block_z(iz) as f64 * *xz_scale;
                        for ix in 0..volume.size_x {
                            let base_noise_x = volume.block_x(ix) as f64 * *xz_scale;
                            for iy in 0..volume.size_y {
                                let noise_x = base_noise_x + out.get(index) as f64;
                                let noise_y = volume.block_y(iy) as f64 * *y_scale;
                                let noise_z = base_noise_z + shift_z_buf.get(index) as f64;
                                out.set(index, stack.get(noise_x, noise_y, noise_z));
                                index += 1;
                            }
                        }
                    }
                }
            }
            DfNode::ShiftA { noise } => {
                out.fill(0.0);
                self.noise_stacks[*noise].add_to_volume(out, volume, 0.25, 0.0, 1.0f32);
                for v in out.values.iter_mut() {
                    *v *= 4.0f32;
                }
            }
            DfNode::ShiftB { noise } => {
                let transposed = Volume::with_steps(
                    volume.size_z,
                    volume.size_x,
                    1,
                    volume.min_block_z,
                    volume.min_block_x,
                    0,
                    volume.step_z,
                    volume.step_x,
                    1,
                );
                let mut tmp = DensityBuffer::new(transposed.size());
                self.noise_stacks[*noise].add_to_volume(
                    &mut tmp,
                    &transposed,
                    0.25,
                    0.25,
                    4.0f32,
                );
                for iz in 0..volume.size_z {
                    for ix in 0..volume.size_x {
                        let value = tmp.get(transposed.index(iz, ix, 0));
                        for iy in 0..volume.size_y {
                            out.set(volume.index(ix, iy, iz), value);
                        }
                    }
                }
            }
            DfNode::OldBlendedNoise { index } => {
                self.blended_noises[*index].sample_volume(out, volume);
            }
            DfNode::IntervalSelect { input, thresholds, functions } => {
                let mut input_buf = DensityBuffer::new(n);
                self.sample_volume(*input, &mut input_buf, volume);
                let mut buffers: Vec<DensityBuffer> = functions
                    .iter()
                    .map(|&f| {
                        let mut b = DensityBuffer::new(n);
                        self.sample_volume(f, &mut b, volume);
                        b
                    })
                    .collect();
                for i in 0..n {
                    let value = input_buf.get(i);
                    let mut chosen = functions.len() - 1;
                    for (j, threshold) in thresholds.iter().enumerate() {
                        if value < *threshold {
                            chosen = j;
                            break;
                        }
                    }
                    out.set(i, buffers[chosen].get(i));
                }
            }
            DfNode::Spline(spline) => {
                let mut coords = Vec::new();
                spline.collect_coordinates(&mut coords);
                let mut buffers: HashMap<usize, DensityBuffer> = HashMap::new();
                for &coord in &coords {
                    let mut b = DensityBuffer::new(n);
                    self.sample_volume(coord, &mut b, volume);
                    buffers.insert(coord, b);
                }
                for i in 0..n {
                    out.set(i, spline.sample_buffered_at(&buffers, i));
                }
            }
            DfNode::Cache(input) | DfNode::BlendDensity(input) => {
                self.sample_volume(*input, out, volume);
            }
            DfNode::Beardifier => out.fill(0.0),
            DfNode::BlendAlpha => out.fill(1.0),
            DfNode::BlendOffset => out.fill(0.0),
            DfNode::Interpolated { input, cell_size_xz, cell_size_y } => {
                self.sample_interpolated(*input, *cell_size_xz, *cell_size_y, out, volume);
            }
            DfNode::FindTopSurface { density, upper_bound, lower_bound, cell_height } => {
                let mut index = 0;
                for iz in 0..volume.size_z {
                    let z = volume.block_z(iz);
                    for ix in 0..volume.size_x {
                        let x = volume.block_x(ix);
                        let value = self.find_top_surface(
                            *density,
                            *upper_bound,
                            *lower_bound,
                            *cell_height,
                            x,
                            z,
                        );
                        for _ in 0..volume.size_y {
                            out.set(index, value);
                            index += 1;
                        }
                    }
                }
            }
        }
    }

    fn sample_interpolated(
        &self,
        input: usize,
        cell_size_xz: i32,
        cell_size_y: i32,
        out: &mut DensityBuffer,
        volume: &Volume,
    ) {
        let aligned = (volume.step_x == cell_size_xz || volume.size_x == 1)
            && (volume.step_y == cell_size_y || volume.size_y == 1)
            && (volume.step_z == cell_size_xz || volume.size_z == 1)
            && floor_mod(volume.min_block_x, cell_size_xz) == 0
            && floor_mod(volume.min_block_y, cell_size_y) == 0
            && floor_mod(volume.min_block_z, cell_size_xz) == 0;
        if aligned {
            self.sample_volume(input, out, volume);
            return;
        }
        if volume.step_x != 1 || volume.step_y != 1 || volume.step_z != 1 {
            let block_volume = Volume::new(
                volume.size_x * volume.step_x as usize,
                volume.size_y * volume.step_y as usize,
                volume.size_z * volume.step_z as usize,
                volume.min_block_x,
                volume.min_block_y,
                volume.min_block_z,
            );
            let mut block_buffer = DensityBuffer::new(block_volume.size());
            self.sample_interpolated(input, cell_size_xz, cell_size_y, &mut block_buffer, &block_volume);
            for iz in 0..volume.size_z {
                for ix in 0..volume.size_x {
                    for iy in 0..volume.size_y {
                        let value = block_buffer.get(block_volume.index(
                            ix * volume.step_x as usize,
                            iy * volume.step_y as usize,
                            iz * volume.step_z as usize,
                        ));
                        out.set(volume.index(ix, iy, iz), value);
                    }
                }
            }
            return;
        }

        let min_cell_x = floor_div(volume.min_block_x, cell_size_xz);
        let min_cell_y = floor_div(volume.min_block_y, cell_size_y);
        let min_cell_z = floor_div(volume.min_block_z, cell_size_xz);
        let max_cell_x = floor_div(volume.max_block_x(), cell_size_xz);
        let max_cell_y = floor_div(volume.max_block_y(), cell_size_y);
        let max_cell_z = floor_div(volume.max_block_z(), cell_size_xz);
        let cell_count_x = max_cell_x - min_cell_x + 1;
        let cell_count_y = max_cell_y - min_cell_y + 1;
        let cell_count_z = max_cell_z - min_cell_z + 1;
        let size_x = if floor_mod(volume.max_block_x(), cell_size_xz) == 0 {
            cell_count_x
        } else {
            cell_count_x + 1
        };
        let size_y = if floor_mod(volume.max_block_y(), cell_size_y) == 0 {
            cell_count_y
        } else {
            cell_count_y + 1
        };
        let size_z = if floor_mod(volume.max_block_z(), cell_size_xz) == 0 {
            cell_count_z
        } else {
            cell_count_z + 1
        };
        let cell_volume = Volume::with_steps(
            size_x as usize,
            size_y as usize,
            size_z as usize,
            min_cell_x * cell_size_xz,
            min_cell_y * cell_size_y,
            min_cell_z * cell_size_xz,
            cell_size_xz,
            cell_size_y,
            cell_size_xz,
        );
        let mut cell_buffer = DensityBuffer::new(cell_volume.size());
        self.sample_volume(input, &mut cell_buffer, &cell_volume);
        let inv_xz = 1.0f32 / cell_size_xz as f32;
        let inv_y = 1.0f32 / cell_size_y as f32;
        for cell_z in 0..cell_count_z {
            let next_cell_z = (cell_z + 1).min(cell_volume.size_z as i32 - 1);
            for cell_x in 0..cell_count_x {
                let next_cell_x = (cell_x + 1).min(cell_volume.size_x as i32 - 1);
                let read = |cx: i32, cy: i32, cz: i32| {
                    cell_buffer.get(cell_volume.index(cx as usize, cy as usize, cz as usize))
                };
                let mut v000 = read(cell_x, 0, cell_z);
                let mut v100 = read(next_cell_x, 0, cell_z);
                let mut v001 = read(cell_x, 0, next_cell_z);
                let mut v101 = read(next_cell_x, 0, next_cell_z);
                for cell_y in 0..cell_count_y {
                    let next_cell_y = (cell_y + 1).min(cell_volume.size_y as i32 - 1);
                    let v010 = read(cell_x, next_cell_y, cell_z);
                    let v110 = read(next_cell_x, next_cell_y, cell_z);
                    let v011 = read(cell_x, next_cell_y, next_cell_z);
                    let v111 = read(next_cell_x, next_cell_y, next_cell_z);
                    let cell_output_x = cell_volume.block_x(cell_x as usize) - volume.min_block_x;
                    let cell_output_y = cell_volume.block_y(cell_y as usize) - volume.min_block_y;
                    let cell_output_z = cell_volume.block_z(cell_z as usize) - volume.min_block_z;
                    let x0 = 0.max(-cell_output_x);
                    let y0 = 0.max(-cell_output_y);
                    let z0 = 0.max(-cell_output_z);
                    let x1 = cell_size_xz.min(volume.size_x as i32 - cell_output_x) - 1;
                    let y1 = cell_size_y.min(volume.size_y as i32 - cell_output_y) - 1;
                    let z1 = cell_size_xz.min(volume.size_z as i32 - cell_output_z) - 1;
                    for z in z0..=z1 {
                        let output_z = cell_output_z + z;
                        let alpha_z = z as f32 * inv_xz;
                        let v00_ = lerp_f32(alpha_z, v000, v001);
                        let v01_ = lerp_f32(alpha_z, v010, v011);
                        let v10_ = lerp_f32(alpha_z, v100, v101);
                        let v11_ = lerp_f32(alpha_z, v110, v111);
                        for x in x0..=x1 {
                            let output_x = cell_output_x + x;
                            let alpha_x = x as f32 * inv_xz;
                            let v_0_ = lerp_f32(alpha_x, v00_, v10_);
                            let v_1_ = lerp_f32(alpha_x, v01_, v11_);
                            let value_step = (v_1_ - v_0_) * inv_y;
                            let mut value = v_0_ + value_step * y0 as f32;
                            let mut output_index = volume.index(
                                output_x as usize,
                                (cell_output_y + y0) as usize,
                                output_z as usize,
                            );
                            for _ in y0..=y1 {
                                out.set(output_index, value);
                                value += value_step;
                                output_index += 1;
                            }
                        }
                    }
                    v000 = v010;
                    v100 = v110;
                    v001 = v011;
                    v101 = v111;
                }
            }
        }
    }

    /// Runs a full named router function over a volume.
    pub fn sample_named_volume(&self, id: usize, volume: &Volume) -> DensityBuffer {
        let mut buffer = DensityBuffer::new(volume.size());
        self.sample_volume(id, &mut buffer, volume);
        buffer
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_close(got: f32, want: f32, label: &str) {
        let tolerance = 1.0e-6f32 * want.abs().max(1.0);
        assert!(
            (got - want).abs() <= tolerance,
            "{label}: got {got} ({:08x}) want {want} ({:08x})",
            got.to_bits(),
            want.to_bits()
        );
    }

    #[test]
    fn router_scalar_samples_match_vanilla_26_3() {
        let wg = Worldgen::new(12345);
        let temperature = [
            (-0.0215873718f32, (0, 0, 0)),
            (-0.0274365749, (12, 64, -7)),
            (-0.0987319276, (137, 96, 252)),
            (0.124103323, (-529, -31, 301)),
        ];
        for (want, (x, y, z)) in temperature {
            assert_close(wg.sample(wg.router.temperature, x, y, z), want, "temperature");
        }
        let continents = [
            (-0.399123698f32, (0, 0, 0)),
            (-0.380524218, (12, 64, -7)),
            (-0.287205249, (137, 96, 252)),
            (0.279425651, (-529, -31, 301)),
        ];
        for (want, (x, y, z)) in continents {
            assert_close(wg.sample(wg.router.continents, x, y, z), want, "continents");
        }
        let depth = [
            (0.376249969f32, (0, 0, 0)),
            (-0.123750031, (12, 64, -7)),
            (-0.373750031, (137, 96, 252)),
            (1.12398684, (-529, -31, 301)),
        ];
        for (want, (x, y, z)) in depth {
            assert_close(wg.sample(wg.router.depth, x, y, z), want, "depth");
        }
        let ridges = [
            (0.156916246f32, (0, 0, 0)),
            (0.286558300, (12, 64, -7)),
            (0.109951586, (137, 96, 252)),
            (-0.276998341, (-529, -31, 301)),
        ];
        for (want, (x, y, z)) in ridges {
            assert_close(wg.sample(wg.router.ridges, x, y, z), want, "ridges");
        }
        let final_density = [
            (-0.0230753906f32, (0, 0, 0)),
            (-0.117481150, (12, 64, -7)),
            (-0.413447529, (137, 96, 252)),
            (0.125201479, (-529, -31, 301)),
        ];
        for (want, (x, y, z)) in final_density {
            assert_close(wg.sample(wg.router.final_density, x, y, z), want, "final_density");
        }
        let chunk_surface = [
            (32.0f32, (0, 0, 0)),
            (32.0, (12, 64, -7)),
            (32.0, (137, 96, 252)),
            (103.5, (-529, -31, 301)),
        ];
        for (want, (x, y, z)) in chunk_surface {
            assert_close(
                wg.sample(wg.router.chunk_surface_level, x, y, z),
                want,
                "chunk_surface_level",
            );
        }
    }

    #[test]
    fn final_density_volume_matches_vanilla_26_3_bits() {
        let wg = Worldgen::new(12345);
        let volume = Volume::new(16, 384, 16, 0, -64, 0);
        let buffer = wg.sample_named_volume(wg.router.final_density, &volume);
        let checks = [
            (0usize, 0x3d19_872au32),
            (12800, 0xbe20_6d64),
            (98303, 0xbccc_c1e0),
            (58234, 0xbeea_aaab),
        ];
        for (index, want_bits) in checks {
            let got = buffer.get(index);
            assert_eq!(
                got.to_bits(),
                want_bits,
                "index {index}: got {got} want {}",
                f32::from_bits(want_bits)
            );
        }
    }
}

#[inline]
fn lerp_f32(alpha: f32, p0: f32, p1: f32) -> f32 {
    p0 + alpha * (p1 - p0)
}

#[inline]
fn vanilla_lerp3(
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
    let a = lerp_f32(a2, lerp_f32(a1, x000, x100), lerp_f32(a1, x010, x110));
    let b = lerp_f32(a2, lerp_f32(a1, x001, x101), lerp_f32(a1, x011, x111));
    lerp_f32(a3, a, b)
}
