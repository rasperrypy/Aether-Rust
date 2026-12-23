//! Native port of the vanilla Minecraft 26.3 overworld world generator.
//!
//! Step 1 (this module's first milestone) reproduces the exact vanilla
//! random sources, noise stacks, density-function router, multi-noise biome
//! lookup and noise aquifers. Surface material rules, carvers, features,
//! structures and decorations are still handled by Aether's own generator and
//! are documented in `KNOWN_LIMITATIONS.md`.

pub mod aquifer;
pub mod biome;
pub mod chunk;
pub mod data;
pub mod density;
pub mod rng;
pub mod noise;
pub mod volume;
