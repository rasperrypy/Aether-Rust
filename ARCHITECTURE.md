# Architecture

Aether Server is a Cargo workspace whose crates depend on each other in a strict layered order.
The server binary (`aether-server`) is a Tokio runtime with one independent task per TCP connection
for reading and one for writing, plus a **single authoritative core task** that owns all mutable
game state.

```
            +-----------------------------------------------------+
 TCP conn ->| connection::handle                                   |
            |  peek 0xFE -> legacy ping                           |
            |  handshake -> status | login                        |
            |  login: offline UUID or RSA/AES/hasJoined           |
            |  config replay -> join request -> play split        |
            +----------------+--------------------+---------------+
                             | CoreEvent::Join    | Packet/Closed
                             v                    v
            +-----------------------------------------------------+
            | core::Core (single task, owns World, players, mobs)|
            |  event loop + 20 TPS tick + keep-alive + autosave   |
            |  commands, chat, blocks, mobs, movement, chunks     |
            +----------------+--------------------+---------------+
                             | Player.tx (mpsc)   | world.save_dirty
                             v                    v
                     writer_loop -> socket   aether-storage (Anvil)
```

## Crate layers

| Layer | Crates |
| --- | --- |
| Primitives | `aether-util`, `aether-compression`, `aether-crypto`, `aether-nbt` |
| Wire format | `aether-protocol`, `aether-network` |
| Game data | `aether-data` (embeds `data/minecraft-26.3` at build time) |
| Services | `aether-auth`, `aether-config`, `aether-metrics`, `aether-tick` |
| Persistence and world | `aether-storage`, `aether-world` |
| Server | `aether-server` |

Tools (`tools/protocol-generator`, `tools/registry-generator`, `tools/benchmark`,
`tools/data-extractor`) are separate workspace members and do not ship in the server binary.

## Connection lifecycle

1. **Accept.** `TcpListener` accepts a socket; a task is spawned with a new connection id.
2. **Legacy ping.** The first bytes are peeked. A leading `0xFE` is answered with the legacy
   `0xFF` UTF-16 string response and the connection closes.
3. **Handshake.** `minecraft:intention` is decoded. Intent 1 goes to status handling; intent 2 goes
   to login; unknown intents close the connection.
4. **Status.** `status_request` answers with JSON (`version.name = "26.3"`, `version.protocol = 777`,
   players, MOTD, brand); `ping_request` echoes the timestamp; the connection closes.
5. **Login.** The protocol version must be 777. The login start name is validated. Offline mode
   computes the UUID v3 from `OfflinePlayer:<name>`; online mode sends an encryption request,
   decrypts the shared secret and verify token, checks the token, enables AES-128/CFB8 on both
   streams, computes the Minecraft SHA-1 server hash and calls `hasJoined` on the session server.
   Bans, whitelist, player cap and duplicate names are checked. Compression is enabled with the
   configured threshold and `login_finished` is sent. The client acknowledges login.
6. **Configuration.** The server sends the brand plugin message, enabled features, known packs
   request, then — after the client's known-pack answer — the 32 registry data payloads in vanilla
   order, update tags, and the finish-configuration packet. The client's finish acknowledgement
   ends configuration. Registry, tag, recipe and advancement payloads are official 26.3 data stored
   verbatim in `data/minecraft-26.3/payloads`.
7. **Play split.** The socket is split into a reader task that forwards framed packets to the core
   and a writer task that writes framed packets from a bounded per-player channel.

## Core loop

- The core receives `Join`, `Packet`, `ReaderClosed`, `WriterFailed`, `Console` and `Rcon` events
  plus a Tokio interval tick (20 TPS) and a shutdown watch channel. Console and RCON commands go
  through `handle_command_line`, which returns the response text (printed to the log for stdin,
  sent back to the RCON client for RCON).
- A `Join` allocates an entity id, loads the player `.dat` if it exists, registers the player,
  sends the play entry sequence and chunks, announces the player to existing clients (player info,
  bundle delimiter, add entity, entity metadata, attributes, bundle delimiter) and broadcasts the
  join message. The core replies to the join request and queues the complete play sequence through
  the player's bounded outbound channel. The connection task sends `FinishConfiguration`, waits for
  the client's acknowledgement, and only then spawns the writer loop that flushes the queued play
  packets. Packet order is preserved by the channel.
