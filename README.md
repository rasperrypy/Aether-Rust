# Aether Server

A native **Rust** server for **Minecraft: Java Edition 26.3** (protocol **777**, data version **5023**).
It speaks the vanilla protocol directly: no Java at runtime, and no Paper, Spigot, Fabric or vanilla
server behind it.

> Aether Server is an independent project. It is not affiliated with, endorsed by, or associated
> with Mojang Studios or Microsoft.

## Current state (honest summary)

| Area | Status |
| --- | --- |
| Status ping, legacy 0xFE ping, protocol-version check | Working, covered by integration tests |
| Offline-mode login (`OfflinePlayer:<name>` UUID v3) | Working, covered by integration tests |
| Online-mode crypto path (RSA-1024, AES-128/CFB8, `hasJoined`) | Implemented and unit-tested; not verified end-to-end against the Mojang session server or an official client |
| Compression (zlib, threshold from config) | Working |
| Configuration state replay (32 registries, tags, recipes, advancements, commands) | Working; 32 registry payloads are byte-identical to the official 26.3 data |
| Play entry sequence (login, position, abilities, attributes, time, weather, border, chunks, light) | Working; flat chunk packets are byte-identical to vanilla 26.3 captures |
| World generators: flat superflat and a seeded `default` multi-biome overworld (44 biomes across climate zones, oceans/rivers/beaches, mountains and peaks, biome surface layers, deepslate, caves with lava, ore bands, biome trees and plants, ice) | Working (vanilla-style rules; not Mojang's noise router, so seeds differ from vanilla; see limitations) |
| Block placing, breaking, drops, gravity blocks, simplified water flow, plant support | Working (simplified, see limitations) |
| Passive mobs: cow, pig, sheep, chicken, rabbit (natural spawn, wandering AI, melee combat, drops) | Working (simplified; not saved to disk) |
| Survival mechanics: fall/void/starvation damage, natural regeneration, death, respawn, dropped item entities with pickup, player melee, PvP rule | Working (simplified, see limitations) |
| Persistent state: Anvil regions, `level.dat` (time, spawn, game rules, weather state and timer), player `.dat`, `access.json` (ops, whitelist, bans) | Working; persistence checks in integration tests, access-file loading in a unit test |
| Commands (27), console (`stop`, `save`, `list`, `metrics`, `say`), contextual tab completion | Working subset |
| Multiple players (visibility, tab list, chat, `/say`) | Working |
| Hostile mobs, breeding, nether/end, structures, ravines, full aquifers, vanilla-identical seeds, redstone, lava flow, block entities, inventory windows, crafting, lighting updates | **Not implemented** |

**Important:** the official vanilla 26.3 client was **not** launched against this server in the
build environment. Compatibility is supported by (a) official 26.3 data-generator reports,
(b) byte-for-byte comparisons with packets and chunks captured from a running vanilla 26.3 server,
and (c) an independent Python test client and a Rust test client that speak the 26.3 wire format.
Please verify in the real client and report differences.

See [IMPLEMENTATION_STATUS.md](IMPLEMENTATION_STATUS.md), [KNOWN_LIMITATIONS.md](KNOWN_LIMITATIONS.md)
and [ROADMAP.md](ROADMAP.md) for details.

## Quick start

Requirements: Rust stable (1.85 or newer). Java is **not** required to build or run Aether Server.
The only tool that mentions Java is the optional research helper `tools/data-extractor`; it is not
part of the build or runtime.

```sh
cargo build --release
cp aether.example.toml aether.toml   # edit as needed
./target/release/aether-server --config aether.toml
```

On Windows the binary is `target\release\aether-server.exe`. If the configuration file does not
exist, a default `aether.toml` is created next to the given path. With the default configuration
the server listens on `127.0.0.1:25565` in offline mode, uses the `default` terrain generator and
stores the world in `./world`. Passive animals spawn near players by default; set
`spawn_passive_mobs = false` in `aether.toml` or use `/gamerule doMobSpawning false` to turn this
off.

The default quick-start settings are safe for local testing: loopback address, offline mode, view
distance 4. Change `online_mode = true` only when you can reach the Mojang session server.

### Console commands

The server reads stdin. Supported console commands: `stop` (or `end`), `save`, `list`, `metrics`,
`say <message>`. `Ctrl+C` also triggers a clean save and shutdown.

### In-game commands

`/help`, `/list`, `/say <message>`, `/seed`, `/time query|set|add <value>`,
`/tp <player> | <target> | <x> <y> <z> | <player> <x> <y> <z>`,
`/gamemode <mode> [player]`, `/give <item> [count] [player]`, `/difficulty <level>`, `/save`,
`/stop`, `/op <player>`, `/deop <player>`, `/ban <player> [reason]`, `/pardon <player>`,
`/banlist`, `/whitelist add|remove <player>|list|on|off`,
`/setblock <x> <y> <z> <block>`, `/fill <x1> <y1> <z1> <x2> <y2> <z2> <block>`,
`/summon <entity> [<x> <y> <z>]`,
`/gamerule [<rule> [true|false]]`,
`/kill [target]`, `/clear [target]`, `/msg|/tell|/w <player> <message>`,
`/weather clear|rain|thunder [seconds]`.

Management commands require an operator name from `ops` in `aether.toml` (or added with `/op`).
Coordinates accept absolute numbers and `~`/`~N` relative offsets. `/kill` and `/clear` accept
player names and the selectors `@s`, `@p`, `@a` and `@r`. `/summon` supports the passive mobs
`cow`, `pig`, `sheep`, `chicken` and `rabbit`. Game rules: `doDaylightCycle`, `doMobSpawning`,
`doWeatherCycle`, `keepInventory`, `naturalRegeneration`, `pvp`.

## Workspace layout

| Path | Contents |
| --- | --- |
| `crates/util` | UUID, time and hex helpers (no dependencies) |
| `crates/nbt` | NBT model, on-disk and network codec with depth/size limits |
| `crates/compression` | zlib compression and bounded decompression |
| `crates/crypto` | RSA-1024 key exchange, AES-128/CFB8 stream cipher, Minecraft SHA-1 server hash |
| `crates/protocol` | 26.3 primitive types, generated packet ids (`ids.rs`), typed packets |
| `crates/data` | Embedded 26.3 registries, recipes, advancements, tags, lookup tables |
| `crates/auth` | Offline UUID, profile construction, session `hasJoined` verification (rustls) |
| `crates/config` | `aether.toml` parsing, validation and defaults |
| `crates/metrics` | Tick-time percentiles, TPS estimate and counters |
| `crates/tick` | 20 TPS timer |
| `crates/network` | Frame encoding/decoding, compression layer, encryption, legacy ping |
| `crates/storage` | Gzip NBT, Anvil region reader/writer, `level.dat`, player data paths |
| `crates/world` | Flat and multi-biome terrain generators (`worldgen.rs`), biome column helpers, network chunk/light encoder, chunk NBT |
| `crates/server` | Connection tasks, authoritative core loop, commands, passive mob definitions, event loop, binary |
| `tools/protocol-generator` | Regenerates `crates/protocol/src/ids.rs` from `packets.json` |
| `tools/registry-generator` | Regenerates the TSV lookup tables from `registries.json` |
| `tools/data-extractor` | Research-only helper that re-runs the official vanilla 26.3 data generator (needs a user-supplied server jar and Java); never used by the build or the server |
| `tools/benchmark` | Release micro-benchmarks for chunk encoding, packets and AES |
| `data/minecraft-26.3` | Official reports, configuration payloads, golden play packets, generated TSVs |
| `crates/server/tests/protocol_integration.rs` | End-to-end protocol tests that launch the real server binary |

## Testing and benchmarks

```sh
cargo test --workspace          # unit tests + 4 end-to-end integration tests
cargo run --release -p aether-benchmark
```

The integration tests start `aether-server` on free loopback ports with a temporary world and drive
it with a test client implemented on `aether-network` and `aether-protocol`. They cover status and
legacy ping, wrong protocol version refusal, offline login, configuration replay compared
byte-for-byte with the embedded official payloads, chunk decoding (including fluid counts), chat,
commands, permissions, tab completion, block place/break, `/stop`, persistence of blocks and
inventory across a restart, seeded terrain chunks, `/setblock`, `/fill`, `/kill`, `/msg`, dropped-item
pickup, respawn, chunk unloading (`ForgetLevelChunk`), multi-biome terrain chunks (valid biome ids and
fluid counts), natural passive mob spawning, `/summon`,
mob melee combat and drops, weather broadcast and join sync, timed weather clear, game rules,
`keepInventory`, selectors, `/tp` with relative coordinates, access-list file contents, rules and
weather restored across a restart, sand gravity (including sinking through water) and water spread.

Benchmark results and methodology are in [BENCHMARKS.md](BENCHMARKS.md). Data sources and
verification methodology are in [SOURCES.md](SOURCES.md). Design notes are in
[ARCHITECTURE.md](ARCHITECTURE.md). A French quick-start guide is in [docs/fr/GUIDE_FR.md](docs/fr/GUIDE_FR.md).

## License

MIT, as declared in `Cargo.toml`; see [LICENSE](LICENSE).
