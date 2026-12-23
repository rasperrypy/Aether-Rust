//! Vanilla 26.3 multi-noise biome lookup (`Climate` + `OverworldBiomeBuilder`
//! parameter list extracted from `MultiNoiseBiomeSourceParameterList`),
//! including the R-tree search order used by `Climate.ParameterList`.

use std::collections::HashMap;
use std::sync::OnceLock;

use super::data;
use super::density::Worldgen;
use super::volume::Volume;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TargetPoint {
    pub temperature: i64,
    pub humidity: i64,
    pub continentalness: i64,
    pub erosion: i64,
    pub depth: i64,
    pub weirdness: i64,
}

impl TargetPoint {
    pub fn new(
        temperature: f32,
        humidity: f32,
        continentalness: f32,
        erosion: f32,
        depth: f32,
        weirdness: f32,
    ) -> Self {
        TargetPoint {
            temperature: quantize(temperature),
            humidity: quantize(humidity),
            continentalness: quantize(continentalness),
            erosion: quantize(erosion),
            depth: quantize(depth),
            weirdness: quantize(weirdness),
        }
    }

    fn params(&self) -> [i64; 7] {
        [
            self.temperature,
            self.humidity,
            self.continentalness,
            self.erosion,
            self.depth,
            self.weirdness,
            0,
        ]
    }
}

/// `Climate.quantizeCoord`.
#[inline]
fn quantize(coord: f32) -> i64 {
    (coord * 10000.0f32) as i64
}

struct BiomeEntry {
    biome: u16,
    params: [[i64; 2]; 7],
}

impl BiomeEntry {
    fn fitness(&self, target: &[i64; 7]) -> i64 {
        let mut fitness = 0i64;
        for i in 0..7 {
            let distance = parameter_distance(&self.params[i], target[i]);
            fitness = fitness.wrapping_add(distance.wrapping_mul(distance));
        }
        fitness
    }
}

#[inline]
fn parameter_distance(range: &[i64; 2], target: i64) -> i64 {
    let above = target - range[1];
    let below = range[0] - target;
    if above > 0 {
        above
    } else {
        below.max(0)
    }
}

/// Bounds of a group of leaves (`Parameter.span` over children).
fn bounds_of(entries: &[BiomeEntry], leaves: &[usize]) -> [[i64; 2]; 7] {
    let mut bounds = entries[leaves[0]].params;
    for &leaf in &leaves[1..] {
        for d in 0..7 {
            bounds[d][0] = bounds[d][0].min(entries[leaf].params[d][0]);
            bounds[d][1] = bounds[d][1].max(entries[leaf].params[d][1]);
        }
    }
    bounds
}

fn node_distance(params: &[[i64; 2]; 7], target: &[i64; 7]) -> i64 {
    let mut distance = 0i64;
    for i in 0..7 {
        let d = parameter_distance(&params[i], target[i]);
        distance = distance.wrapping_add(d.wrapping_mul(d));
    }
    distance
}

fn center(range: &[i64; 2]) -> i64 {
    (range[0] + range[1]) / 2
}

fn compare_by_dimension(
    entries: &[BiomeEntry],
    a: &[[i64; 2]; 7],
    b: &[[i64; 2]; 7],
    dimension: usize,
    absolute: bool,
) -> std::cmp::Ordering {
    for offset in 0..7 {
        let d = (dimension + offset) % 7;
        let ca = center(&a[d]);
        let cb = center(&b[d]);
        let ka = if absolute { ca.abs() } else { ca };
        let kb = if absolute { cb.abs() } else { cb };
        match ka.cmp(&kb) {
            std::cmp::Ordering::Equal => continue,
            other => return other,
        }
    }
    let _ = entries;
    std::cmp::Ordering::Equal
}

fn cost(params: &[[i64; 2]; 7]) -> i64 {
    let mut result = 0i64;
    for p in params {
        result += (p[1] - p[0]).abs();
    }
    result
}

/// `RTree.Node` after construction.
enum RNode {
    Leaf(usize),
    Sub { params: [[i64; 2]; 7], children: Vec<RNode> },
}

impl RNode {
    fn params_for_leaf(entries: &[BiomeEntry], leaf: usize) -> [[i64; 2]; 7] {
        entries[leaf].params
    }
}

const CHILDREN_PER_NODE: usize = 19;

fn expected_children_count(node_count: usize) -> usize {
    let mut expected = 1usize;
    while expected * CHILDREN_PER_NODE <= node_count - 1 {
        expected *= CHILDREN_PER_NODE;
    }
    expected
}

