//! Official Minecraft 26.3 overworld worldgen data embedded for the native generator.
//!
//! Files come from the vanilla 26.3 server jar (see SOURCES.md). Do not edit
//! them by hand; regenerate with the data extraction scripts when updating.

use serde_json::Value;

pub const OVERWORLD_SETTINGS: &str = include_str!("../../../../data/minecraft-26.3/worldgen/noise_settings/overworld.json");
pub const BIOME_PARAMETERS: &str = include_str!("../../../../data/minecraft-26.3/worldgen/biome_parameters.tsv");
pub const BIOME_REFERENCE: &str = include_str!("../../../../data/minecraft-26.3/worldgen/biome_reference.tsv");
pub const CHUNK_REFERENCE: &str = include_str!("../../../../data/minecraft-26.3/worldgen/chunk_reference.txt");

pub fn density_function_json(name: &str) -> &'static str {
    match name {
        "overworld/base_3d_noise" => include_str!("../../../../data/minecraft-26.3/worldgen/density_function/overworld/base_3d_noise.json"),
        "overworld/caves/entrances" => include_str!("../../../../data/minecraft-26.3/worldgen/density_function/overworld/caves/entrances.json"),
        "overworld/caves/noodle" => include_str!("../../../../data/minecraft-26.3/worldgen/density_function/overworld/caves/noodle.json"),
        "overworld/caves/pillars" => include_str!("../../../../data/minecraft-26.3/worldgen/density_function/overworld/caves/pillars.json"),
        "overworld/caves/spaghetti_2d" => include_str!("../../../../data/minecraft-26.3/worldgen/density_function/overworld/caves/spaghetti_2d.json"),
        "overworld/caves/spaghetti_2d_thickness_modulator" => include_str!("../../../../data/minecraft-26.3/worldgen/density_function/overworld/caves/spaghetti_2d_thickness_modulator.json"),
        "overworld/caves/spaghetti_roughness_function" => include_str!("../../../../data/minecraft-26.3/worldgen/density_function/overworld/caves/spaghetti_roughness_function.json"),
        "overworld/chunk_surface_level" => include_str!("../../../../data/minecraft-26.3/worldgen/density_function/overworld/chunk_surface_level.json"),
        "overworld/continents" => include_str!("../../../../data/minecraft-26.3/worldgen/density_function/overworld/continents.json"),
        "overworld/depth" => include_str!("../../../../data/minecraft-26.3/worldgen/density_function/overworld/depth.json"),
        "overworld/erosion" => include_str!("../../../../data/minecraft-26.3/worldgen/density_function/overworld/erosion.json"),
        "overworld/factor" => include_str!("../../../../data/minecraft-26.3/worldgen/density_function/overworld/factor.json"),
        "overworld/final_density" => include_str!("../../../../data/minecraft-26.3/worldgen/density_function/overworld/final_density.json"),
        "overworld/jaggedness" => include_str!("../../../../data/minecraft-26.3/worldgen/density_function/overworld/jaggedness.json"),
        "overworld/offset" => include_str!("../../../../data/minecraft-26.3/worldgen/density_function/overworld/offset.json"),
        "overworld/preliminary_surface_level" => include_str!("../../../../data/minecraft-26.3/worldgen/density_function/overworld/preliminary_surface_level.json"),
        "overworld/ridges" => include_str!("../../../../data/minecraft-26.3/worldgen/density_function/overworld/ridges.json"),
        "overworld/ridges_folded" => include_str!("../../../../data/minecraft-26.3/worldgen/density_function/overworld/ridges_folded.json"),
        "overworld/sloped_cheese" => include_str!("../../../../data/minecraft-26.3/worldgen/density_function/overworld/sloped_cheese.json"),
        "overworld/temperature" => include_str!("../../../../data/minecraft-26.3/worldgen/density_function/overworld/temperature.json"),
        "overworld/vegetation" => include_str!("../../../../data/minecraft-26.3/worldgen/density_function/overworld/vegetation.json"),
        "shift_x" => include_str!("../../../../data/minecraft-26.3/worldgen/density_function/shift_x.json"),
        "shift_z" => include_str!("../../../../data/minecraft-26.3/worldgen/density_function/shift_z.json"),
        "y" => include_str!("../../../../data/minecraft-26.3/worldgen/density_function/y.json"),
        _ => panic!("unknown vanilla density function {name}"),
    }
}

