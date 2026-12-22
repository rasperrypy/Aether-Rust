//! Extracts the official Minecraft 26.3 data reports used by
//! `tools/registry-generator` and `tools/protocol-generator`.
//!
//! It downloads nothing by itself: pass the official server jar (SHA-1
//! `33680f5f2ac32864d6d7cf5e56a705fdb3e05f4c`, from
//! `https://piston-data.mojang.com/v1/objects/33680f5f2ac32864d6d7cf5e56a705fdb3e05f4c/server.jar`)
//! and a Java 25 executable. The tool runs the vanilla data generator
//! (`net.minecraft.data.Main --reports`) in a temporary directory and copies
//! `packets.json`, `registries.json` and `blocks.json` into
//! `data/minecraft-26.3/reports/`.
//!
//! Usage:
//!   aether-data-extractor --jar server.jar [--java java] [--out data/minecraft-26.3/reports]
//!
//! The synchronized registry payloads, tags, recipes and golden play packets
//! under `data/minecraft-26.3/payloads/` and `golden/` were captured from a
//! real vanilla 26.3 server with a small protocol probe (see SOURCES.md).

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const SERVER_JAR_SHA1: &str = "33680f5f2ac32864d6d7cf5e56a705fdb3e05f4c";

fn main() {
    if let Err(e) = run() {
        eprintln!("aether-data-extractor: {}", e);
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let args: Vec<String> = env::args().skip(1).collect();
    let mut jar: Option<PathBuf> = None;
    let mut java = "java".to_string();
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut out = root.join("data/minecraft-26.3/reports");
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--jar" => {
                i += 1;
                jar = args.get(i).map(PathBuf::from);
            }
            "--java" => {
                i += 1;
                if let Some(j) = args.get(i) {
                    java = j.clone();
                }
            }
            "--out" => {
                i += 1;
                if let Some(o) = args.get(i) {
                    out = PathBuf::from(o);
                }
            }
            "--help" | "-h" => {
                println!("Usage: aether-data-extractor --jar <server.jar> [--java <java>] [--out <reports dir>]");
                return Ok(());
            }
            other => return Err(format!("unknown argument {}", other)),
        }
        i += 1;
    }
    let jar = jar.ok_or("--jar <server.jar> is required")?;
    if !jar.exists() {
        return Err(format!("server jar not found: {}", jar.display()));
    }
    let sha1 = sha1_file(&jar)?;
    println!("server.jar SHA-1: {}", sha1);
    if sha1 != SERVER_JAR_SHA1 {
        println!("warning: SHA-1 differs from the 26.3 server jar used for Aether (expected {})", SERVER_JAR_SHA1);
    }

    let work = env::temp_dir().join(format!("aether-datagen-{}", std::process::id()));
    let _ = fs::remove_dir_all(&work);
    fs::create_dir_all(&work).map_err(|e| e.to_string())?;
    let jar_abs = jar.canonicalize().map_err(|e| e.to_string())?;
    println!("running vanilla 26.3 data generator in {}", work.display());
    let status = Command::new(&java)
        .current_dir(&work)
        .arg("-DbundlerMainClass=net.minecraft.data.Main")
        .arg("-jar")
        .arg(&jar_abs)
        .arg("--reports")
        .arg("--output")
        .arg(".")
        .status()
        .map_err(|e| format!("cannot run {}: {}", java, e))?;
    if !status.success() {
        return Err(format!("data generator exited with {}", status));
    }
    fs::create_dir_all(&out).map_err(|e| e.to_string())?;
    for name in ["packets.json", "registries.json", "blocks.json"] {
        let src = work.join("reports").join(name);
        let dst = out.join(name);
        fs::copy(&src, &dst).map_err(|e| format!("copy {}: {}", src.display(), e))?;
        println!("wrote {} ({} bytes)", dst.display(), fs::metadata(&dst).map(|m| m.len()).unwrap_or(0));
    }
    let _ = fs::remove_dir_all(&work);
    println!("next: run `cargo run -p protocol-generator` and `cargo run -p registry-generator`");
    Ok(())
}

fn sha1_file(path: &Path) -> Result<String, String> {
    use sha1::{Digest, Sha1};
    let data = fs::read(path).map_err(|e| e.to_string())?;
    let digest: [u8; 20] = Sha1::digest(&data).into();
    Ok(digest.iter().map(|b| format!("{:02x}", b)).collect())
}
