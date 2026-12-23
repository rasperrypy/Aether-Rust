# Implementation status

This table separates what exists in the code and is covered by automated tests from what is
simplified or absent. "Tested" means covered by `cargo test --workspace` (unit tests or the
end-to-end integration tests). It does not mean verified with the official Minecraft client.

## Protocol and login

| Feature | Status | Evidence |
| --- | --- | --- |
| Status request, ping request, legacy 0xFE ping | Implemented, tested | Integration tests `status_ping_legacy_and_wrong_version` |
| Protocol version gate (777 only) | Implemented, tested | Same test (wrong-protocol client is disconnected) |
| Offline-mode UUID and login | Implemented, tested | Integration tests log in two players |
| Compression (zlib, configurable threshold) | Implemented, tested | Unit tests in `aether-compression`, `aether-network`; integration traffic |
| Online-mode encryption (`hasJoined`) | Implemented, unit-tested only | `aether-auth`, `aether-crypto` unit tests; not run against Mojang session servers |
| Configuration replay (32 registries, tags, recipes, advancements, command tree, finish config) | Implemented, tested byte-identical | `configuration_payloads_match_embedded` in integration tests; `aether-data` tests |
| Play entry sequence (login, position, abilities, attributes, time, weather, border, chunks, light) | Implemented, tested | Integration tests decode join packets; flat chunk equals golden capture |
| Keep-alive, timeouts, full-outbound-channel kick | Implemented | Core event loop; unit tests for metrics/tick; not stress-tested |
| Chunk batching (`chunk_batch_start`/`finished`, `chunk_batch_received` flow control) and encoded chunk packet cache | Implemented, tested indirectly | Every integration test joins through batched chunk sending; cache invalidated by chunk block/light and block entity versions (code inspection, no isolated cache test) |

## World and blocks

