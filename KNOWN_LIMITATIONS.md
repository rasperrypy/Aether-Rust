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
  - `default`: step 1 of the native vanilla 26.3 port is implemented in
    `crates/world/src/vanilla/`: the official overworld noise settings, density-function JSON,
    noise JSON and multi-noise biome parameter list are embedded, and the Rust code reproduces
    the vanilla Xoroshiro128++ RNG, Perlin/Smeared/Blended noise, full density router (splines,
    shifted noises, old blended noise, `FindTopSurface`, ...), climate sampling, 56-biome
    multi-noise lookup with the vanilla R-tree and `NoiseBasedAquifer` (water level 63, lava
    level -54, flooded caves, lava aquifers and aquifer barriers). For seed 12345 the base
    terrain blocks and quart biome cells match the official 26.3 server jar on 3 reference
    chunks (ocean, land/plains/savanna/deep_dark/dripstone, peaks with lava) and 1,005 biome
    reference points match exactly; the volume density field also matches to the bit. This is
    only the base: Aether still applies its own approximate layers on top (biome surface
    layers of grass, dirt, sand, sandstone, red sand/terracotta, snow, gravel, clay, mycelium,
    podzol, stone; deepslate below y = 0; bedrock bottom/rough layers; vanilla-like ore veins
    and stone blobs; trees including pale oak, giant mushrooms, cacti, flowers, grass, ferns,
    dead bushes, seagrass and frozen-ocean ice). Vanilla surface material rules, features,
    structures, carvers, decoration and exact ore distribution are **not** ported yet, so a
    seed still does not produce a fully vanilla world. The base terrain, biome placement and
    the noise caves and aquifers produced by the density router are vanilla-exact; vanilla
    carvers (cave/canyon carving pass) are absent, and the router's `beardifier`,
    `blend_alpha` and `blend_offset` fields are constant stubs (no beardifier/legacy-blend
    evaluation).
- The default-world spawn (`find_spawn_column`) is Aether's own outward search for a dry
  grassy column; it does not run vanilla's `spawn_target` / `/locate` logic, so the spawn
  position can differ from vanilla even when the terrain is identical.
- Biome ids are stored per 4×4×4 cell (64 cells per section), sent in the chunk biome
  containers and saved in Anvil NBT. Biome cells come from the vanilla climate volume for the
  chunk. Trees and plants are clipped to their own chunk (they do not cross chunk borders),
  and there are no vanilla features, structures, villages, ocean monuments, carvers or
  biome-specific mob spawns.
- The nether and the end do not exist. Only `minecraft:overworld` is playable; no portals or
  dimension travel.
- Lighting is computed per chunk and dynamic but simplified: sky light (straight down columns,
  then spread sideways/up) and block light (breadth-first from emissive blocks: torches 14,
  glowstone/sea lantern/lantern/jack o' lantern/lava/fire/campfire/beacon/... 15, soul
  torch/lantern 10, glow lichen 7, candles 3,   redstone torch 7, lit redstone lamp 15, lit furnace 13, ...) use
  Aether's own opacity table (water, leaves, ice and powder snow dim light, clear plants/glass/
  redstone components do not, most other non-air blocks are opaque) and are stored in the chunk
  and sent in `level_chunk_with_light`. A block change recomputes the 3×3 chunks around it from
  scratch and broadcasts `LightUpdate` packets; there is no incremental light engine, no smooth
  lighting, light does not block mob spawning from other light sources through glass rules, and
  the flat generator keeps the byte-identical vanilla light layout until its first block change.
- World height is the standard 26.3 range (-64 to 319); the default generator uses the vanilla
  density field inside that range and Aether trees/plants add a few blocks above the ground.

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
- Water flow is simplified: a source spreads horizontally up to 7 blocks with the level computed
  as the distance to the nearest source (breadth-first search), falling water (level 8) drops
  straight down until it lands, two adjacent sources with solid ground below create a new source,
  and flowing water dries up when no source feeds it within range. The search is bounded to fluid
  cells near the change. There is no waterlogging, no flow direction states (flows are sent as
  `water[level=N]` only), no ocean/kelp/bubble column simulation, no swimming physics, and
  flowing water only ticks when a nearby change or its own scheduled check wakes it.