pub fn noise_json(name: &str) -> Option<&'static str> {
    match name {
        "aquifer_barrier" => Some(include_str!("../../../../data/minecraft-26.3/worldgen/noise/aquifer_barrier.json")),
        "aquifer_fluid_level_floodedness" => Some(include_str!("../../../../data/minecraft-26.3/worldgen/noise/aquifer_fluid_level_floodedness.json")),
        "aquifer_fluid_level_spread" => Some(include_str!("../../../../data/minecraft-26.3/worldgen/noise/aquifer_fluid_level_spread.json")),
        "aquifer_lava" => Some(include_str!("../../../../data/minecraft-26.3/worldgen/noise/aquifer_lava.json")),
        "badlands_pillar" => Some(include_str!("../../../../data/minecraft-26.3/worldgen/noise/badlands_pillar.json")),
        "badlands_pillar_roof" => Some(include_str!("../../../../data/minecraft-26.3/worldgen/noise/badlands_pillar_roof.json")),
        "badlands_surface" => Some(include_str!("../../../../data/minecraft-26.3/worldgen/noise/badlands_surface.json")),
        "calcite" => Some(include_str!("../../../../data/minecraft-26.3/worldgen/noise/calcite.json")),
        "cave_cheese" => Some(include_str!("../../../../data/minecraft-26.3/worldgen/noise/cave_cheese.json")),
        "cave_entrance" => Some(include_str!("../../../../data/minecraft-26.3/worldgen/noise/cave_entrance.json")),
        "cave_layer" => Some(include_str!("../../../../data/minecraft-26.3/worldgen/noise/cave_layer.json")),
        "clay_bands_offset" => Some(include_str!("../../../../data/minecraft-26.3/worldgen/noise/clay_bands_offset.json")),
        "continentalness" => Some(include_str!("../../../../data/minecraft-26.3/worldgen/noise/continentalness.json")),
        "continentalness_large" => Some(include_str!("../../../../data/minecraft-26.3/worldgen/noise/continentalness_large.json")),
        "erosion" => Some(include_str!("../../../../data/minecraft-26.3/worldgen/noise/erosion.json")),
        "erosion_large" => Some(include_str!("../../../../data/minecraft-26.3/worldgen/noise/erosion_large.json")),
        "gravel" => Some(include_str!("../../../../data/minecraft-26.3/worldgen/noise/gravel.json")),
        "gravel_layer" => Some(include_str!("../../../../data/minecraft-26.3/worldgen/noise/gravel_layer.json")),
        "ice" => Some(include_str!("../../../../data/minecraft-26.3/worldgen/noise/ice.json")),
        "iceberg_pillar" => Some(include_str!("../../../../data/minecraft-26.3/worldgen/noise/iceberg_pillar.json")),
        "iceberg_pillar_roof" => Some(include_str!("../../../../data/minecraft-26.3/worldgen/noise/iceberg_pillar_roof.json")),
        "iceberg_surface" => Some(include_str!("../../../../data/minecraft-26.3/worldgen/noise/iceberg_surface.json")),
        "jagged" => Some(include_str!("../../../../data/minecraft-26.3/worldgen/noise/jagged.json")),
        "nether_state_selector" => Some(include_str!("../../../../data/minecraft-26.3/worldgen/noise/nether_state_selector.json")),
        "nether_wart" => Some(include_str!("../../../../data/minecraft-26.3/worldgen/noise/nether_wart.json")),
        "netherrack" => Some(include_str!("../../../../data/minecraft-26.3/worldgen/noise/netherrack.json")),
        "noodle" => Some(include_str!("../../../../data/minecraft-26.3/worldgen/noise/noodle.json")),
        "noodle_ridge_a" => Some(include_str!("../../../../data/minecraft-26.3/worldgen/noise/noodle_ridge_a.json")),
        "noodle_ridge_b" => Some(include_str!("../../../../data/minecraft-26.3/worldgen/noise/noodle_ridge_b.json")),
        "noodle_thickness" => Some(include_str!("../../../../data/minecraft-26.3/worldgen/noise/noodle_thickness.json")),
        "offset" => Some(include_str!("../../../../data/minecraft-26.3/worldgen/noise/offset.json")),
        "ore_gap" => Some(include_str!("../../../../data/minecraft-26.3/worldgen/noise/ore_gap.json")),
        "ore_vein_a" => Some(include_str!("../../../../data/minecraft-26.3/worldgen/noise/ore_vein_a.json")),
        "ore_vein_b" => Some(include_str!("../../../../data/minecraft-26.3/worldgen/noise/ore_vein_b.json")),
        "ore_veininess" => Some(include_str!("../../../../data/minecraft-26.3/worldgen/noise/ore_veininess.json")),
        "packed_ice" => Some(include_str!("../../../../data/minecraft-26.3/worldgen/noise/packed_ice.json")),
        "patch" => Some(include_str!("../../../../data/minecraft-26.3/worldgen/noise/patch.json")),
        "pillar" => Some(include_str!("../../../../data/minecraft-26.3/worldgen/noise/pillar.json")),
        "pillar_rareness" => Some(include_str!("../../../../data/minecraft-26.3/worldgen/noise/pillar_rareness.json")),
        "pillar_thickness" => Some(include_str!("../../../../data/minecraft-26.3/worldgen/noise/pillar_thickness.json")),
        "powder_snow" => Some(include_str!("../../../../data/minecraft-26.3/worldgen/noise/powder_snow.json")),
        "ridge" => Some(include_str!("../../../../data/minecraft-26.3/worldgen/noise/ridge.json")),
        "small_patch" => Some(include_str!("../../../../data/minecraft-26.3/worldgen/noise/small_patch.json")),
        "soul_sand_layer" => Some(include_str!("../../../../data/minecraft-26.3/worldgen/noise/soul_sand_layer.json")),
        "spaghetti_2d" => Some(include_str!("../../../../data/minecraft-26.3/worldgen/noise/spaghetti_2d.json")),
        "spaghetti_2d_elevation" => Some(include_str!("../../../../data/minecraft-26.3/worldgen/noise/spaghetti_2d_elevation.json")),
        "spaghetti_2d_modulator" => Some(include_str!("../../../../data/minecraft-26.3/worldgen/noise/spaghetti_2d_modulator.json")),
        "spaghetti_2d_thickness" => Some(include_str!("../../../../data/minecraft-26.3/worldgen/noise/spaghetti_2d_thickness.json")),
        "spaghetti_3d_1" => Some(include_str!("../../../../data/minecraft-26.3/worldgen/noise/spaghetti_3d_1.json")),
        "spaghetti_3d_2" => Some(include_str!("../../../../data/minecraft-26.3/worldgen/noise/spaghetti_3d_2.json")),
        "spaghetti_3d_rarity" => Some(include_str!("../../../../data/minecraft-26.3/worldgen/noise/spaghetti_3d_rarity.json")),
        "spaghetti_3d_thickness" => Some(include_str!("../../../../data/minecraft-26.3/worldgen/noise/spaghetti_3d_thickness.json")),
        "spaghetti_roughness" => Some(include_str!("../../../../data/minecraft-26.3/worldgen/noise/spaghetti_roughness.json")),
        "spaghetti_roughness_modulator" => Some(include_str!("../../../../data/minecraft-26.3/worldgen/noise/spaghetti_roughness_modulator.json")),
        "sulfur_cave_gradient" => Some(include_str!("../../../../data/minecraft-26.3/worldgen/noise/sulfur_cave_gradient.json")),
        "surface" => Some(include_str!("../../../../data/minecraft-26.3/worldgen/noise/surface.json")),
        "surface_secondary" => Some(include_str!("../../../../data/minecraft-26.3/worldgen/noise/surface_secondary.json")),
        "surface_swamp" => Some(include_str!("../../../../data/minecraft-26.3/worldgen/noise/surface_swamp.json")),
        "temperature" => Some(include_str!("../../../../data/minecraft-26.3/worldgen/noise/temperature.json")),
        "temperature_large" => Some(include_str!("../../../../data/minecraft-26.3/worldgen/noise/temperature_large.json")),
        "vegetation" => Some(include_str!("../../../../data/minecraft-26.3/worldgen/noise/vegetation.json")),
        "vegetation_large" => Some(include_str!("../../../../data/minecraft-26.3/worldgen/noise/vegetation_large.json")),
        _ => None,
    }
}

pub fn parse(text: &str) -> Value {
    serde_json::from_str(text).expect("embedded vanilla worldgen JSON must be valid")
}