| Feature | Status | Evidence |
| --- | --- | --- |
| Flat superflat generator and chunk encoder | Implemented, tested | `flat_chunk_packet_matches_vanilla_capture` in `aether-world`; existing integration tests |
| Native vanilla 26.3 worldgen core in `crates/world/src/vanilla/` (Xoroshiro128++, Perlin/Smeared/Blended noise, full overworld density-function router, climate sampler, 56-biome multi-noise lookup with vanilla R-tree, `NoiseBasedAquifer`) | Implemented in Rust from embedded official 26.3 JSON/TSV, tested against official 26.3 server jar oracle | `vanilla::rng`, `vanilla::noise`, `vanilla::density`, `vanilla::biome` (1,005 climate/biome reference points), `vanilla::chunk` (3 chunks: 294,912 blocks with fluid/solid classification and 4,608 biome cells match block for block / cell for cell); density volume sample bits match |
| Seeded `default` overworld (vanilla base terrain/biomes/aquifers plus Aether surface layers, deepslate, bedrock, ore bands, stone blobs, trees and ground cover, ice) | Base terrain/biomes/aquifers vanilla-exact and tested; surface, ores and features are Aether approximations | Tests in `aether-world`: `terrain_generator_produces_ground_water_and_valid_packet`, `terrain_generator_has_biomes_ores_caves_and_vegetation`, `terrain_biomes_cover_multiple_climates`, `terrain_chunk_biomes_match_network_and_disk`; integration tests decode terrain chunks, valid biome ids and fluid counts |
| Chunk network encoding (sections, 4×4×4 biome containers, heightmaps, light) | Implemented, tested | Decoder in integration tests reads real chunks and biome palettes; round-trip unit tests |
| Chunk load/save (Anvil region, palette and direct state storage, biome palette/data) | Implemented, tested | Integration tests restart and verify block edits; `aether-world`/`aether-storage` unit tests including biome NBT roundtrip |
| Chunk unload from memory + `ForgetLevelChunk` | Implemented, tested | Integration test `terrain_survival_items_death_commands_and_unload` |
| View chunks kept in memory (clean generated chunks, dirty chunks saved before eviction) | Implemented, simplified | Code inspection; mob/AI queries in the gameplay integration test rely on it without regenerate storms |
| Block place/break, block update broadcasts | Implemented, tested | Integration tests; block drops in survival |
| Drop table (stone→cobblestone, grass→dirt, ores→resource, leaves→sapling, etc.) | Implemented, tested partially | Unit/integration tests cover stone, dirt, coal; rest by code inspection |
| Block placement state helpers (log axis, stair facing/half, slab top/bottom) | Implemented | Unit tests in `aether-world` for state ids; placement logic exercised only by inspection |
| Gravity blocks (sand, red_sand, gravel, concrete powder) fall through air, water and plants, ordered by due tick | Implemented, simplified, tested | Integration test checks sand lands on the ground and sinks through water |
| Dynamic lighting (sky and block light per chunk, emissive blocks, opacity, `LightUpdate` on changes, 3×3 chunk relight) | Implemented, simplified, tested | Unit test `light_updates_follow_block_changes_and_cross_borders` in `aether-world`; golden flat light test; redstone lamp/torch light exercised by integration test
| Water flow, drying, infinite source creation and water-lava hardening (obsidian/cobblestone/stone) | Implemented, simplified, tested | Integration test `fluids_and_redstone_lite`: flow to 7 and not 8, drying, infinite source, obsidian from side water and water above lava |
| Lava flow (3 blocks horizontally, falling) | Implemented, simplified, tested | `fluids_and_redstone_lite`: lava spreads to 3 blocks and not to the 4th |
| Redstone-lite (wire power 15→0, lever toggle, redstone torch/block, redstone lamp) | Implemented, simplified, tested | `fluids_and_redstone_lite`: redstone block powers wire 15/14 and lamp, lever toggles power, removal turns the lamp off |
| Plant support (short grass, poppies, dandelions, saplings pop off) | Implemented, simplified | Code inspection only |
| Block entities, containers and crafting (chest 27 slots, furnace with lit state/progress, inventory 2×2 and table 3×3 crafting, vanilla click modes 0–4, full-window resync, block entity NBT in chunk data and packets) | Implemented, simplified, tested | Integration test `containers_crafting_chest_furnace_and_persistence` (2×2 log→planks, chest store, furnace smelt raw iron→iron ingot with lit state and properties, restart persistence, chest break drops); unit tests in `recipes.rs` and `containers.rs` |
| Official 26.3 crafting/smelting recipes (shaped, shapeless, furnace) and item tags | Implemented, tested | TSV extracted from the official server jar; unit tests in `recipes.rs`; integration crafting/smelting |
| Recipe book auto-fill, drag modes, double chests, special recipes, blasting/smoking/stonecutting/smithing, item components, other block entities | **Not implemented** | See `KNOWN_LIMITATIONS.md` |
| Redstone devices: repeaters (delay 1–4, directional output), buttons (press/release), pressure plates (players and mobs), doors (two-block placement, use toggle, redstone), trapdoors, fence gates, TNT (fuse, radius-4 explosion, chain priming) | Implemented, simplified, tested | Integration test `mechanical_blocks_redstone_devices_and_tnt`: repeater delay and directional wire/lamp, side wire unpowered, button press/lamp/release, pressure plate with player movement, door placement from item, toggle, redstone open/close, trapdoor toggle/redstone, TNT redstone ignition and chain explosion; timer persistence in `level.dat` is code inspection only |
| Comparators, observers, pistons, hoppers, dispensers, droppers, note blocks, rails, target blocks, daylight detectors, sculk sensors, copper bulbs | **Not implemented** | See `KNOWN_LIMITATIONS.md` |
| Vanilla surface material rules, features/decoration, structures, carvers, nether, end and full block-for-block seed parity | **Not implemented** | Overworld base terrain, biome placement, noise caves and noise aquifers are vanilla-exact (row above); surfaces, ores, trees/plants are still Aether approximations, carvers are absent, and the spawn search is Aether-specific (see `KNOWN_LIMITATIONS.md`) |

## Entities and gameplay