- Lava flows like water but only 3 blocks horizontally in the overworld (falling level 8); it
  does not start fires, does not burn or damage entities and does not flow in other dimensions.
  Water meeting lava hardens it: lava source → obsidian, flowing lava → cobblestone; lava meeting
  water turns a source water block into stone and flowing water into cobblestone. Hardening has
  no effects or sounds.
- Short grass, poppies, dandelions, saplings and other listed support plants pop off when their
  supporting block is removed and drop their item. Other plants and support rules (cactus, sugar
  cane, vines, doors, beds, etc.) are not simulated.
- Redstone is a simplified subset: redstone wire (power 15 down to 0 computed from adjacent
  power sources and repeaters, propagated through wires), levers, redstone torches, redstone
  blocks and redstone lamps (lit when adjacent to a power source, repeater output or powered
  wire). Mechanical devices: repeaters (delay 1–4 in the block state; input from the block
  behind, output only to the block in front, scheduled after delay×2 ticks; they do not lock from
  side power), buttons (press on use; 20-tick stone/blackstone, 30-tick wood release, also
  released on restart), pressure plates (any player or mob standing on the block powers it; all
  plate variants, including weighted plates, always output power 15; a restart clears pressed
  plates only until the next tick), doors (placed from the item as two halves with hinge left;
  use toggles both halves unless powered; redstone at either half opens and closes them),
  trapdoors and fence gates (use toggles; redstone opens and closes them, ignoring use while
  powered), and TNT (ignited by adjacent redstone power or flint and steel; 80-tick fuse;
  radius-4 explosion with the same rules as the creeper blast; TNT blocks caught in a blast are
  primed with a 10–29 tick fuse instead of breaking). Power does not pass through solid blocks;
  there are no comparators, observers, pistons, hoppers, dispensers, droppers, note blocks,
  powered/detector/activator rails, target blocks, daylight detectors, sculk sensors or copper
  bulbs; redstone torches never turn off from power; wire connection shapes are fixed; buttons,
  plates and repeaters do not react to neighbour block updates beyond redstone changes, and box
  selection uses the full block. Wire, lamp and device `open`/`powered` states are block states
  and are saved with the chunk. Pending timers (pressed buttons, repeater delays, primed TNT
  fuses) are stored as remaining ticks in `level.dat` under `aether_redstone_timers` on save and
  resumed at startup, so a pressed button still releases and primed TNT still explodes after a
  restart (this timer persistence was not exercised by an automated restart test). Redstone
  devices other than repeaters, TNT, trapdoors and fence gates re-evaluate on the next block
  change, not on chunk load.
- Block entities exist only for chests and furnaces (plus their NBT in chunk data and chunk
  packets). Signs, banners, beacons, hoppers, dispensers, droppers, brewing stands, enchanting
  tables, lecterns, campfires, jukeboxes, beds and all other block entities are not implemented.

## Entities, mobs and gameplay

- Passive mobs exist: cow, pig, sheep, chicken and rabbit. They spawn naturally on grass 12..32
  blocks from a random player when `spawn_passive_mobs = true` and gamerule `doMobSpawning` is
  true (one attempt every 3 seconds, up to 24 mobs in total including hostiles), and despawn when
  no player is within 96 blocks. They have simple wandering AI (no pathfinding, jumping only as
  one-block height steps, no avoidance beyond water/cliffs), gravity snapping, fixed health and
  fixed drops.
- Hostile mobs exist: zombie, skeleton, creeper and spider. One spawn attempt runs every second
  per world: on solid ground 24..48 blocks from a random living non-spectator player, where the
  block light and (during daytime) the sky light are at most 7; up to 20 hostiles live at once,
  gamerule `doMobSpawning` must be true and the difficulty must not be peaceful (peaceful removes
  all hostiles). Zombies and skeletons burn under open daytime sky (1 damage per second when sky
  light ≥ 15 and block light ≥ 14). Hostiles chase the nearest player within their follow range
  (12..16 blocks) in a straight line with one-block steps, with no pathfinding, no jumping over
  walls beyond one-block steps and no line-of-sight memory; hostiles despawn when no player is
  within 128 blocks (passive mobs despawn beyond 96 blocks). Melee damage scales with difficulty
  (easy 66 %, normal 100 %, hard 150 %): zombie 3,
  spider 2 (16 health, faster). Skeletons fire an arrow entity every 2 seconds within 12 blocks
  when they have line of sight; arrows fly with light gravity (0.05 blocks/tick² downward), hurt
  players for 3 damage, are removed on hit, on a solid block or after 10 seconds, and are never saved. Creepers
  light a 30-tick fuse within 3 blocks (or keep burning if already lit within 6 blocks) and
  explode with radius 3: blocks in a sphere are removed (bedrock, obsidian, liquids and air are
  kept, drops are random 30 %), players within 6 blocks take up to 14 damage on normal. There is
  no explosion packet, particles, sounds or knockback, and explosions ignore mobs. Players deal a
  fixed 2 hearts (4 health points) per hit to any mob.
