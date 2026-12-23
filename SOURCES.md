# Sources and verification methodology

This project targets Minecraft: Java Edition 26.3 (protocol 777, data version 5023). Packet ids,
registry order, payload contents and several 26.3-specific layouts were derived from official data
and from live captures, not from memory. This file records what was used and how it was checked.

## Official 26.3 data

- **Version metadata and server distribution**: Mojang version manifest
  (`https://piston-meta.mojang.com/mc/game/version_manifest_v2.json`) and the 26.3 server bundle.
  The bundled server jar was used in a local Java runtime **only during research** to run data
  generators and to capture reference packets. Java is not used by Aether Server at build or run
  time.
- **Data-generator reports** (`data/minecraft-26.3/reports/`, about 8 MB):
  - `packets.json`: clientbound/serverbound packet names and protocol ids for handshake, status,
    login, configuration and play. `crates/protocol/src/ids.rs` is generated from this file by
    `tools/protocol-generator`.
  - `registries.json`: registries, entry ids and default values. `data/minecraft-26.3/generated/*.tsv`
    and the lookup tables of `crates/data` are generated from it (plus `blocks.json`).
  - `blocks.json`: block states, properties and default state ids (35,723 states, 1,286 blocks).
- **Synchronized registry payloads** (`data/minecraft-26.3/payloads/registries/01..32_*.bin`,
  manifest in `manifest.tsv`): the `registry_data` packet bodies sent during configuration, with
  the packet id VarInt stripped, in the exact order observed in vanilla 26.3:
  worldgen/biome, chat_type, trim_pattern, trim_material, wolf_variant, wolf_sound_variant,
  pig_variant, pig_sound_variant, frog_variant, cat_variant, cat_sound_variant, cow_sound_variant,
  cow_variant, chicken_sound_variant, chicken_variant, zombie_nautilus_variant, painting_variant,
  sulfur_cube_archetype, dimension_type, damage_type, banner_pattern, enchantment, jukebox_song,
  instrument, test_environment, test_instance, dialog, world_clock, timeline,
  decorated_pot_pattern, block_transformer, worldgen/block_state_provider.
- **Vanilla 26.3 overworld worldgen data (embedded, official)**: extracted from the official 26.3
  server jar (SHA-1 `33680f5f2ac32864d6d7cf5e56a705fdb3e05f4c`) into
  `data/minecraft-26.3/worldgen/` and embedded at build time with `include_str!`:
  `noise_settings/overworld.json`, the density-function JSON files needed by the overworld router
  (`density_function/overworld/**`, including `caves/*` and `ore_vein/*`, plus `shift_x`,
  `shift_z`, `y`), 62 `noise/*.json` files, and `biome_parameters.tsv` (7,594 multi-noise biome
  entries: biome name, 6 min/max parameter pairs, offset; extracted from
  `multi_noise_biome_source_parameter_list/overworld`). The Rust code in
  `crates/world/src/vanilla/` reproduces the vanilla RNG, noise stacks, density-function graph,
  climate sampler, biome R-tree and `NoiseBasedAquifer`; no Java code is part of the build or
  runtime.
- **Vanilla worldgen reference fixtures** (`data/minecraft-26.3/worldgen/biome_reference.tsv`,
  `chunk_reference.txt`): generated locally during research with a small Java oracle harness
  that calls the official 26.3 server jar's own `RandomState`, `Climate.Sampler`,
  `Climate.ParameterList`, `NoiseChunk`/final density sampler and `NoiseBasedAquifer` on seed
  12345 (the harness is not shipped and is not used by the build). `biome_reference.tsv` holds
  1,005 climate target points and biome names; `chunk_reference.txt` holds run-length encoded
  solid/air/water/lava block states for all 98,304 blocks and biome cells for chunks `(0,0)`,
  `(-60,-12)` and `(-28,-36)`, plus a few scalar router/noise/RNG vectors in the tests. The
  `vanilla::*` tests compare against these fixtures.