- Each tick advances world time (only when gamerule `doDaylightCycle` is true), sends
  keep-alives, ticks item entities, ticks mobs (see below), ticks furnaces (burn and cook timers,
  lit block state, `container_set_property` to viewers), refreshes mob visibility every 10 ticks,
  ticks players (void damage, hunger, natural regeneration, starvation), sends queued chunk
  batches (`tick_chunk_sending`), runs scheduled block checks, ticks redstone components
  (`tick_redstone_components`: repeater delays, button release, primed TNT and pressure plates),
  updates the weather timer, evicts
  chunks every 100 ticks (after saving dirty chunks with their entities and block entities),
  broadcasts time every 20 ticks, publishes a metrics snapshot to `Shared::metrics` for the
  HTTP endpoint every 20 ticks, autosaves when configured and logs metrics every 60 s.
- Block changes mark their chunk for relighting, notify neighbours (`on_block_changed`) and
  schedule delayed checks. Gravity blocks (`sand`, `red_sand`, `gravel`, concrete powder) fall one
  block every two ticks through air, water and plants; short grass and other listed support
  plants pop off when their support is removed. Water sources spread up to 7 blocks horizontally
  and falling water drops straight down (level 8); every water tick recomputes the expected level
  with a bounded breadth-first search over nearby fluid cells to the nearest source/falling
  feeder, which gives drying when the source is removed; two adjacent sources on solid ground
  create a new source. Lava ticks the same way with a 3-block horizontal range. Water meeting
  lava hardens it (obsidian for a lava source, cobblestone for flowing lava) and lava meeting
  water turns source water into stone and flowing water into cobblestone. Redstone changes call
  `redstone_update_around`, which recomputes wire power (15 down to 0) and lamp states around the
  change, then calls `update_mechanical_at` for the changed block, the wire component and lamps:
  repeaters (input from the block behind, output only to the block in front, delayed by
  `delay * 2` ticks in `pending_repeaters`), doors (both halves powered by either half's
  neighbours), trapdoors, fence gates and primed TNT. `position_powered` and `source_power_to`
  make repeaters directional; `redstone_source_power` covers redstone blocks/torches, levers,
  buttons and pressure plates. Buttons are pressed in `handle_use_item_on` and release through
  `pending_button_off`; pressure plates are evaluated every tick around entities and tracked in
  `active_pressure_plates`; TNT is primed by redstone, flint and steel or an explosion (`chain_tnt`
  in `explode_at`, radius 4) and explodes through `primed_tnt`. Pending timer maps are serialized
  as remaining ticks in `level.dat` (`aether_redstone_timers`) on save and reloaded in `Core::new`.
  At most 1024 delayed checks run per tick; the rest stay queued for later ticks.
- Lighting (`crates/world/src/lighting.rs`): each chunk stores sky and block light nibble arrays
  computed with breadth-first propagation from columns/emissive blocks and the border cells of
  the four neighbour chunks. `World::relight_area` recomputes the loaded 3×3 chunks around a
  changed chunk and returns them so the core sends `LightUpdate` packets to players that have
  those chunks. Block light emission and opacity are tables in the lighting module (torches,
  lava, glowstone, lanterns, redstone lamps/torches, ...; water, leaves, ice and powder snow dim
  light).
- Mobs live in `Core::mobs` (see `crates/server/src/mobs.rs` for the five passive and four
  hostile kinds and their stats). Passive mobs spawn on grass 12..32 blocks from a random player
  when `spawn_passive_mobs = true` and gamerule `doMobSpawning` is true, up to 24 mobs in total,
  and despawn when no player is within 96 blocks. Hostile mobs (zombie, skeleton, creeper,
  spider) get one spawn attempt per second on dark solid ground 24..48 blocks from a player when
  `doMobSpawning` is true and difficulty is not peaceful (peaceful removes them); zombies and
  skeletons burn in open daylight, hostiles chase the nearest player in range in a straight line,
  melee mobs hit within 1.9 blocks on their attack cooldown, skeletons shoot arrow entities
  (`Core::arrows`, straight-line flight, hurt players on hit) and creepers light a 30-tick fuse
  and call `explode_at` (block removal, item drops and player damage). Each player tracks the
  mobs spawned on their client (`Player::known_mobs`): spawn bundles go to players within 128
  blocks, a visibility refresh every 10 ticks sends bundles for newly approaching mobs and
  removes mobs beyond 140 blocks, and movement snapshots (`TeleportEntity`) go to known players
  within 64 blocks. Live mobs and item entities are serialized into chunk `entities` NBT on
  save/eviction and restored by `load_chunk_entities` when a chunk is sent to a player.
