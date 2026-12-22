# Benchmarks

Measured on 2026-12-22 with `cargo build --release` and
`cargo run --release -p aether-benchmark` on the development machine (Windows x64, Rust stable).
The CPU model was not recorded; treat these numbers as relative indicators for this codebase and
not as portable hardware claims. Each operation is repeated to reach a stable loop; timings are
reported as nanoseconds per operation (ns/op).

| Benchmark | Iterations | Time per op |
| --- | ---: | ---: |
| Chunk packet encode (flat, uncached) | 200 | 748,323 ns (~0.75 ms) |
| Chunk packet zlib compress (level 6) | 200 | 151,365 ns (~0.15 ms) |
| Chunk packet zlib decompress | 500 | 6,482 ns |
| Chunk frame encode (threshold 256) | 500 | 30,341 ns |
| Chunk frame decode (threshold 256) | 500 | 6,720 ns |
| Chunk packet encode (modified chunk) | 200 | 894,563 ns (~0.89 ms) |
| Play login packet encode | 200,000 | 396 ns |
| Teleport entity packet encode | 200,000 | 77 ns |
| Block update packet encode | 500,000 | 71 ns |
| Frame encode, 32 bytes, uncompressed | 500,000 | 71 ns |
| AES-128/CFB8, 256-byte buffer | 2,000 | 4,913 ns |
| AES-128/CFB8, 4096-byte buffer | 500 | 82,335 ns |

Reference sizes printed by the tool:

- Flat chunk packet: 7,260 bytes uncompressed; 112-byte compressed frame at threshold 256.
- Modified chunk packet size depends on palette growth; uncompressed sections contain 24 sections
  for the 384-block-tall overworld.

## Run-to-run variance

A second run of the same binary on the same machine gave different absolute values (for example
flat chunk encode 0.75 ms then 1.16 ms, chunk zlib compress 0.15 ms then 0.04 ms, PlayLogin
encode 0.40 µs then 1.07 µs). The test machine is shared and timings vary with host load; use
these numbers as rough orders of magnitude only, and re-run `cargo run --release -p aether-benchmark`
on the target machine before making decisions.

## Observations

- Chunk encoding is not cached: every send re-encodes the sections, heightmaps and light data.
  A per-chunk cache is an obvious optimization for Phase 5 (see `ROADMAP.md`).
- Compression dominates the cost of sending a chunk (about 0.15 ms per flat chunk at level 6);
  the frame writer runs on the per-connection writer task, not on the core tick task.
- Packet encoding for small play packets is sub-microsecond; the protocol layer is not a
  bottleneck compared with compression and NBT work.
- AES throughput is roughly 50 MB/s for 4 KiB buffers (pure Rust `aes` crate, byte-at-a-time CFB8
  shift register); acceptable for a single encrypted connection, not optimized.

## Not measured

- Player counts above a few clients, tick rate under load, memory usage over time, region I/O
  throughput, and online-mode login latency are not benchmarked yet.
- No comparison against the vanilla server was made.
