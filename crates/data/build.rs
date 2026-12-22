//! Generates the lists of embedded payload files (registries and golden
//! captures) from `data/minecraft-26.3/`.

use std::env;
use std::fs;
use std::path::PathBuf;

fn main() {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let data_dir = manifest_dir.join("../../data/minecraft-26.3");
    let data_dir = data_dir.canonicalize().expect("data/minecraft-26.3 must exist");
    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());

    let mut generated = String::new();
    generated.push_str("pub struct RegistryBlob { pub id: &'static str, pub payload: &'static [u8] }\n");
    generated.push_str("pub struct GoldenFile { pub name: &'static str, pub data: &'static [u8] }\n");
    generated.push_str("pub static REGISTRIES: &[RegistryBlob] = &[\n");

    let manifest = fs::read_to_string(data_dir.join("payloads/registries/manifest.tsv"))
        .expect("registries manifest.tsv must exist");
    for line in manifest.lines() {
        if line.trim().is_empty() {
            continue;
        }
        let (file, id) = line.split_once('\t').expect("manifest line must be file<TAB>id");
        let path = data_dir.join("payloads/registries").join(file);
        println!("cargo:rerun-if-changed={}", path.display());
        let escaped = path.display().to_string().replace('\\', "/");
        generated.push_str(&format!(
            "    RegistryBlob {{ id: {:?}, payload: include_bytes!({:?}) }},\n",
            id, escaped
        ));
    }
    generated.push_str("];\n");

    generated.push_str("pub static GOLDEN: &[GoldenFile] = &[\n");
    let golden_dir = data_dir.join("golden");
    let mut golden: Vec<String> = fs::read_dir(&golden_dir)
        .expect("golden directory must exist")
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.ends_with(".bin"))
        .collect();
    golden.sort();
    for name in golden {
        let path = golden_dir.join(&name);
        println!("cargo:rerun-if-changed={}", path.display());
        let escaped = path.display().to_string().replace('\\', "/");
        generated.push_str(&format!(
            "    GoldenFile {{ name: {:?}, data: include_bytes!({:?}) }},\n",
            name, escaped
        ));
    }
    generated.push_str("];\n");

    fs::write(out_dir.join("generated.rs"), generated).unwrap();
    println!("cargo:rerun-if-changed=build.rs");
    for file in [
        "update_tags.bin",
        "update_recipes.bin",
        "recipe_book_settings.bin",
        "recipe_book_add.bin",
        "update_advancements.bin",
    ] {
        println!("cargo:rerun-if-changed={}", data_dir.join("payloads").join(file).display());
    }
    for file in ["blocks.tsv", "block_defaults.tsv", "biomes.tsv"] {
        println!("cargo:rerun-if-changed={}", data_dir.join("generated").join(file).display());
    }
}