- Containers and crafting live in `crates/server/src/containers.rs` and `recipes.rs`. Block
  entities (chest 27 slots, furnace 3 slots plus burn/cook timers) are stored in
  `Core::block_entities`, saved in chunk `block_entities` NBT and sent in chunk packets. The
  inventory menu (window 0, 2×2 crafting grid) is created on demand; chests, crafting tables and
  furnaces open window 1 with their menu type id. Clicks (modes 0–4) are applied server-side by
  `containers::apply_click` and every click answers with a full `container_set_content` resync
  and incremented state id. Recipes (shaped, mirrored, shapeless, furnace smelting) come from
  official 26.3 data embedded as TSV; furnace ticks switch the lit block state and send
  `container_set_property` values to viewers.
- Chunk streaming: `send_view_chunks` loads/generates the needed chunks, lights them, loads
  their block entities and appends them to the player's `chunk_queue`. `tick_chunk_sending`
  sends queued chunks in `chunk_batch_start` / `chunk_batch_finished` batches, at most
  `chunks_per_tick` per batch (from `chunk_batch_received`, default 7, clamped 1..64), at most
  four unacknowledged batches and a 40-tick timeout for clients that never acknowledge. Encoded
  chunk packets are cached in `Core::chunk_cache` with the chunk's world content version (blocks
  and light, maintained by `World`) and core block entity version; the cache is cleared when it
  reaches 1024 entries and entries are dropped on chunk eviction. Saved mobs of a chunk are
  loaded when its packet is sent.
- Weather state (`weather`) and remaining timer (`weather_timer`) are saved in `level.dat` as
  `raining`, `thundering` and `weather_timer`, and loaded in `Core::new`. Runtime access lists are
  written to `world/access.json` after each change and on save; when the file exists it overrides
  the ops, whitelist and whitelist flag from `aether.toml`.
- Operations live in `crates/server/src/rcon.rs` and `http.rs`. When `rcon_enabled` and a
  password are set, `run()` spawns a Source RCON TCP server (packet = little-endian length, id,
  type, body, two NUL bytes; type 3 auth answered with type 2, type 2 command answered with type
  0) that forwards commands as `CoreEvent::Rcon { command, reply }` and returns the core's response
  through a oneshot channel. When `http_metrics_bind` is set, a small HTTP task answers
  `GET /metrics` with Prometheus text from `Shared::metrics` and 404 otherwise. `Shared::config`
  is a `Mutex<Config>` so connection tasks read the live MOTD/limits; the console/RCON `reload`
  command re-reads `aether.toml`, keeps restart-only fields, updates the running `Core::config`
  and `Shared::config`, and broadcasts `ChangeDifficulty` when the difficulty changed.
- Commands are parsed as whitespace-separated arguments in `Core::handle_command`. The command
  tree in `crates/server/src/commands.rs` is used both for the configuration-stage command tree
  sent to clients and for server-side tab completion. `/kill` and `/clear` resolve player names
  and simple selectors (`@s`, `@p`, `@a`, `@r`).
- Player packets are decoded in the core with `aether_protocol::packets::play::decode_serverbound`.
  Malformed packets are logged at debug level and ignored. Movement never simulates collisions:
  NaN/out-of-range values are rejected, and a packet that moves the player more than 10 blocks
  (more than 100 squared blocks, the vanilla single-packet baseline) is answered with a
  teleport-back to the server position. Real position or rotation changes are broadcast to
  players within 64 blocks as `TeleportEntity` snapshots; unchanged idle packets are not.

## Wire format details specific to 26.3

These were established from official reports and live captures (see `SOURCES.md`):

- **Chunk paletted containers** have no data-array length prefix. The length is derived from the
  bits-per-entry and entry count: `bits == 0` stores a single global value (`VarInt`), `bits <= 8`
  stores a palette followed by `ceil(entries / (64 / bits))` big-endian longs, and higher bit widths
  store global ids directly.
