# Known limitations

This file lists what Aether Server does **not** do or does only in a simplified way. It matches
the code at the time of writing; see `IMPLEMENTATION_STATUS.md` for what is verified.

## Compatibility status

- The official vanilla 26.3 client was **not** connected to Aether Server during development.
  Wire compatibility is based on official 26.3 data-generator reports, byte-identical comparison
  with packets and chunks captured from a vanilla 26.3 server, and two independent test clients
  (Rust and Python). Expect visual or behavioural gaps in a real client.
- Online-mode (`online_mode = true`) is implemented (encryption, AES, server hash, `hasJoined`
  over HTTPS) and unit-tested, but the full flow against the Mojang session server and a Mojang
  account was not run in this environment. Offline mode is the tested mode.

## World generation

- Two generators exist, selected by `level_type`:
  - `flat`: bedrock y = -64, dirt at -63 and -62, grass block at -61, air above, plains biome.
  - `default`: a multi-biome overworld modelled on vanilla 26.3. Climate fields (continentalness,
    erosion, temperature, humidity, weirdness and rivers) select 44 overworld biomes: oceans
    (cold, frozen, lukewarm, warm and deep variants), beaches, stony shore, rivers, plains,
    sunflower plains, forests, taiga, snowy lands, ice spikes, desert, savanna, badlands,
    jungles, swamp, cherry grove, meadow, mushroom fields, windswept hills/forest, grove, snowy
    slopes and frozen/jagged/stony peaks. Height follows continental shelves, coastal plains,
    rolling hills and mountains (about y = 20..220) with sea level 63. Columns have biome surface
    layers (grass, sand, red sand with terracotta bands, snow, gravel, stone, mycelium, clay,
    podzol) over stone with deepslate below y = 0 and bedrock at y = -64. Cell-interpolated 3D
    noise carves cheese caves and spaghetti tunnels, with lava below y = -54 and water in caves
    under oceans. Ores follow vanilla-like vein counts, sizes and triangular height ranges (coal,
    iron, copper, gold, redstone, lapis, diamond, and emerald in mountains) with deepslate
    variants below y = 0, plus stone blobs (andesite, diorite, granite, tuff, dirt, gravel).
    Trees (oak, birch, spruce, dark oak, acacia, jungle, cherry, swamp oak), giant mushrooms,
    cacti, flowers, grass, ferns, dead bushes, seagrass and ice on frozen water are placed per
    biome.
- Biome ids are stored per 4×4×4 cell (64 cells per section), sent in the chunk biome
  containers and saved in Anvil NBT. The generator is deterministic per seed, but it is **not**
  Mojang's noise router and not a full vanilla worldgen port: climate and density fields are
  Aether's own Perlin noise, terrain is a height field plus noise caves (no vanilla
  density-function splines or beardifier), aquifers are approximated by cave water under oceans
  (no local water tables), trees and plants are clipped to their own chunk, and there are no
  ravines, carvers, structures, villages, ocean monuments or biome-specific mob spawns. Seeds
  therefore do not produce the same world as vanilla.
- The nether and the end do not exist. Only `minecraft:overworld` is playable; no portals or
  dimension travel.