- **Other configuration and play payloads** (`data/minecraft-26.3/payloads/`):
  `update_tags.bin`, `update_recipes.bin`, `recipe_book_settings.bin`, `recipe_book_add.bin`
  (without id) and `update_advancements.bin` (keeps its `85 01` id prefix, i.e. packet id 133).
  Aether replays these verbatim so the client receives exactly the vanilla data.

## Reference captures from vanilla 26.3

A vanilla 26.3 server was started locally on a superflat world; a small Python probe connected in
offline mode and recorded every clientbound frame of the login, configuration and play states.
Selected packets were stored in `data/minecraft-26.3/golden/`, including:

- `play_login.bin` (login play packet body), `server_data.bin`, `player_abilities.bin`,
  `change_difficulty.bin`, `set_held_slot.bin`, `set_health.bin`, `set_experience.bin`,
  `set_entity_data.bin`, `set_entity_data_other.bin`, `update_attributes_player.bin`,
  `update_attributes_other.bin`, `player_info_add.bin`, `player_info_listed.bin`,
  `player_position.bin`, `set_chunk_cache_center.bin`, `set_default_spawn_position.bin`,
  `initialize_border.bin`, `set_time.bin`, `game_event.bin`, `ticking_state.bin`,
  `ticking_step.bin`, `chunk_batch_start.bin`, `chunk_batch_finished.bin`, `post_effects.bin`,
  `container_set_content.bin`, `add_entity_player.bin`, `bundle_delimiter.bin`,
  `entity_event.bin`.
- `flat_chunk_0_0.bin` and `flat_chunk_m1_m1.bin`: complete `level_chunk_with_light` bodies for the
  reference superflat world (bedrock at y=-64, dirt at -63/-62, grass block at -61, air above,
  plains biome). Aether's encoder reproduces these chunks byte-for-byte, and the unit tests in
  `crates/world` compare against the embedded copies.

Key 26.3 layouts confirmed from these captures and the official reports:

- Chunk paletted containers have no data-array length prefix (single value: bits 0 + VarInt;
  palette containers: bits, palette, fixed number of longs derived from bits; 2060 bytes for the
  reference surface section, 8-byte empty sections plus biome data).
- Heightmaps use `y - min_y + 1` with 9-bit packing (37 longs, first long `0x0100804020100804`);
  the capture contained three heightmaps.
- Light masks are byte arrays (`VarInt` byte count then bytes) in 26.3: sky `[0x06]`, block empty,
  empty sky `[0x01]`, empty block `[0x07]`, followed by two 2048-byte sky light arrays
  (`512 zeros + 1536 * 0xFF`, then `2048 * 0xFF`) and no block light arrays; total light section
  4109 bytes.
- Day time clocks 0 and 1 both carry the day time with fraction 0.0 and rate 1.0.
- Entity metadata for health uses index 9, type float; player entity type id is 159; water and
  other entity ids come from `registries.json`.

## Recipes, tags, menus and block entity ids

- **Crafting and smelting recipes** (`data/minecraft-26.3/generated/recipes.tsv`) and **item tags**
  (`data/minecraft-26.3/generated/item_tags.tsv`): extracted from the official 26.3 server jar
  data pack by `tools/recipe-generator/extract.py`, a research-only Python helper (not used by
  the build, the tests or the server). The TSV files hold 827 shaped recipes (pattern, keys,
  result), 375 shapeless recipes and 73 furnace smelting recipes with their cook times; item tags
  cover 202 tags (planks, logs, coals, stone crafting materials, ...). They are embedded at build
  time with `include_str!` and parsed lazily by `crates/server/src/recipes.rs`.
- **Menu and block entity type ids** used by container packets come from
  `data/minecraft-26.3/reports/registries.json`: `minecraft:generic_9x3` = 2 (chest),
  `minecraft:crafting` = 12 (crafting table), `minecraft:furnace` = 14; block entity type ids
  `minecraft:furnace` = 0 and `minecraft:chest` = 1. Furnace block state ids (lit/unlit) come
  from `blocks.json`. Container click modes, slot layouts and furnace property ids were
  implemented from the vanilla container protocol as researched during this project; they were
  not checked against a live vanilla container capture.
