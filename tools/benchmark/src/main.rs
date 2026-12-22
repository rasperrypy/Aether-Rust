//! Micro-benchmark tool for hot paths of Aether Server.
//!
//! Run with `cargo run --release -p aether-benchmark`. Results on the
//! development machine are recorded in `BENCHMARKS.md`.

use std::hint::black_box;
use std::time::Instant;

use aether_compression::{compress, decompress};
use aether_crypto::StreamCipher;
use aether_network::{decode_frame, encode_frame};
use aether_protocol::packets::play::{Clientbound, PlayLogin};
use aether_world::{World, SECTIONS};

fn bench<F: FnMut()>(name: &str, iterations: u64, mut f: F) {
    // Warm up.
    for _ in 0..(iterations / 10).max(1) {
        f();
    }
    let start = Instant::now();
    for _ in 0..iterations {
        f();
    }
    let elapsed = start.elapsed();
    let per_op_ns = elapsed.as_nanos() as f64 / iterations as f64;
    println!("{:<44} {:>12} iters {:>12.1} ns/op", name, iterations, per_op_ns);
}

fn bench_chunks() {
    let ids = aether_data::KnownIds::load();
    let world = World::new(ids, 0);
    let packet = world.chunk_packet(0, 0);
    println!("flat chunk packet: {} bytes uncompressed", packet.len());
    bench("chunk packet encode (flat, uncached)", 200, || {
        black_box(black_box(&world).chunk_packet(black_box(0), black_box(0)));
    });
    let frame = encode_frame(&packet, 256).unwrap();
    println!("flat chunk frame with threshold 256: {} bytes", frame.len());
    bench("chunk packet zlib compress (level 6)", 200, || {
        black_box(compress(black_box(&packet), 6).unwrap());
    });
    let compressed = compress(&packet, 6).unwrap();
    bench("chunk packet zlib decompress", 500, || {
        black_box(decompress(black_box(&compressed), 1 << 20).unwrap());
    });
    bench("chunk frame encode (threshold 256)", 500, || {
        black_box(encode_frame(black_box(&packet), 256).unwrap());
    });
    bench("chunk frame decode (threshold 256)", 500, || {
        black_box(decode_frame(black_box(&frame), 256).unwrap().unwrap());
    });

    // 24 sections of palette packing only (network container path is inside
    // chunk_packet); build a non-empty chunk too.
    let mut modified_ids = aether_data::KnownIds::load();
    modified_ids.stone = aether_data::block_default("minecraft:stone").unwrap();
    let mut modified = World::new(modified_ids, 0);
    for i in 0..64 {
        modified.set_block(i % 16, -60 + (i / 16), 0, aether_data::block_default("minecraft:oak_planks").unwrap());
    }
    bench("chunk packet encode (modified)", 200, || {
        black_box(black_box(&modified).chunk_packet(0, 0));
    });
    println!("sections per chunk: {}", SECTIONS);
}

fn bench_packets() {
    let login = PlayLogin {
        entity_id: 1,
        hardcore: false,
        dimension_names: vec!["minecraft:overworld".into(), "minecraft:the_end".into(), "minecraft:the_nether".into()],
        max_players: 20,
        view_distance: 4,
        simulation_distance: 4,
        reduced_debug_info: false,
        enable_respawn_screen: true,
        do_limited_crafting: false,
        dimension_type: 0,
        dimension_name: "minecraft:overworld".into(),
        hashed_seed: 0,
        game_mode: 0,
        previous_game_mode: 0,
        is_debug: false,
        is_flat: true,
        death_location: None,
        portal_cooldown: 0,
        sea_level: -63,
        online_mode: false,
        enforces_secure_chat: false,
    };
    bench("PlayLogin encode", 200_000, || {
        black_box(Clientbound::Login(Box::new(black_box(login.clone()))).encode());
    });
    let teleport = Clientbound::TeleportEntity { entity_id: 7, x: 1.5, y: -60.0, z: 2.5, yaw: 90.0, pitch: 0.0, on_ground: true };
    bench("TeleportEntity encode", 200_000, || {
        black_box(black_box(&teleport).encode());
    });
    let block = Clientbound::BlockUpdate { x: 123, y: -60, z: -456, state: 1 };
    bench("BlockUpdate encode", 500_000, || {
        black_box(black_box(&block).encode());
    });
    let small = vec![0x42; 32];
    bench("frame encode 32 B (no compression)", 500_000, || {
        black_box(encode_frame(black_box(&small), -1).unwrap());
    });
}

fn bench_crypto() {
    let mut cipher = StreamCipher::new_direction(&[7u8; 16], true).unwrap();
    let mut data = vec![0u8; 256];
    bench("AES-128/CFB8 per 256-byte chunk", 2000, || {
        data[0] = data[0].wrapping_add(1);
        cipher.apply(black_box(&mut data));
    });
    let mut data = vec![0u8; 4096];
    bench("AES-128/CFB8 per 4096-byte chunk", 500, || {
        data[0] = data[0].wrapping_add(1);
        cipher.apply(black_box(&mut data));
    });
}

fn main() {
    println!("Aether Server micro-benchmarks (release build recommended)");
    bench_chunks();
    bench_packets();
    bench_crypto();
}
