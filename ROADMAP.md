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

- Overworld generator step 1 of the native vanilla 26.3 port: base terrain, biome cells and
  aquifers come from the official 26.3 worldgen data (RNG, Perlin/Smeared/Blended noise, full
  density router, 56 multi-noise biomes and `NoiseBasedAquifer`), tested against official
  server jar fixtures (1,005 biome points and 3 chunks block for block); Aether adds approximate
  surface layers with deepslate below y = 0, bedrock, ore bands with deepslate variants, stone
  blobs, trees (oak, birch, spruce, dark oak, acacia, jungle, cherry, swamp oak, pale oak),
  giant mushrooms, cactus, flowers, ferns, dead bushes, seagrass and frozen-ocean ice.
- Passive mobs (cow, pig, sheep, chicken, rabbit): natural spawning near players (config and
  gamerule gated), wandering AI, melee combat, drops, join visibility.
- Gravity blocks (sand, red sand, gravel, concrete powder), simplified water flow, plant support.
- Block placement state helpers for logs, stairs and slabs; improved drop table.
- Game rules (`doDaylightCycle`, `doMobSpawning`, `doWeatherCycle`, `keepInventory`,
  `naturalRegeneration`, `pvp`) with `level.dat` persistence.
- Weather state with join sync, timed clear and persistence.
- New commands: `/gamerule`, `/summon`, `/weather <state> [seconds]`, `/tp <player> <x> <y> <z>`
  with relative coordinates; selectors for `/kill` and `/clear`; contextual tab completion.

## Phase 5 — Next priorities (Partial)

1. **Verify with the official vanilla 26.3 client** and fix visual or protocol differences
   (spawn packets, chunk light, metadata, inventories, movement). — **Planned** (not done).
2. **Chunk light updates** — **Done (simplified)**: sky and block light are computed per chunk
   (breadth-first propagation, opacity and emission tables), emissive blocks (torches, lava,
   glowstone, lanterns, redstone lamps/torches, ...) light their surroundings, block changes
   recompute the 3×3 chunks around them and send `LightUpdate` packets. No incremental light
   engine, no smooth lighting.
3. **Containers and block entities** — **Done (simplified)**: chest (27 slots), furnace (smelt,
   fuel, lit state and progress properties), crafting table 3×3 and inventory 2×2 grids, the
   vanilla container click protocol (left/right/shift/number/drop modes with full window
   resync), shaped/shapeless crafting and furnace smelting from official 26.3 recipe data, block
   entity persistence in chunk NBT and chunk packets. No item components, single chests only, no
   drag modes, no special recipes or other stations (blasting, smoking, stonecutter, smithing).
4. **Hostile mobs and real AI** — **Done (simplified)**: zombie, skeleton, creeper and spider
   spawn on solid ground in the dark 24..48 blocks from players (light and difficulty gated),
   chase and attack with melee, skeletons shoot arrow entities, creepers light a fuse and explode
   (blocks and player damage), zombies and skeletons burn in daylight, peaceful removes hostiles,
   and mobs plus item entities are saved to and reloaded from chunk NBT. No pathfinding,
   knockback, equipment, variants or explosion packet.
5. **Redstone and mechanical blocks**, scheduled block/fluid ticks, lava flow, water source
   regeneration and drying — **Done (simplified)** for the planned subset: scheduled block checks
   (gravity, water, lava, plants), water spread with drying and infinite source creation, lava
   spread with obsidian/cobblestone/stone hardening, redstone wire power 15→0, lever, redstone
   torch, redstone block, redstone lamp, repeaters (delay 1–4, output only to the block in front,
   scheduled switch), buttons (press on use, 20 ticks stone / 30 ticks wood), pressure plates
   (players and mobs, always power 15), doors (two-block placement from the item, use toggle,
   redstone opens and closes), trapdoors and fence gates (use toggle, redstone opens and closes),
   and TNT (ignited by redstone or flint and steel, 80-tick fuse, radius-4 explosion, chain
   priming; explosions deal player damage but have no packet, particles or sound). No comparators,
   observers, pistons, hoppers, dispensers, droppers, note blocks, rails, target blocks or copper
   bulbs. Pending timers (buttons, repeater delays, TNT fuses) are saved in `level.dat`.
6. **More worldgen and dimensions** — **Partial**: step 1 of vanilla worldgen is done in
   `crates/world/src/vanilla/` (Xoroshiro128++, Perlin/Smeared/Blended noise, full overworld
   density-function router, climate sampling, 56-biome multi-noise lookup with the vanilla
   R-tree, noise aquifers with water/lava levels and flooded caves), with tests against the
   official 26.3 server jar. The default generator now uses this vanilla base terrain and biome
   cells. Remaining: vanilla surface material rules, features/decoration, structures, carvers,
   full block-for-block world parity, nether and end with dimension switching.
7. **Operations and scale** — **Partial**: encoded chunk packet cache (validated per chunk block/
   light version and block entity version), chunk batch flow control (`ChunkBatchReceived`
   chunks per tick, at most four unacknowledged batches, timeout for clients that never answer),
   live configuration reload (`reload` on the console or RCON: MOTD, max players, difficulty,
   default gamemode, autosave, keep-alive timeout and passive spawning; restart-only settings are
   kept and logged), minimal Source RCON server (`rcon_*` config keys), optional Prometheus-style
   HTTP endpoint (`http_metrics_bind`, `GET /metrics`), and a GitHub Actions CI workflow
   (`.github/workflows/ci.yml`, Ubuntu and Windows build, tests and clippy). Permission groups,
   load testing and Linux/macOS validation remain **Planned**.

## Out of scope for now

- Plugin/mod APIs, proxy forwarding protocols, scoreboard/teams, advanced anti-cheat, Java
  compatibility, importing vanilla worlds, Mojang account chat reporting.