- Lighting is static. The flat-world light layout matches vanilla captures; the default generator
  computes per-section sky light from the column heightmap (trees count as blockers, cave air
  below the surface keeps the column's sky light) and there is no block light. Placing or
  breaking blocks does not update sky or block light, and there is no light propagation. Ores,
  caves and trees are sent with the chunk; torches and glowing blocks do not emit light.
- World height is the standard 26.3 range (-64 to 319); the default generator fills terrain up to
  about y = 240 with trees, and higher sections are air.

## Blocks and simulation

- Only the blocks listed in the drop table (see `core.rs::block_drop`) have accurate drops; they
  produce one item without tool requirements, shears, silk touch, fortune, experience or random
  amounts. Grass drops dirt, stone drops cobblestone, deepslate drops cobbled deepslate, ores
  (including deepslate variants) drop their resource item, oak and birch leaves drop a sapling
  (other leaves drop themselves), grass/ferns drop wheat seeds, and blocks without a matching
  item drop nothing. Generated flowers, mushrooms, cactus, dead bushes and seagrass drop
  themselves.
- Block breaking is instant on start/finish regardless of hardness or tools; there are no tool
  speeds, durability, particles, sounds or experience. Bedrock cannot be broken; other normally
  unbreakable blocks are not specially protected except as listed.
- Block placement computes properties for logs (`axis` from the clicked face), stairs (`facing`
  from yaw, `half` from the clicked face, `shape=straight`) and slabs (`type` top/bottom from the
  clicked face). Other block properties, stair corner shapes, double slabs, waterlogging, door
  halves and neighbour-dependent states are not computed or preserved.
- Gravity blocks (`sand`, `red_sand`, `gravel`, concrete powder) fall one block every two ticks by
  moving the block itself; there is no falling-block entity, smooth motion or damage. They fall
  through air, water and plants, replacing them.
- Water flow is simplified: a source spreads horizontally up to 7 blocks and falling water
  (level 8) drops straight down until it lands. Water never dries up when its source is removed,
  flowing levels are not recomputed after nearby changes, ocean water only reacts when a nearby
  block change schedules it, and waterlogging, infinite sources and water-lava interactions do not
  exist. Lava does not flow.
- Short grass, poppies, dandelions and saplings pop off when their supporting block is removed and
  drop their item. Other plants and support rules (cactus, sugar cane, vines, torches, doors,
  beds, etc.) are not simulated.
- No redstone, pistons, TNT, hoppers, dispensers, note blocks, block entities (chests, signs,
  furnaces, banners, etc.), block ticks beyond the gravity/water/plant checks, or TileEntity data.
- No block entities are stored, sent or saved; chunk `block_entities` lists are always empty.

## Entities, mobs and gameplay

- Passive mobs exist: cow, pig, sheep, chicken and rabbit. They spawn naturally on grass 12..32
  blocks from a random player when `spawn_passive_mobs = true` and gamerule `doMobSpawning` is
  true (one attempt every 3 seconds, up to 24 mobs), and despawn when no player is within 96
  blocks. They have simple wandering AI (no pathfinding, jumping only as one-block height steps,
  no avoidance beyond water/cliffs), gravity snapping, fixed health and fixed drops.
- Mobs are not saved to disk; they are lost on restart. Chunk NBT `entities` lists are not
  populated. Variant data (sheep wool colour, rabbit type, baby flag), breeding, taming, leads,
  riding, sounds, animations, head rotation packets and knockback are not modelled. Hostile mobs
  (zombies, skeletons, creepers, spiders, etc.), NPCs, projectiles and experience orbs are not
  implemented. Mobs do not attack players and players deal a fixed 2 hearts per hit (4 health
  points). A player who joins while a mob is outside 128 blocks receives its spawn bundle when they
  come within 128 blocks (refreshed every half second), and the entity is removed from their
  client beyond 140 blocks.
- Other players are visible as entities (tab list, spawn bundle, metadata, attributes). When a
  player or mob moves or rotates, observers within range receive a `TeleportEntity` snapshot with
  the new position and rotation (no relative move packets, no velocity, no interpolation, no
  separate head-rotation packets). Idle position packets that repeat the same position are not
  re-broadcast.
- No physics or collision detection for players. The server accepts movement positions within
  limits, kicks NaN/infinite values, teleports back when a single movement packet moves more than
  10 blocks (squared distance > 100) and resends chunks across chunk borders. There is no speed
  limit based on velocity, no per-tick accumulation, no anti-flight check, no block collision check
  and no swimming. Fall damage is simplified to accumulated downward movement when `on_ground`
  with a 3-block allowance.
- Survival mechanics are simplified: fall damage above 3 blocks, void damage below y = -80,
  hunger drains one point every 20 seconds, natural regeneration above 18 food when gamerule
  `naturalRegeneration` is true, starvation at 0 food; death drops the inventory as item entities
  (unless gamerule `keepInventory` is true); `Client Command` action 0 respawns at world spawn
  and resyncs the inventory. Armour, status effects, shields, attack cooldowns, critical hits,
  weapon damage values, eating/using food, buckets, bows and durability are not modelled.
- PvP damage is controlled by the `pvp` gamerule. `/kill` bypasses creative invulnerability like
  vanilla; other players see hurt/death/respawn through broadcast hurt/death events, health
  metadata and a teleport on respawn.
- Inventory is a single 46-slot array with item id and count only. Item data components are never
  encoded. There are no container windows, crafting, smelting, enchanting, anvils, trading,
  armour slots, offhand use or drag/click handling; the drop-key action (Q / Ctrl+Q) spawns an
  item entity in front of the player, and broken blocks in survival drop item entities. Dropped
  item entities and mob drops have simple gravity/ground physics, are picked up within 1.5 blocks
  after a short delay and despawn after 5 minutes; they are not saved to disk.
- `/give` places stacks in the hotbar first, then the main inventory, merges into existing stacks,
  clamps count to 1..64 and ignores item components (`give stone 3` uses registry ids).
- Gamemode changes update abilities and broadcast game event + player info, but adventure/spectator
  restrictions are not enforced beyond spectator being unable to break/place and creative not
  consuming items. Creative flight physics are client-side only.
- Difficulty is stored and broadcast but has no gameplay effect beyond the console/config value.
- Chat is plain system chat (`{"text": ...}` or string tags). Signed messages, message
  signatures, acknowledgements, chat reports and command argument signatures are parsed but not
  validated; chat is rendered as system chat and is not reported to Mojang.
- Weather is a stored state (clear, rain, thunder) with an optional timer. `/weather` broadcasts
  the vanilla game events, new players receive the current state, and the state plus the
  remaining timer are saved in `level.dat` and restored on start. There are no rain particles,
  sounds, lightning, wetness or natural random weather
  cycles; a weather timer counts down only while gamerule `doWeatherCycle` is true and returns to
  clear when it ends. `/weather` without a duration uses 5 minutes.
- Game rules: only `doDaylightCycle`, `doMobSpawning`, `doWeatherCycle`, `keepInventory`,
  `naturalRegeneration` and `pvp` exist. They are saved in `level.dat` and loaded on start.
- Commands: 27 commands, implemented with simple whitespace parsing rather than a Brigadier
  runtime. The command tree advertises argument types for client completion, and the server
  handles completion for command names plus players, selectors (`/kill`, `/clear`), game modes,
  items (`/give`), passive mobs (`/summon`), weather, difficulty, time, game rules and whitelist
  subcommands. Items and mobs are suggested without the `minecraft:` prefix; coordinate and NBT
  completion is not provided.
- `/tp` supports `/tp <player>`, `/tp <player> <target>`, `/tp <x> <y> <z>` and
  `/tp <player> <x> <y> <z>` with absolute or `~` relative coordinates for the executor. There is
  no rotation argument, no separate `/teleport` facing syntax and no selectors in `/tp`.
  `/kill` and `/clear` accept player names and `@s`, `@p`, `@a`, `@r`; other commands accept names
  only. There is no `/execute`, `/effect`, `/xp`, `/title`, `/tellraw`, `/setworldspawn`,
  `/particle`, `/playsound` or `/locate`.
- `/summon` only creates the five passive mobs; other entity types are rejected with a message.
- No permissions beyond the `ops` list; no ranks, no LuckPerms-style system.

## Persistence

- Only chunks that were modified (dirty) are saved to Anvil region files. Untouched chunks are
  regenerated on next start; saved terrain edits persist.
- The chunk NBT writer emits the fields needed by Aether: Status full, sections with block
  states (palette while at most 256 distinct states, otherwise direct 16-bit global ids), biome
  palettes, SkyLight, Heightmaps (all four names carry Aether's top-non-air formula), WorldSurface
  heightmaps, PostProcessing, isLightOn, empty `block_entities`, `block_ticks` and `fluid_ticks`
  lists, `structures`, DataVersion 5023 and an empty `entities` list for new chunks. It does not
  reproduce every field a vanilla 26.3 server writes; entities and mobs are never populated (an
  existing `entities` list from a loaded chunk is preserved unchanged), and there is no scheduled
  tick or structure data beyond the empty skeleton.
- World files written by Aether were not loaded in a vanilla 26.3 server; interoperability is not
  claimed.
- A chunk loaded from a region file keeps its original NBT compound; saving overwrites the keys
  Aether models and preserves other top-level keys, including an existing `entities` list. The
  block state reader accepts palette and direct (global id) storage, but unloaded chunks always
  come from the configured generator, so importing a vanilla-created world is not supported (only
  Aether-generated or Aether-saved worlds are supported).
- Chunks in a player's view square are kept in memory while in view: chunks loaded from disk are
  marked clean until modified, and freshly generated chunks are stored as clean chunks (never
  saved) so block and mob queries do not regenerate them. Chunks outside every player's view
  square are evicted from memory every 5 seconds after dirty chunks are saved; `ForgetLevelChunk`
  is sent when chunks leave a player's view. View distance is fixed at start (2..8) and cannot be
  changed at runtime.
- `level.dat` is a minimal 26.3-shaped file plus Aether's `GameRules`, `raining` and `thundering`
  fields. Vanilla auxiliary data files (world clocks, game rules outside the six supported names,
  random sequences, raids, world border, scoreboard, chunk tickets, stats,
  advancements, session lock) are not written.
- Player data is a simplified `.dat` file. Effects, ender chest, advancements, statistics, recipe
  book, score, air, fire, attributes, spawn tracking and many other fields are not stored. A player
  joining for the first time gets the world spawn point.
- Runtime access lists (ops, whitelist, bans and the whitelist enabled flag) are saved to
  `world/access.json` after each change and on save. When that file exists it **overrides**
  `ops`, `whitelist` and `whitelist_enabled` from `aether.toml`; the configuration file only seeds
  the lists for a new world. Delete `access.json` to re-apply the configuration values.
- Files are written atomically (temp file + rename), but there is no backup rotation, no region
  file compaction beyond rewriting the region, and no crash recovery journal.

## Networking and operations

- View distance is clamped to 2..8. All chunks in the view square are sent at join; later only
  chunk-border crossings trigger resends. Chunk encoding is uncached and Chunk Batch Received flow
  control from the client is ignored (chunks are sent in one batch at join, followed by one
  batch-finished packet).
- No RCON, query protocol, Prometheus/HTTP endpoint or external admin API. Console input only
  (stdin).
- Metrics are in-memory only; the console `metrics` command prints tick average, p95, max, TPS
  estimate and counters; a shutdown summary is logged.
- No rate limiting on chat or commands beyond the outbound channel full-kick policy; no packet
  rate limits. Block simulation processes at most 1024 delayed checks per tick and drops the
  remainder in the queue for later ticks, so extreme water floods can lag behind.
- Only one world directory and one bind address are supported; no proxy protocol, no
  `Velocity`/`BungeeCord` forwarding.
- Compression threshold is configurable; compression level is fixed at 6 for network chunks and
  chunks are compressed only on the writer task, not cached.
- The legacy 0xFE ping answers both 1.6-style and pre-1.6 pings with the modern 0xFF string.
- Mob and block-update broadcasts go to all nearby players (mobs within 128 blocks for spawns,
  64 for movement; block updates to everyone online, because all clients share one overworld).

## Platform and testing

- Built and tested on Windows x64 with Rust stable. The code is cross-platform, but Linux and macOS
  were not run.
- No fuzzing, no property tests beyond unit tests, no CI pipeline, no load test with more than two
  simultaneous test clients.
- The encryption path is covered by unit tests; the end-to-end online login path is untested.
- No official client test, no screenshot or visual verification of the world in a client.