fn build_node(entries: &[BiomeEntry], mut leaves: Vec<usize>) -> RNode {
    debug_assert!(!leaves.is_empty());
    if leaves.len() == 1 {
        return RNode::Leaf(leaves[0]);
    }
    if leaves.len() <= CHILDREN_PER_NODE {
        leaves.sort_by(|&a, &b| {
            let pa = &entries[a].params;
            let pb = &entries[b].params;
            let mag_a: i64 = (0..7).map(|d| center(&pa[d]).abs()).sum();
            let mag_b: i64 = (0..7).map(|d| center(&pb[d]).abs()).sum();
            mag_a.cmp(&mag_b)
        });
        return RNode::Sub { params: bounds_of(entries, &leaves), children: leaves.into_iter().map(RNode::Leaf).collect() };
    }
    let expected = expected_children_count(leaves.len());
    let mut min_cost = i64::MAX;
    let mut min_dimension = 0usize;
    let mut min_buckets: Vec<Vec<usize>> = Vec::new();
    for d in 0..7 {
        leaves.sort_by(|&a, &b| {
            compare_by_dimension(entries, &entries[a].params, &entries[b].params, d, false)
        });
        let mut buckets: Vec<Vec<usize>> = Vec::new();
        let mut current: Vec<usize> = Vec::with_capacity(expected);
        for &leaf in &leaves {
            current.push(leaf);
            if current.len() >= expected {
                buckets.push(std::mem::take(&mut current));
            }
        }
        if !current.is_empty() {
            buckets.push(current);
        }
        let mut total_cost = 0i64;
        for bucket in &buckets {
            total_cost += cost(&bounds_of(entries, bucket));
        }
        if min_cost <= total_cost {
            continue;
        }
        min_cost = total_cost;
        min_dimension = d;
        min_buckets = buckets;
    }
    // Sort buckets by absolute center along the best dimension, then build.
    let bucket_params: Vec<[[i64; 2]; 7]> =
        min_buckets.iter().map(|b| bounds_of(entries, b)).collect();
    let mut order: Vec<usize> = (0..min_buckets.len()).collect();
    order.sort_by(|&a, &b| {
        compare_by_dimension(entries, &bucket_params[a], &bucket_params[b], min_dimension, true)
    });
    let mut children = Vec::with_capacity(order.len());
    for i in order {
        let bucket = std::mem::take(&mut min_buckets[i]);
        children.push(build_node(entries, bucket));
    }
    let params = bucket_params.clone().into_iter().next().unwrap_or([[0; 2]; 7]);
    // Bounds over built children equal the bounds over their leaves.
    let mut union = params;
    for child in &children {
        let p = match child {
            RNode::Leaf(i) => entries[*i].params,
            RNode::Sub { params, .. } => *params,
        };
        for d in 0..7 {
            union[d][0] = union[d][0].min(p[d][0]);
            union[d][1] = union[d][1].max(p[d][1]);
        }
    }
    RNode::Sub { params: union, children }
}

fn search_node(
    entries: &[BiomeEntry],
    node: &RNode,
    target: &[i64; 7],
    candidate: Option<usize>,
) -> usize {
    match node {
        RNode::Leaf(i) => *i,
        RNode::Sub { children, .. } => {
            let mut closest = candidate;
            let mut min_distance = match candidate {
                Some(leaf) => entries[leaf].fitness(target),
                None => i64::MAX,
            };
            for child in children {
                let child_distance = match child {
                    RNode::Leaf(i) => node_distance(&entries[*i].params, target),
                    RNode::Sub { params, .. } => node_distance(params, target),
                };
                if min_distance <= child_distance {
                    continue;
                }
                let leaf = search_node(entries, child, target, closest);
                let leaf_distance = match child {
                    RNode::Leaf(i) if *i == leaf => child_distance,
                    _ => entries[leaf].fitness(target),
                };
                if min_distance <= leaf_distance {
                    continue;
                }
                min_distance = leaf_distance;
                closest = Some(leaf);
            }
            closest.expect("RTree subtree must contain a leaf")
        }
    }
}

struct BiomeTable {
    names: Vec<&'static str>,
    entries: Vec<BiomeEntry>,
    root: RNode,
}

static TABLE: OnceLock<BiomeTable> = OnceLock::new();

fn biome_table() -> &'static BiomeTable {
    TABLE.get_or_init(|| {
        let mut names: Vec<&'static str> = Vec::new();
        let mut name_ids: HashMap<&'static str, u16> = HashMap::new();
        let mut entries: Vec<BiomeEntry> = Vec::with_capacity(7600);
        for line in data::BIOME_PARAMETERS.lines() {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let fields: Vec<&str> = line.split('\t').collect();
            assert_eq!(fields.len(), 14, "bad biome parameter line: {line}");
            let name = fields[0];
            let biome = match name_ids.get(name) {
                Some(&id) => id,
                None => {
                    let leaked: &'static str = Box::leak(name.to_string().into_boxed_str());
                    let id = names.len() as u16;
                    names.push(leaked);
                    name_ids.insert(leaked, id);
                    id
                }
            };
            let mut params = [[0i64; 2]; 7];
            for i in 0..6 {
                params[i][0] = fields[1 + i * 2].parse().expect("biome param min");
                params[i][1] = fields[2 + i * 2].parse().expect("biome param max");
            }
            let offset: i64 = fields[13].parse().expect("biome offset");
            params[6] = [offset, offset];
            entries.push(BiomeEntry { biome, params });
        }
        let root = build_node(&entries, (0..entries.len()).collect());
        BiomeTable { names, entries, root }
    })
}

