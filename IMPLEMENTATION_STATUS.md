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

## World and blocks

| Feature | Status | Evidence |
| --- | --- | --- |
| Flat superflat generator and chunk encoder | Implemented, tested | `flat_chunk_packet_matches_vanilla_capture` in `aether-world`; existing integration tests |
| Seeded `default` multi-biome overworld (44 biomes from climate fields, oceans/rivers/beaches, mountains, biome surface layers, deepslate, bedrock, caves with lava, ore bands, trees and ground cover, ice) | Implemented, vanilla-style rules, tested | Tests in `aether-world`: `terrain_generator_produces_ground_water_and_valid_packet`, `terrain_generator_has_biomes_ores_caves_and_vegetation`, `terrain_biomes_cover_multiple_climates`, `terrain_chunk_biomes_match_network_and_disk`; integration tests decode terrain chunks, valid biome ids and fluid counts |
| Chunk network encoding (sections, 4×4×4 biome containers, heightmaps, light) | Implemented, tested | Decoder in integration tests reads real chunks and biome palettes; round-trip unit tests |
| Chunk load/save (Anvil region, palette and direct state storage, biome palette/data) | Implemented, tested | Integration tests restart and verify block edits; `aether-world`/`aether-storage` unit tests including biome NBT roundtrip |
| Chunk unload from memory + `ForgetLevelChunk` | Implemented, tested | Integration test `terrain_survival_items_death_commands_and_unload` |
| View chunks kept in memory (clean generated chunks, dirty chunks saved before eviction) | Implemented, simplified | Code inspection; mob/AI queries in the gameplay integration test rely on it without regenerate storms |
| Block place/break, block update broadcasts | Implemented, tested | Integration tests; block drops in survival |
| Drop table (stone→cobblestone, grass→dirt, ores→resource, leaves→sapling, etc.) | Implemented, tested partially | Unit/integration tests cover stone, dirt, coal; rest by code inspection |
| Block placement state helpers (log axis, stair facing/half, slab top/bottom) | Implemented | Unit tests in `aether-world` for state ids; placement logic exercised only by inspection |
| Gravity blocks (sand, red_sand, gravel, concrete powder) fall through air, water and plants, ordered by due tick | Implemented, simplified, tested | Integration test checks sand lands on the ground and sinks through water |
| Water spread (source spreads up to 7 blocks, falls straight down) | Implemented, simplified, tested | Integration test checks horizontal and falling water levels |
| Plant support (short grass, poppies, dandelions, saplings pop off) | Implemented, simplified | Code inspection only |
| Block entities, containers, redstone, lava flow, light updates, block ticks beyond gravity/water/plants | **Not implemented** | See `KNOWN_LIMITATIONS.md` |
| Structures, ravines, full aquifers, nether, end, vanilla noise-router parity and seed compatibility | **Not implemented** | Overworld only; generator is Aether's own noise implementation (see `KNOWN_LIMITATIONS.md`) |

## Entities and gameplay

| Feature | Status | Evidence |
| --- | --- | --- |
| Passive mobs (cow, pig, sheep, chicken, rabbit): spawn packet bundle, attributes, health metadata | Implemented, tested | Integration test waits for natural spawn, hits a cow until it dies, checks drops |
| Natural passive spawning (near players on grass, cap 24, timer, gamerule + config gate) | Implemented, simplified, tested | Integration test with `spawn_passive_mobs = true` sees a mob within 16 s |
| Mob wandering AI, gravity snapping, despawn beyond 96 blocks from all players | Implemented, simplified | Code inspection; movement broadcast uses `TeleportEntity` |
| Mob melee combat, knockback-free damage, fixed drops, removal on death | Implemented, simplified, tested | Integration test verifies cow health drop, death event, drops |
| Mob persistence across restarts, variants, breeding, hostile mobs, projectiles | **Not implemented** | Mobs live only in memory |
| Player spawning bundle, metadata, attributes, tab list, join/leave broadcast | Implemented, tested | Integration tests (join, visibility, leave) |
| Player movement validation and broadcast snapshots | Implemented, simplified, tested | Integration tests move players and read `TeleportEntity` |
| Item entities (drop, gravity, pickup, despawn) | Implemented, simplified, tested | Integration test drops an item, picks it up, sees it in inventory |
| Survival: fall damage, void damage, hunger, regeneration, starvation, death, respawn | Implemented, simplified, tested partially | Integration tests cover death/respawn and keepInventory; hunger/fall by inspection |
| PvP gamerule and player-vs-player damage | Implemented | Code inspection; unit tests for gamerules |
| Inventory (46 slots, stack merge, sync) | Implemented, simplified, tested | Integration tests for `/give`, placement consumption, drop, pickup, `/clear`, `keepInventory` |
| Crafting, smelting, container windows, item components, armor, food use, tools/durability | **Not implemented** | Single 46-slot array, no component data |
| Weather state (clear/rain/thunder, duration timer, join sync, persistence of state and timer) | Implemented, simplified, tested | Integration test checks `/weather`, game events, timed clear, `level.dat` flags, and restart restoring rain with a decreasing timer |
| Game rules (`doDaylightCycle`, `doMobSpawning`, `doWeatherCycle`, `keepInventory`, `naturalRegeneration`, `pvp`) | Implemented, tested partially | Integration test sets/reads rules, checks `keepInventory` and persistence |
| Mobs saved in chunk NBT | **Not implemented** | `entities` list is empty for new chunks; existing list preserved |