- **Biome containers** follow the block-state container of each section with 64 entries
  (`y4 * 16 + z4 * 4 + x4`): a single VarInt id (bits 0) when the section has one biome, or a
  palette and packed longs sized `ceil(64 / (64 / bits))` when biomes differ.
- **Heightmaps**: values are `y - min_y + 1`; the flat world uses nine bits per entry (37 longs) and
  the first long is `0x0100804020100804`.
- **Light data**: all four masks are byte arrays encoded as `VarInt byte_count` followed by bytes
  (not long arrays as in older versions). Sky and block light arrays are 2048 bytes each.
- **Flat chunk section**: block count `0x0400`, fluid count 0, bits 4, palette `[88, 10, 9, 0]`
  (bedrock, dirt, grass block, air), 256 longs. Empty sections are 8 bytes plus biome data.
- **Slots** in 26.3 are `count VarInt`; non-empty stacks continue with `item id VarInt`,
  `added components VarInt`, `removed components VarInt`, then component data. Aether sends zero
  components for both lists.
- **Chat proof fields**: signed command arguments count, the 20-bit acknowledgement bitset (3
  bytes) and checksum byte are fixed-size; the message signature, when present, is a fixed 256
  bytes and not length-prefixed.
- **Set Time** carries a world age plus a list of world clocks (`id VarInt`, `time VarLong`,
  `fraction f32`, `rate f32`); Aether sends clocks 0 and 1 like vanilla.
- **Login play packet**: dimensions list `[overworld, the_end, the_nether]`, hashed seed, previous
  game mode, `is_flat = true`, sea level `-63`, online-mode and enforce-secure-chat flags.

The flat chunk packet for chunk `(0, 0)` and `(-1, -1)` is byte-identical to the vanilla 26.3
captures (`aether-world` test `flat_chunk_packet_matches_vanilla_capture`). The `default`
`level_type` uses the native vanilla 26.3 base in `crates/world/src/vanilla/`: official
overworld worldgen JSON (`density_function`, `noise`, `noise_settings/overworld.json`) and the
extracted multi-noise biome parameter list are embedded at build time with `include_str!` and
parsed with `serde_json`; `Worldgen` compiles the density router and creates the vanilla
Xoroshiro128++, Perlin/Smeared/Blended noise, climate sampler (56 overworld biomes with the
Climate R-tree) and `NoiseBasedAquifer`. Per seed the cache builds one `Worldgen`;
`vanilla::chunk::generate_base_chunk` returns solid/air/water/lava blocks and quart biome
cells, checked against official 26.3 server jar fixtures (1,005 biome points and 3 full chunks
block for block and cell for cell, see `vanilla::biome` and `vanilla::chunk` tests).
`crates/world/src/worldgen.rs` then applies Aether's approximate layers on top: biome surface
layers (grass, dirt, sand, sandstone, red sand/terracotta, snow, gravel, clay, mycelium,
podzol, stone) over deepslate below y = 0, bedrock at y = -64 and rough layers above, ore veins
and stone blobs, trees (including pale oak), giant mushrooms, cacti, flowers, ferns, dead
bushes, seagrass and frozen-ocean ice. Vanilla surface material rules, features, structures,
carvers and decoration are not ported yet. Biomes are kept per 4×4×4 cell (`Chunk::biomes`, 64
cells per section), sent in the section biome containers (single value when uniform, otherwise
palette plus packed indices) and stored in Anvil NBT as `biomes` palette and data. Heightmaps
come from the real top non-air block and light is computed per chunk (sky and block light)
with the dynamic lighting engine. The flat path keeps the exact captured light bytes and
plains biome until its first block change.

## Data embedding

`crates/data/build.rs` scans `data/minecraft-26.3/payloads` and includes the binary payloads in
the library, stripping the leading packet id VarInt where needed. Lookup tables are generated TSV
files (`generated/*.tsv`) parsed at startup into a lazily built `Tables` structure: block states
(35723), default block states (1286), items (1658), entity types (161), attributes (40), command
argument types (62) and biomes (67, plains = 41). The server crate also embeds
`generated/recipes.tsv` (827 shaped, 375 shapeless and 73 smelting recipes) and
`generated/item_tags.tsv` (202 item tags), extracted from the official 26.3 server jar by the
research helper `tools/recipe-generator/extract.py`; `crates/server/src/recipes.rs` parses them
lazily with `OnceLock`.

