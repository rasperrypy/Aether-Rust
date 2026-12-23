//! Native port of the vanilla Minecraft 26.3 overworld world generator.
//!
//! Step 1 (this module's first milestone) reproduces the exact vanilla
//! random sources, noise stacks, density-function router, multi-noise biome
//! lookup, noise caves and noise aquifers. Surface material rules and features
//! are still Aether approximations on top; vanilla features, structures,
//! carvers and decorations are not ported yet. See `KNOWN_LIMITATIONS.md`.

pub mod aquifer;
pub mod biome;
pub mod chunk;
pub mod data;
pub mod density;
pub mod rng;
pub mod noise;
pub mod volume;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use density::Worldgen;

static WORLDGEN_CACHE: OnceLock<Mutex<HashMap<i64, Arc<Worldgen>>>> = OnceLock::new();

/// Builds (once per seed) the vanilla overworld noise router for `seed`.
pub fn worldgen_for_seed(seed: i64) -> Arc<Worldgen> {
    let cache = WORLDGEN_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let mut map = cache.lock().expect("worldgen cache lock");
    if let Some(wg) = map.get(&seed) {
        return Arc::clone(wg);
    }
    let wg = Arc::new(Worldgen::new(seed));
    map.insert(seed, Arc::clone(&wg));
    wg
}