## Commands, chat and access control

| Feature | Status | Evidence |
| --- | --- | --- |
| Command tree sent in configuration | Implemented, tested | `command_tree_is_well_formed` unit test; decoded at login |
| Command execution (27 commands) | Implemented, tested partially | Integration tests cover help, list, say, seed, time, gamemode, give, tp, setblock, fill, kill, clear, msg, summon, gamerule, weather, difficulty, save, stop, op, deop, ban, pardon, banlist, whitelist |
| `/summon` passive mobs with relative coordinates | Implemented, tested | Integration test spawns a cow with `~` coordinates |
| `/tp` player-to-player and coordinates, `~` relative, 4-argument form | Implemented, tested | Integration tests cover `/tp Bob` and `/tp Bob 8 ~ 8` |
| Selectors `@s`, `@p`, `@a`, `@r` | Implemented for `/kill` and `/clear`, tested partially | Integration test covers `/clear @s`; code inspection for the rest |
| Contextual tab completion | Implemented, tested partially | Unit tests in `commands.rs`; integration test checks `/ga` returns `gamemode` and `gamerule` |
| Chat (`/say`, system messages, join/leave, death messages) | Implemented, tested | Integration tests read chat NBT |
| Permissions (operator list), duplicate-name and ban/whitelist checks at login | Implemented, tested | Integration tests cover op-only commands, ban, whitelist |
| Persistent access lists (`world/access.json`) | Implemented, tested | Integration test checks ops and whitelist entries in `access.json` after `/whitelist add` and the duplicate-add message; the gameplay test restarts the server with that file present. Loading and precedence over config are covered by unit test `access_file_roundtrip` |
| Command tree runtime parsing (Brigadier), `/execute`, signed chat, RCON, HTTP metrics | **Not implemented** | Simple whitespace parser |

## Persistence

| Feature | Status | Evidence |
| --- | --- | --- |
| Anvil region files, atomic writes | Implemented, tested | Integration restart tests; `aether-storage` unit tests |
| `level.dat` (time, spawn, game rules, raining/thundering, DataVersion 5023) | Implemented, tested | Integration test reads `Data.GameRules` and weather fields after restart |
| Player `.dat` (position, rotation, health, food, gamemode, inventory, selected slot) | Implemented, tested | Integration tests verify inventory and block edits after restart |
| `world/access.json` (ops, whitelist, bans, whitelist enabled) | Implemented, tested | Integration test and `access_file_roundtrip` unit test |
| Runtime config reload, backups, region compaction, stats/advancements/session lock files | **Not implemented** | — |

## Testing and tooling

| Item | Status |
| --- | --- |
| Unit tests | 60+ across workspace crates; all pass |
| End-to-end integration tests | 4 tests launching the real binary: status/legacy/version, full session/commands/persistence, terrain/survival/items/unload, mobs/water/weather/gamerules/completion/restart weather timer |
| Benchmarks | `tools/benchmark` (chunk encoding, packets, AES); results in `BENCHMARKS.md` |
| Official vanilla 26.3 client run | **Not done** |
| Online-mode end-to-end test | **Not done** |
| Load tests, fuzzing, CI | **Not done** |
| Platforms run | Windows x64, Rust stable |

## Command reference

In game (27): `ban`, `banlist`, `clear`, `deop`, `difficulty`, `fill`, `gamerule`, `gamemode`,
`give`, `help`, `kill`, `list`, `msg`, `op`, `pardon`, `save`, `say`, `seed`, `setblock`, `stop`,
`summon`, `tell`, `time`, `tp`, `w`, `weather`, `whitelist`.

Console: `stop`/`end`, `save`, `list`, `metrics`, `say <message>`.