/// Vanilla `Climate.ParameterList.findValueIndex` via the R-tree.
pub fn find_biome(target: &TargetPoint) -> &'static str {
    let table = biome_table();
    let params = target.params();
    let leaf = search_node(&table.entries, &table.root, &params, None);
    table.names[table.entries[leaf].biome as usize]
}

impl Worldgen {
    /// Scalar climate sample at quart coordinates (`Climate.Sampler.sample`).
    pub fn climate_target_scalar(&self, quart_x: i32, quart_y: i32, quart_z: i32) -> TargetPoint {
        let block_x = quart_x * 4;
        let block_y = quart_y * 4;
        let block_z = quart_z * 4;
        TargetPoint::new(
            self.sample(self.router.temperature, block_x, block_y, block_z),
            self.sample(self.router.vegetation, block_x, block_y, block_z),
            self.sample(self.router.continents, block_x, block_y, block_z),
            self.sample(self.router.erosion, block_x, block_y, block_z),
            self.sample(self.router.depth, block_x, block_y, block_z),
            self.sample(self.router.ridges, block_x, block_y, block_z),
        )
    }

    pub fn biome_at_quart_scalar(&self, quart_x: i32, quart_y: i32, quart_z: i32) -> &'static str {
        find_biome(&self.climate_target_scalar(quart_x, quart_y, quart_z))
    }

    /// Chunk biome cells as vanilla computes them: climate density functions
    /// sampled over a quart-step volume, then quantized into target points.
    /// The volume is `4 × (height/4) × 4` quart cells for the chunk.
    pub fn biome_cells_volume(&self, chunk_x: i32, chunk_z: i32) -> Vec<&'static str> {
        let quart_height = self.height / 4;
        let volume = Volume::with_steps(
            4,
            quart_height as usize,
            4,
            chunk_x * 16,
            self.min_y,
            chunk_z * 16,
            4,
            4,
            4,
        );
        let temperature = self.sample_named_volume(self.router.temperature, &volume);
        let vegetation = self.sample_named_volume(self.router.vegetation, &volume);
        let continents = self.sample_named_volume(self.router.continents, &volume);
        let erosion = self.sample_named_volume(self.router.erosion, &volume);
        let depth = self.sample_named_volume(self.router.depth, &volume);
        let ridges = self.sample_named_volume(self.router.ridges, &volume);
        let mut cells = Vec::with_capacity(volume.size());
        for i in 0..volume.size() {
            let target = TargetPoint::new(
                temperature.get(i),
                vegetation.get(i),
                continents.get(i),
                erosion.get(i),
                depth.get(i),
                ridges.get(i),
            );
            cells.push(find_biome(&target));
        }
        cells
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Oracle lines generated from the official 26.3 server jar's climate
    /// sampler and `multi_noise_biome_source_parameter_list/overworld`.
    #[test]
    fn climate_and_biome_lookup_match_vanilla_26_3_reference() {
        let wg = Worldgen::new(12345);
        let mut checked = 0usize;
        for line in data::BIOME_REFERENCE.lines() {
            let f: Vec<&str> = line.split_whitespace().collect();
            if f.len() != 11 || f[0] != "biome" {
                continue;
            }
            let qx: i32 = f[1].parse().unwrap();
            let qy: i32 = f[2].parse().unwrap();
            let qz: i32 = f[3].parse().unwrap();
            let expected_biome = f[4];
            let target = wg.climate_target_scalar(qx, qy, qz);
            let want = TargetPoint {
                temperature: f[5].parse().unwrap(),
                humidity: f[6].parse().unwrap(),
                continentalness: f[7].parse().unwrap(),
                erosion: f[8].parse().unwrap(),
                depth: f[9].parse().unwrap(),
                weirdness: f[10].parse().unwrap(),
            };
            assert_eq!(target, want, "climate target at quart {qx},{qy},{qz}");
            let got = find_biome(&target);
            assert_eq!(got, format!("minecraft:{expected_biome}"), "biome at quart {qx},{qy},{qz}");
            checked += 1;
        }
        assert!(checked >= 500, "expected a large biome reference set, got {checked}");
    }
}