- Mobs (passive and hostile) and item entities are saved to and reloaded from chunk NBT: on
  autosave, chunk eviction and shutdown, live mobs and item entities are written to the
  `entities` list of their chunk (`id`, `Pos`, `Motion`, `Rotation`, `Health`, `UUID`, item stack,
  `Age`, `PickupDelay`), and when a chunk is sent to a player its saved entities come back to
  life. Simplified NBT only: no variant data (sheep wool colour, rabbit type, baby flag),
  breeding, taming, leads, riding, equipment, sounds, animations, head rotation packets or
  knockback. Arrows, experience orbs, NPCs and other entity types are not implemented. A player
  who joins while a mob is outside 128 blocks receives its spawn bundle when they come within 128
  blocks (refreshed every half second), and the entity is removed from their client beyond 140
  blocks.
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
- Inventory is a 46-slot array with item id and count only. Item data components are never
  encoded or preserved: custom names, enchantments, potion contents, durability, banner
  patterns, shulker contents and similar data are lost. Containers cover the inventory 2×2
  crafting grid, crafting table 3×3, single chests (27 slots) and furnaces (3 slots). The
  vanilla container click protocol modes 0–4 (left, right, shift-click, number key/offhand swap,
  drop key) are handled server-side and every click answers with a full `container_set_content`
  resync of the open window and cursor stack (state id increments; there is no client
  prediction rollback because nothing is predicted). Drag modes (mode 5) are ignored, `place_recipe`
  is ignored and resyncs, and `container_button_click` is ignored. No double chests, barrels,
  hoppers, dispensers, droppers, brewing stands, enchanting tables, anvils, trading, armour slots
  in the inventory menu, offhand use, item eating or buckets. Crafting and smelting use recipes
  extracted from the official 26.3 data: shaped recipes (trimmed bounding box, mirrored variants
  allowed), shapeless recipes and furnace smelting; special recipes (fireworks, banners, maps,
  repairs, shulker colouring, tipped arrows, ...) and blasting, smoking, campfire cooking,
  stonecutting and smithing are not supported. The recipe book payload is vanilla data, but its
  auto-fill button is not implemented. Furnace fuel uses a small hand-written table (coal,
  charcoal, coal block, lava bucket, blaze rod, dried kelp block, stick, bamboo, wooden items,
  planks, logs, saplings); a fuel item is consumed without remainder (a lava bucket does not give
  a bucket back), wet sponges do not dry and no experience is given. Items left in a crafting
  grid or on the cursor are returned to the inventory or dropped on close; items in a broken
  chest or furnace drop as item entities. The drop-key action (Q / Ctrl+Q) spawns an item entity
  in front of the player, and broken blocks in survival drop item entities. Dropped item entities
  and mob drops have simple gravity/ground physics, are picked up within 1.5 blocks after a short
  delay and despawn after 5 minutes; they are saved to chunk NBT with the other entities.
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
  items (`/give`), mobs (`/summon`), weather, difficulty, time, game rules and whitelist
  subcommands. Items and mobs are suggested without the `minecraft:` prefix; coordinate and NBT
  completion is not provided.
- `/tp` supports `/tp <player>`, `/tp <player> <target>`, `/tp <x> <y> <z>` and
  `/tp <player> <x> <y> <z>` with absolute or `~` relative coordinates for the executor. There is
  no rotation argument, no separate `/teleport` facing syntax and no selectors in `/tp`.
  `/kill` and `/clear` accept player names and `@s`, `@p`, `@a`, `@r`; other commands accept names
  only. There is no `/execute`, `/effect`, `/xp`, `/title`, `/tellraw`, `/setworldspawn`,
  `/particle`, `/playsound` or `/locate`.