- **Furnace fuel values** are a small hand-written table in `crates/server/src/recipes.rs`
  (coal, charcoal, coal block, lava bucket, blaze rod, dried kelp block, sticks, bamboo, wooden
  items and blocks, planks, logs, saplings); it is not extracted from the jar.

## Documentation and community cross-checks

Used to confirm field layouts, especially where the 26.3 captures alone were ambiguous:

- Minecraft Wiki, Java Edition protocol:
  - Packets: https://minecraft.wiki/w/Java_Edition_protocol/Packets
  - Data types: https://minecraft.wiki/w/Java_Edition_protocol/Data_types
  - Packet format and compression: https://minecraft.wiki/w/Java_Edition_protocol/Packet_format
  - Server list ping: https://minecraft.wiki/w/Java_Edition_protocol/Server_List_Ping
  - Encryption: https://minecraft.wiki/w/Java_Edition_protocol/Encryption
  - Slot data structure: https://minecraft.wiki/w/Java_Edition_protocol/Slot_data
  - Chunk batch flow control (`chunk_batch_start`, `chunk_batch_finished`,
    `chunk_batch_received`): https://minecraft.wiki/w/Java_Edition_protocol/Packets
- PrismarineJS/minecraft-data PR #1301 ("pc 26.3: protocol and data fixes for 26.3"), which
  documents that 26.3 light masks are `readByteArray` (VarInt count of bytes) rather than long
  arrays: https://github.com/PrismarineJS/minecraft-data/pull/1301
- Lighting overview: https://minecraftdocs.dev/systems/world/lighting
- Source RCON protocol (Valve Developer Community):
  https://developer.valvesoftware.com/wiki/Source_RCON_Protocol and Minecraft Wiki RCON summary:
  https://minecraft.wiki/w/Server#RCON
- Prometheus text exposition format: https://prometheus.io/docs/instrumenting/exposition_formats/
- Redstone component behaviour (repeater delays, button press times, pressure plates, door
  placement, TNT fuse and radius, blast chaining): Minecraft Wiki pages such as
  https://minecraft.wiki/w/Redstone_Repeater and https://minecraft.wiki/w/TNT; properties and
  default states come from the official 26.3 `blocks.json` report in `data/minecraft-26.3/reports/`.
- horizon-rust protocol adapter notes on the 26.2 → 26.3 light mask change:
  https://github.com/horizon-rust/horizon/blob/main/crates/horizon-protocol/src/adapter/client_session/world.rs

## How to reproduce verification

```sh
cargo test -p aether-world           # includes byte-identical golden chunk comparisons
cargo test -p aether-data            # payload/registry sanity checks
cargo test -p aether-protocol        # packet encode/decode tests including golden layouts
cargo test -p aether-server --test protocol_integration   # real server binary end-to-end
cargo test --workspace
```

`tools/data-extractor` is a research-only helper that re-runs the official vanilla 26.3 data
generator (`net.minecraft.data.Main --reports`) with a user-supplied official server jar and a Java
executable, then copies `packets.json`, `registries.json` and `blocks.json` into
`data/minecraft-26.3/reports/`. It records the SHA-1 of the server jar used during research
(`33680f5f2ac32864d6d7cf5e56a705fdb3e05f4c`) and warns when another jar is supplied. It is never
invoked by the build, the tests or the server. The configuration payloads and golden play packets
were captured separately with a small protocol probe against a running vanilla 26.3 server.

## What was not verified

- No official 26.3 vanilla client connected to Aether Server in the build environment.
- No online-mode session verification against Mojang's servers was performed here.
- World files written by Aether were not opened in a vanilla 26.3 server; only Aether's own reload
  path and NBT structure inspections were used.