## Storage layout

```
world/
  level.dat                                  (gzip NBT, DataVersion 5023, GameRules, weather state/timer)
  access.json                                (ops, whitelist, bans; overrides config when present)
  players/data/<uuid>.dat                    (gzip NBT, simplified player data)
  dimensions/minecraft/overworld/region/
    r.<rx>.<rz>.mca                          (Anvil, zlib chunks, 4096-byte sectors)
```

Region writes read the existing region file (if any), replace only the chunks being saved, and
rewrite the file atomically through a temporary file and rename. A chunk loaded from disk keeps
its original NBT compound (`Chunk::original`); `World::save_dirty` passes it to `chunk_nbt`, which
overwrites the keys Aether models and preserves unknown top-level keys, including an existing
`entities` list. On save, eviction and shutdown the core passes the live mobs/item entities and
chest/furnace block entities of each chunk to `save_dirty_with_extra`, which writes the
`entities` and `block_entities` lists of the chunk NBT (new untouched chunks start with empty
lists). Chunks in a player's view square are kept in `World::chunks` while in view: they are loaded
from disk when present, or generated and inserted as clean chunks (never written) when absent, so
block and mob queries read memory instead of regenerating chunks. Chunks outside every player's
view square are evicted from memory every 5 seconds after dirty chunks are saved, and players
receive `ForgetLevelChunk` for the chunks that leave their view.

Anvil block states use the vanilla palette format while a section has at most 256 distinct states
(4 to 8 bits per entry); above that the section stores global state ids directly without a
`palette` tag (`GLOBAL_STATE_BITS = 16`, because the 26.3 registry has 35,723 states). The reader
handles both forms and finds the bit width from the data array length.

## Dependencies and why they were chosen

| Crate | Use | Reason / alternatives |
| --- | --- | --- |
| `tokio` | Async runtime, TCP, timers, channels, signals | De facto standard, multi-threaded runtime, good Windows support |
| `bytes` | Byte buffers in protocol and network crates | Efficient slicing, already used by Tokio ecosystem |
| `flate2` | zlib for protocol compression and Anvil chunks | Pure-Rust backend (miniz_oxide), no C toolchain needed on Windows |
| `aes` (RustCrypto) | AES-128 block cipher | Maintained, no C/OpenSSL dependency; CFB8 stream handling implemented in `aether-crypto` |
| `rsa` (RustCrypto) | RSA-1024 keygen, PKCS#1 v1.5 encrypt/decrypt | Pure Rust; OpenSSL would add a system dependency |
| `rand` | OS randomness for keys, tokens, secrets | Standard, uses OS entropy |
| `sha1`, `md-5` | Minecraft server hash, offline UUIDs | Protocol-mandated legacy hashes; pure Rust |
| `ureq` + rustls | `hasJoined` HTTPS request | Blocking client with TLS, no native TLS library |
| `serde`, `serde_json`, `toml` | Configuration file and status JSON | Standard, strict unknown-key rejection for `aether.toml` |
| `tracing`, `tracing-subscriber` | Structured logging with env filter | Standard, low overhead when disabled |
| `thiserror` | Typed errors per crate | Lightweight derive, no `anyhow` in library code |

Deliberately not used: any Java runtime, any vanilla/Paper/Spigot/Fabric server process, any
native C dependency, any database.

## Security and robustness

- Decoder limits: NBT depth 512, string and array bounds, VarInt/VarLong length limits, compression
  output cap, 2 MiB packet frame cap.
- Login timeouts and connection read timeouts; slow-consumer policy kicks players whose outbound
  channel is full.
- Crypto keys are generated at startup per process; the encrypted verify token is compared with
  `aether_crypto::constant_time_eq`.
- The default configuration binds to `127.0.0.1` with `online_mode = false`; operators must opt in
  to exposure and online-mode authentication. RCON and the HTTP metrics endpoint are off by
  default, bind to loopback addresses, and have no TLS; the RCON password is stored in clear text
  in `aether.toml`, and `/metrics` is unauthenticated.
