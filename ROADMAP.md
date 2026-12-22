# Roadmap

Status legend: **Done** = implemented and covered by tests; **Partial** = implemented with the
simplifications listed in `KNOWN_LIMITATIONS.md`; **Planned** = not implemented.

## Phase 1 — Protocol foundation (Done)

- Protocols 777 status, legacy ping and login (offline tested, online unit-tested).
- Compression, encryption, configuration replay with official 26.3 data.
- Play entry sequence and chunk/light encoding (flat path byte-identical to vanilla captures).
- Seeded terrain generator, Anvil persistence, `level.dat`, player data.

## Phase 2 — Single-player survival core (Done, simplified)

- Join/leave visibility for multiple players, movement broadcasts, chat.
- Block placing/breaking, inventory, item drops and pickup, death and respawn.
- Survival damage (fall, void, starvation), hunger, natural regeneration.
- Commands for time, gamemode, give, teleport, setblock, fill, kill, message, save, stop.

## Phase 3 — Operations and persistence (Done)

- Operator, whitelist, ban and pardon commands with login checks.
- Persistent access lists in `world/access.json` (override config values when present).
- Autosave, clean shutdown, chunk eviction and `ForgetLevelChunk`, reload after restart.

## Phase 4 — World and gameplay expansion (Current, Done with simplifications)

- Multi-biome overworld generator modelled on vanilla 26.3: 44 biomes from climate fields
  (oceans, rivers, beaches, plains, forests, taiga, snowy lands, desert, savanna, badlands,
  jungles, swamp, cherry grove, meadow, mushroom fields, mountains and peaks), biome surface
  layers with deepslate below y = 0, noise caves with lava below y = -54, ore bands with
  deepslate variants, stone blobs, biome trees (oak, birch, spruce, dark oak, acacia, jungle,
  cherry, swamp oak), giant mushrooms, cactus, flowers, ferns, dead bushes, seagrass and ice.
- Passive mobs (cow, pig, sheep, chicken, rabbit): natural spawning near players (config and
  gamerule gated), wandering AI, melee combat, drops, join visibility.
- Gravity blocks (sand, red sand, gravel, concrete powder), simplified water flow, plant support.
- Block placement state helpers for logs, stairs and slabs; improved drop table.
- Game rules (`doDaylightCycle`, `doMobSpawning`, `doWeatherCycle`, `keepInventory`,
  `naturalRegeneration`, `pvp`) with `level.dat` persistence.
- Weather state with join sync, timed clear and persistence.
- New commands: `/gamerule`, `/summon`, `/weather <state> [seconds]`, `/tp <player> <x> <y> <z>`
  with relative coordinates; selectors for `/kill` and `/clear`; contextual tab completion.

## Phase 5 — Next priorities (Planned)

1. **Verify with the official vanilla 26.3 client** and fix visual or protocol differences
   (spawn packets, chunk light, metadata, inventories, movement).
2. **Chunk light updates**: block light for torches/glowing blocks, sky light propagation on block
   changes, section light resend.
3. **Containers and block entities**: chests, furnaces, crafting table, inventory click protocol,
   item components, crafting/smelting recipes.
4. **Hostile mobs and real AI**: spawn rules by light/dimension, targeting, attacks, projectiles,
   knockback, despawn rules, saving mobs and item entities to chunk NBT.
5. **Redstone and mechanical blocks**, scheduled block/fluid ticks, lava flow, water source
   regeneration and drying.
6. **More worldgen and dimensions**: structures, ravines and full aquifers, full vanilla
   noise-router parity so seeds match vanilla, nether and end with dimension switching.
7. **Operations and scale**: live config reload, RCON or HTTP metrics, chunk encoding cache,
   chunk batch flow control, permission groups, load testing, CI, Linux/macOS validation.

## Out of scope for now

- Plugin/mod APIs, proxy forwarding protocols, scoreboard/teams, advanced anti-cheat, Java
  compatibility, importing vanilla worlds, Mojang account chat reporting.