| Feature | Status | Evidence |
| --- | --- | --- |
| Passive mobs (cow, pig, sheep, chicken, rabbit): spawn packet bundle, attributes, health metadata | Implemented, tested | Integration test waits for natural spawn, hits a cow until it dies, checks drops |
| Natural passive spawning (near players on grass, cap 24, timer, gamerule + config gate) | Implemented, simplified, tested | Integration test with `spawn_passive_mobs = true` sees a mob within 16 s |
| Mob wandering AI, gravity snapping, despawn beyond 96 blocks from all players | Implemented, simplified | Code inspection; movement broadcast uses `TeleportEntity` |
| Mob melee combat, knockback-free damage, fixed drops, removal on death | Implemented, simplified, tested | Integration test verifies cow health drop, death event, drops |
| Hostile mobs (zombie, skeleton, creeper, spider): light/difficulty-gated spawning near players, chase AI, melee attacks, skeleton arrows, creeper fuse and explosion, daylight burn, peaceful removal | Implemented, simplified, tested partially | Integration test `hostile_mobs_ai_arrows_explosions_and_persistence` covers summoned zombie chase and melee, creeper blast, skeleton arrow and melee kills; natural spawning rules, daylight burn, peaceful removal and spider are code inspection only |
| Entity persistence (mobs and item entities saved in chunk `entities` NBT, reloaded when the chunk is sent) | Implemented, simplified, tested | `hostile_mobs_ai_arrows_explosions_and_persistence` restarts the server and sees the saved zombie again |
| Pathfinding, knockback, variants, breeding, taming, equipment, explosion packet/sounds, arrow gravity, other hostile types | **Not implemented** | See `KNOWN_LIMITATIONS.md` |
| Player spawning bundle, metadata, attributes, tab list, join/leave broadcast | Implemented, tested | Integration tests (join, visibility, leave) |
| Player movement validation and broadcast snapshots | Implemented, simplified, tested | Integration tests move players and read `TeleportEntity` |
| Item entities (drop, gravity, pickup, despawn) | Implemented, simplified, tested | Integration test drops an item, picks it up, sees it in inventory |
| Survival: fall damage, void damage, hunger, regeneration, starvation, death, respawn | Implemented, simplified, tested partially | Integration tests cover death/respawn and keepInventory; hunger/fall by inspection |
| PvP gamerule and player-vs-player damage | Implemented | Code inspection; unit tests for gamerules |
| Inventory (46 slots, stack merge, sync) | Implemented, simplified, tested | Integration tests for `/give`, placement consumption, drop, pickup, `/clear`, `keepInventory` |
| Item components, armor, food use, tools/durability, containers beyond chest/furnace/crafting table, single chest only | **Not implemented** | 46-slot array with item id and count only |
| Weather state (clear/rain/thunder, duration timer, join sync, persistence of state and timer) | Implemented, simplified, tested | Integration test checks `/weather`, game events, timed clear, `level.dat` flags, and restart restoring rain with a decreasing timer |
| Game rules (`doDaylightCycle`, `doMobSpawning`, `doWeatherCycle`, `keepInventory`, `naturalRegeneration`, `pvp`) | Implemented, tested partially | Integration test sets/reads rules, checks `keepInventory` and persistence |
| Block entities saved in chunk NBT (`block_entities`) | Implemented, simplified, tested | `containers_crafting_chest_furnace_and_persistence` keeps a chest and a furnace across a restart (items and timers); `aether-world` chunk NBT tests cover extras |

## Commands, chat and access control