- `/summon` creates the nine supported mobs (five passive: cow, pig, sheep, chicken, rabbit; four
  hostile: zombie, skeleton, creeper, spider); other entity types are rejected with a message.
- No permissions beyond the `ops` list; no ranks, no LuckPerms-style system.

## Persistence

- Only chunks that were modified (dirty) are saved to Anvil region files. Untouched chunks are
  regenerated on next start; saved terrain edits persist.
- The chunk NBT writer emits the fields needed by Aether: Status full, sections with block
  states (palette while at most 256 distinct states, otherwise direct 16-bit global ids), biome
  palettes, SkyLight, BlockLight (computed when the chunk was lit; flat light layout before any
  change), Heightmaps (all four names carry Aether's top-non-air formula), PostProcessing,
  isLightOn, `block_entities` (chests and furnaces with items, burn and cook timers), `entities`
  (live mobs and item entities), empty `block_ticks` and `fluid_ticks` lists, `structures` and
  DataVersion 5023 (a new untouched chunk starts with empty `block_entities` and `entities`
  lists). It does not reproduce every field a vanilla 26.3 server writes, and there is no
  scheduled tick or structure data beyond the empty skeleton (pending fluid and gravity updates
  are not saved).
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
  random sequences, raids, world border, scoreboard, chunk tickets, stats, advancements, session
  lock) are not written. Mob and item entities are stored in the chunk `entities` list (not in a
  separate `entities/` region folder), and chest/furnace block entities live in the chunk
  `block_entities` list.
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

- View distance is clamped to 2..8. Chunks in the view square are queued at join and when the
  player crosses a chunk border, then sent in `chunk_batch_start` / `chunk_batch_finished`
  batches by a per-tick sender: at most `chunks_per_tick` chunks per batch (from the client's
  `chunk_batch_received`, 7 by default before the first report, clamped to 1..64), at most four
  unacknowledged batches, and a 2-second timeout so a client that never acknowledges batches still
  receives chunks. Encoded chunk packets are cached per chunk and reused while the chunk's block/
  light version and block entity version are unchanged (cache capped at 1024 chunks, cleared when
  full and on chunk eviction). Block, entity, container and light update packets are sent
  immediately outside chunk batches. The exact vanilla batch scheduler (frame-time based batch
  size calculator and in-flight limits) is not reproduced.
- Console input (stdin) accepts `stop`/`end`, `save`, `list`, `metrics`, `say <message>` and
  `reload`. A minimal Source RCON server can be enabled with `rcon_enabled = true`,
  `rcon_bind` and `rcon_password` (default loopback port 25575). It supports the auth and
  command packets only (single password, no multi-packet auth challenge, responses split into
  4 KiB packets, 5-second command timeout); RCON stays disabled while the password is empty and
  changes to the RCON keys need a restart. The Minecraft query protocol is not implemented.
- An optional HTTP server (`http_metrics_bind`, empty = disabled) answers `GET /metrics` with
  Prometheus text format (TPS, mspt average/p95/max, worst tick, online players and counters) and
  404 for other paths. It has no authentication, TLS, gzip or keep-alive; bind it to loopback
  unless you expose it deliberately.
- Live config reload: `reload` re-reads `aether.toml` and applies MOTD, max players, difficulty
  (broadcast to players), default gamemode for new players, autosave interval, keep-alive timeout
  and passive-mob spawning to new connections and the running core. Restart-only settings
  (`bind`, view/simulation distance, `online_mode`, compression threshold, world directory,
  level name, seed, level type, `rcon_*`, `http_metrics_bind`, and the access lists from the
  config) are kept at their running values and a warning lists the ignored changes. A reload
  error leaves the running configuration unchanged. `level.dat` difficulty is not rewritten
  until the next save because existing level.dat fields are preserved.
- Metrics are in-memory only; the console `metrics` and RCON commands print tick average, p95,
  max, TPS estimate and counters; a shutdown summary is logged.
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
- No fuzzing, no property tests beyond unit tests, no load test with more than five
  simultaneous test clients. A GitHub Actions workflow (`.github/workflows/ci.yml`) runs the
  workspace build, tests and clippy on Ubuntu and Windows, but it has not been run yet (no CI
  run was performed here).
- The encryption path is covered by unit tests; the end-to-end online login path is untested.
- No official client test, no screenshot or visual verification of the world in a client.