| Feature | Status | Evidence |
| --- | --- | --- |
| Command tree sent in configuration | Implemented, tested | `command_tree_is_well_formed` unit test; decoded at login |
| Command execution (27 commands) | Implemented, tested partially | Integration tests cover help, list, say, seed, time, gamemode, give, tp, setblock, fill, kill, clear, msg, summon, gamerule, weather, difficulty, save, stop, op, deop, ban, pardon, banlist, whitelist |
| `/summon` passive and hostile mobs (cow, pig, sheep, chicken, rabbit, zombie, skeleton, creeper, spider) with relative coordinates | Implemented, tested | Integration tests spawn a cow and hostile mobs with `~` coordinates |
| `/tp` player-to-player and coordinates, `~` relative, 4-argument form | Implemented, tested | Integration tests cover `/tp Bob` and `/tp Bob 8 ~ 8` |
| Selectors `@s`, `@p`, `@a`, `@r` | Implemented for `/kill` and `/clear`, tested partially | Integration test covers `/clear @s`; code inspection for the rest |
| Contextual tab completion | Implemented, tested partially | Unit tests in `commands.rs`; integration test checks `/ga` returns `gamemode` and `gamerule` |
| Chat (`/say`, system messages, join/leave, death messages) | Implemented, tested | Integration tests read chat NBT |
| Permissions (operator list), duplicate-name and ban/whitelist checks at login | Implemented, tested | Integration tests cover op-only commands, ban, whitelist |
| Persistent access lists (`world/access.json`) | Implemented, tested | Integration test checks ops and whitelist entries in `access.json` after `/whitelist add` and the duplicate-add message; the gameplay test restarts the server with that file present. Loading and precedence over config are covered by unit test `access_file_roundtrip` |
| Command tree runtime parsing (Brigadier), `/execute`, signed chat | **Not implemented** | Simple whitespace parser |
| Source RCON server (`rcon_enabled`, `rcon_bind`, `rcon_password`) with auth and console commands | Implemented, simplified, tested | `ops_reload_rcon_and_http_metrics`: wrong password refused, auth accepted, `list`, unknown command, `stop`; restart needed to change RCON keys |
| Optional HTTP Prometheus endpoint (`http_metrics_bind`, `GET /metrics`) | Implemented, simplified, tested | Same test: 200 with `aether_tps`/`aether_online` on `/metrics`, 404 on other paths; no auth/TLS |
| Live configuration reload via console/RCON `reload` (MOTD, max players, difficulty, default gamemode, autosave, keep-alive, passive spawning) | Implemented, simplified, tested | Same test: edited `aether.toml`, `reload` reply, RCON `list` shows new capacity, status ping shows new MOTD and max players; restart-only fields are kept and logged |

## Persistence

| Feature | Status | Evidence |
| --- | --- | --- |
| Anvil region files, atomic writes | Implemented, tested | Integration restart tests; `aether-storage` unit tests |
| Chunk `entities` (mobs, items) and `block_entities` (chests, furnaces) with items, written on save/eviction/shutdown | Implemented, simplified, tested | Restart tests in `containers_crafting_chest_furnace_and_persistence` and `hostile_mobs_ai_arrows_explosions_and_persistence` |
| `level.dat` (time, spawn, game rules, raining/thundering, `aether_redstone_timers`, DataVersion 5023) | Implemented, tested partially | Integration test reads `Data.GameRules` and weather fields after restart; redstone timers are code inspection only |
| Player `.dat` (position, rotation, health, food, gamemode, inventory, selected slot) | Implemented, tested | Integration tests verify inventory and block edits after restart |
| `world/access.json` (ops, whitelist, bans, whitelist enabled) | Implemented, tested | Integration test and `access_file_roundtrip` unit test |
| Backups, region compaction, stats/advancements/session lock files | **Not implemented** | — |

## Testing and tooling

| Item | Status |
| --- | --- |
| Unit tests | 83 unit tests across workspace crates (92 test functions including the 9 integration tests); all pass |
| End-to-end integration tests | 9 tests launching the real binary: status/legacy/version, full session/commands/persistence, terrain/survival/items/unload, mobs/water/weather/gamerules/completion/restart weather timer, containers/crafting/chest/furnace/persistence, fluids/redstone-lite, hostile mobs/AI/persistence, mechanical blocks/repeaters/buttons/plates/doors/trapdoors/TNT, live reload/RCON/HTTP metrics |
| Benchmarks | `tools/benchmark` (chunk encoding, packets, AES); results in `BENCHMARKS.md` |
| Official vanilla 26.3 client run | **Not done** |
| Online-mode end-to-end test | **Not done** |
| Load tests, fuzzing | **Not done** |
| CI | Workflow added in `.github/workflows/ci.yml` (Ubuntu + Windows: build, tests, clippy); not run yet |
| Platforms run | Windows x64, Rust stable |

## Command reference

In game (27): `ban`, `banlist`, `clear`, `deop`, `difficulty`, `fill`, `gamerule`, `gamemode`,
`give`, `help`, `kill`, `list`, `msg`, `op`, `pardon`, `save`, `say`, `seed`, `setblock`, `stop`,
`summon`, `tell`, `time`, `tp`, `w`, `weather`, `whitelist`.

Console and RCON: `stop`/`end`, `save`, `list`, `metrics`, `say <message>`, `reload`. RCON is off by default (`rcon_enabled = false`, password required).
