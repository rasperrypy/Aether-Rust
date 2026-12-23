//! Play state packets: clientbound encoders and serverbound decoders.

use aether_nbt::Tag;
use aether_util::Uuid;
use bytes::Bytes;

use crate::buf::{Reader, Writer};
use crate::ids;
use crate::packets::{read_client_info, ClientInfo, GameProfileProperty, ItemStack};
use crate::ProtocolError;

/// Packs a block position into the 64-bit `Position` wire format.
pub fn pack_position(x: i32, y: i32, z: i32) -> i64 {
    (((x as i64) & 0x3FFFFFF) << 38) | (((z as i64) & 0x3FFFFFF) << 12) | ((y as i64) & 0xFFF)
}

/// Unpacks a `Position` value into block coordinates.
pub fn unpack_position(value: i64) -> (i32, i32, i32) {
    let x = (value >> 38) as i32;
    let y = ((value << 52) >> 52) as i32;
    let z = ((value << 26) >> 38) as i32;
    (x, y, z)
}

/// Encodes an angle as a single byte (256 steps per 360 degrees).
pub fn pack_angle(degrees: f32) -> u8 {
    ((degrees / 360.0) * 256.0).round() as i32 as u8
}

// ---------------------------------------------------------------------------
// Clientbound
// ---------------------------------------------------------------------------

/// A single entity metadata entry. Only the value types Aether emits are
/// modelled.
#[derive(Clone, Debug, PartialEq)]
pub enum MetadataValue {
    Byte(i8),
    VarInt(i32),
    Float(f32),
    String(String),
    Slot(ItemStack),
    Boolean(bool),
}

impl MetadataValue {
    fn type_id(&self) -> i32 {
        match self {
            MetadataValue::Byte(_) => 0,
            MetadataValue::VarInt(_) => 1,
            MetadataValue::Float(_) => 3,
            MetadataValue::String(_) => 4,
            MetadataValue::Slot(_) => 7,
            MetadataValue::Boolean(_) => 8,
        }
    }

    fn encode(&self, w: &mut Writer) {
        w.write_varint(self.type_id());
        match self {
            MetadataValue::Byte(v) => w.write_i8(*v),
            MetadataValue::VarInt(v) => w.write_varint(*v),
            MetadataValue::Float(v) => w.write_f32(*v),
            MetadataValue::String(v) => w.write_string(v),
            MetadataValue::Slot(v) => v.encode(w),
            MetadataValue::Boolean(v) => w.write_bool(*v),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct MetadataEntry {
    pub index: u8,
    pub value: MetadataValue,
}

impl MetadataEntry {
    pub fn health(health: f32) -> Self {
        MetadataEntry { index: 9, value: MetadataValue::Float(health) }
    }
}

pub const PLAYER_INFO_ADD_PLAYER: u8 = 0x01;
pub const PLAYER_INFO_INIT_CHAT: u8 = 0x02;
pub const PLAYER_INFO_UPDATE_GAME_MODE: u8 = 0x04;
pub const PLAYER_INFO_UPDATE_LISTED: u8 = 0x08;
pub const PLAYER_INFO_UPDATE_LATENCY: u8 = 0x10;
pub const PLAYER_INFO_UPDATE_DISPLAY_NAME: u8 = 0x20;
pub const PLAYER_INFO_UPDATE_LIST_PRIORITY: u8 = 0x40;
pub const PLAYER_INFO_UPDATE_HAT: u8 = 0x80;

#[derive(Clone, Debug, PartialEq)]
pub struct PlayerInfoEntry {
    pub uuid: Uuid,
    pub name: Option<String>,
    pub properties: Vec<GameProfileProperty>,
    pub gamemode: Option<i32>,
    pub listed: Option<bool>,
    pub latency: Option<i32>,
    pub display_name: Option<Option<Tag>>,
    pub list_priority: Option<i32>,
    pub hat: Option<bool>,
}

impl PlayerInfoEntry {
    pub fn actions(&self) -> u8 {
        let mut mask = 0u8;
        if self.name.is_some() {
            mask |= PLAYER_INFO_ADD_PLAYER;
        }
        if self.gamemode.is_some() {
            mask |= PLAYER_INFO_UPDATE_GAME_MODE;
        }
        if self.listed.is_some() {
            mask |= PLAYER_INFO_UPDATE_LISTED;
        }
        if self.latency.is_some() {
            mask |= PLAYER_INFO_UPDATE_LATENCY;
        }
        if self.display_name.is_some() {
            mask |= PLAYER_INFO_UPDATE_DISPLAY_NAME;
        }
        if self.list_priority.is_some() {
            mask |= PLAYER_INFO_UPDATE_LIST_PRIORITY;
        }
        if self.hat.is_some() {
            mask |= PLAYER_INFO_UPDATE_HAT;
        }
        mask
    }

    /// Entry that adds a player to the tab list with name, game mode, listed
    /// flag and latency (actions 0x01 | 0x04 | 0x08 | 0x10).
    pub fn add(uuid: Uuid, name: &str, properties: Vec<GameProfileProperty>, gamemode: i32, latency: i32) -> Self {
        PlayerInfoEntry {
            uuid,
            name: Some(name.to_string()),
            properties,
            gamemode: Some(gamemode),
            listed: Some(true),
            latency: Some(latency),
            display_name: None,
            list_priority: None,
            hat: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct WorldClock {
    pub id: i32,
    pub time: i64,
    pub fraction: f32,
    pub rate: f32,
}

/// `Login (play)` packet of Minecraft 26.3.
#[derive(Clone, Debug, PartialEq)]
pub struct PlayLogin {
    pub entity_id: i32,
    pub hardcore: bool,
    pub dimension_names: Vec<String>,
    pub max_players: i32,
    pub view_distance: i32,
    pub simulation_distance: i32,
    pub reduced_debug_info: bool,
    pub enable_respawn_screen: bool,
    pub do_limited_crafting: bool,
    pub dimension_type: i32,
    pub dimension_name: String,
    pub hashed_seed: i64,
    pub game_mode: u8,
    pub previous_game_mode: i8,
    pub is_debug: bool,
    pub is_flat: bool,
    pub death_location: Option<(String, i64)>,
    pub portal_cooldown: i32,
    pub sea_level: i32,
    pub online_mode: bool,
    pub enforces_secure_chat: bool,
}

impl PlayLogin {
    fn encode_body(&self, w: &mut Writer) {
        w.write_i32(self.entity_id);
        w.write_bool(self.hardcore);
        w.write_varint(self.dimension_names.len() as i32);
        for d in &self.dimension_names {
            w.write_identifier(d);
        }
        w.write_varint(self.max_players);
        w.write_varint(self.view_distance);
        w.write_varint(self.simulation_distance);
        w.write_bool(self.reduced_debug_info);
        w.write_bool(self.enable_respawn_screen);
        w.write_bool(self.do_limited_crafting);
        w.write_varint(self.dimension_type);
        w.write_identifier(&self.dimension_name);
        w.write_i64(self.hashed_seed);
        w.write_u8(self.game_mode);
        w.write_i8(self.previous_game_mode);
        w.write_bool(self.is_debug);
        w.write_bool(self.is_flat);
        match &self.death_location {
            Some((dim, pos)) => {
                w.write_bool(true);
                w.write_identifier(dim);
                w.write_i64(*pos);
            }
            None => w.write_bool(false),
        }
        w.write_varint(self.portal_cooldown);
        w.write_varint(self.sea_level);
        w.write_bool(self.online_mode);
        w.write_bool(self.enforces_secure_chat);
    }
}

#[derive(Clone, Debug)]
pub enum Clientbound {
    BundleDelimiter,
    AddEntity {
        entity_id: i32,
        uuid: Uuid,
        entity_type: i32,
        x: f64,
        y: f64,
        z: f64,
        velocity: [f64; 3],
        yaw: f32,
        pitch: f32,
        head_yaw: f32,
        data: i32,
    },
    BlockChangedAck { sequence: i32 },
    BlockUpdate { x: i32, y: i32, z: i32, state: i32 },
    ChangeDifficulty { difficulty: u8, locked: bool },
    ChunkBatchFinished { batch_size: i32 },
    ChunkBatchStart,
    CommandSuggestions {
        transaction_id: i32,
        start: i32,
        length: i32,
        matches: Vec<(String, Option<Tag>)>,
    },
    ContainerClose { window_id: i32 },
    ContainerSetContent {
        window_id: i32,
        state_id: i32,
        items: Vec<ItemStack>,
        carried: ItemStack,
    },
    ContainerSetProperty {
        window_id: i32,
        property: i16,
        value: i16,
    },
    ContainerSetSlot {
        window_id: i32,
        state_id: i32,
        slot: i16,
        item: ItemStack,
    },
    Disconnect { reason: Tag },
    EntityEvent { entity_id: i32, status: i8 },
    ForgetLevelChunk { x: i32, z: i32 },
    GameEvent { event: u8, value: f32 },
    InitializeBorder {
        center_x: f64,
        center_z: f64,
        old_diameter: f64,
        new_diameter: f64,
        lerp_time_ms: i64,
        portal_boundary: i32,
        warning_blocks: i32,
        warning_time: i32,
    },
    KeepAlive { id: i64 },
    OpenScreen {
        window_id: i32,
        window_type: i32,
        title: Tag,
    },
    LightUpdate {
        x: i32,
        z: i32,
        data: Bytes,
    },
    Login(Box<PlayLogin>),
    Ping { id: i32 },
    PlayerAbilities { flags: u8, flying_speed: f32, fov: f32 },
    PlayerCombatKill { player_id: i32, message: Tag },
    PlayerInfoRemove { uuids: Vec<Uuid> },
    PlayerInfoUpdate { entries: Vec<PlayerInfoEntry> },
    PlayerPosition {
        teleport_id: i32,
        x: f64,
        y: f64,
        z: f64,
        vx: f64,
        vy: f64,
        vz: f64,
        yaw: f32,
        pitch: f32,
        flags: i32,
    },
    Pong { id: i32 },
    PostEffects { effects: Vec<String> },
    RemoveEntities { entity_ids: Vec<i32> },
    Respawn {
        dimension_type: i32,
        dimension: String,
        hashed_seed: i64,
        gamemode: u8,
        previous_gamemode: Option<u8>,
        is_debug: bool,
        is_flat: bool,
        death_location: Option<(String, i64)>,
        portal_cooldown: i32,
        sea_level: i32,
        data_kept: u8,
    },
    ServerData { motd: Tag, icon_png: Option<Vec<u8>> },
    SetActionBarText { text: Tag },
    SetCenterChunk { x: i32, z: i32 },
    SetDefaultSpawnPosition { dimension: String, x: i32, y: i32, z: i32, yaw: f32, pitch: f32 },
    SetEntityData { entity_id: i32, metadata: Vec<MetadataEntry> },
    SetEntityMotion { entity_id: i32, velocity: [f64; 3] },
    SetExperience { experience_bar: f32, level: i32, total_experience: i32 },
    SetHealth { health: f32, food: i32, saturation: f32 },
    SetHeldSlot { slot: i32 },
    SetSimulationDistance { distance: i32 },
    SetTime { world_age: i64, clocks: Vec<WorldClock> },
    SetTickingState { tick_rate: f32, frozen: bool },
    SetTickingStep { step: i32 },
    SystemChat { content: Tag, overlay: bool },
    TabList { header: Tag, footer: Tag },
    TeleportEntity { entity_id: i32, x: f64, y: f64, z: f64, yaw: f32, pitch: f32, on_ground: bool },
    UpdateAttributes { entity_id: i32, attributes: Vec<(i32, f64)> },
    /// Pre-serialized payload (e.g. commands tree, chunk packets, official
    /// recipe/advancement blobs).
    Raw { id: i32, payload: Bytes },
}

fn write_lpvec3(w: &mut Writer, v: [f64; 3]) {
    const MAX_QUANTIZED: f64 = 32766.0;
    let max = v[0].abs().max(v[1].abs()).max(v[2].abs());
    if max.is_nan() || max < 1.0 / MAX_QUANTIZED {
        w.write_u8(0);
        return;
    }
    let scale = max.ceil();
    let pack = |value: f64| -> u64 {
        ((value / max * 0.5 + 0.5) * MAX_QUANTIZED).round().clamp(0.0, 32766.0) as u64
    };
    let packed: u64 = (pack(v[0]) << 3) | (pack(v[1]) << 18) | (pack(v[2]) << 33);
    if scale < 3.0 {
        let flags = (scale as u64) & 0x03;
        let low = (packed & 0xFFFF) | flags;
        w.write_u8((low & 0xFF) as u8);
        w.write_u8(((low >> 8) & 0xFF) as u8);
        w.write_i32(((packed >> 16) & 0xFFFF_FFFF) as u32 as i32);
    } else {
        let flags = ((scale as u64) & 0x03) | 0x04;
        let low = (packed & 0xFFFF) | flags;
        w.write_u8((low & 0xFF) as u8);
        w.write_u8(((low >> 8) & 0xFF) as u8);
        w.write_i32(((packed >> 16) & 0xFFFF_FFFF) as u32 as i32);
        w.write_varint((scale as i64 >> 2) as i32);
    }
}

impl Clientbound {
    pub fn id(&self) -> i32 {
        match self {
            Clientbound::BundleDelimiter => ids::play_clientbound::BUNDLE_DELIMITER,
            Clientbound::AddEntity { .. } => ids::play_clientbound::ADD_ENTITY,
            Clientbound::BlockChangedAck { .. } => ids::play_clientbound::BLOCK_CHANGED_ACK,
            Clientbound::BlockUpdate { .. } => ids::play_clientbound::BLOCK_UPDATE,
            Clientbound::ChangeDifficulty { .. } => ids::play_clientbound::CHANGE_DIFFICULTY,
            Clientbound::ChunkBatchFinished { .. } => ids::play_clientbound::CHUNK_BATCH_FINISHED,
            Clientbound::ChunkBatchStart => ids::play_clientbound::CHUNK_BATCH_START,
            Clientbound::CommandSuggestions { .. } => ids::play_clientbound::COMMAND_SUGGESTIONS,
            Clientbound::ContainerClose { .. } => ids::play_clientbound::CONTAINER_CLOSE,
            Clientbound::ContainerSetContent { .. } => ids::play_clientbound::CONTAINER_SET_CONTENT,
            Clientbound::ContainerSetProperty { .. } => ids::play_clientbound::CONTAINER_SET_DATA,
            Clientbound::ContainerSetSlot { .. } => ids::play_clientbound::CONTAINER_SET_SLOT,
            Clientbound::Disconnect { .. } => ids::play_clientbound::DISCONNECT,
            Clientbound::EntityEvent { .. } => ids::play_clientbound::ENTITY_EVENT,
            Clientbound::ForgetLevelChunk { .. } => ids::play_clientbound::FORGET_LEVEL_CHUNK,
            Clientbound::GameEvent { .. } => ids::play_clientbound::GAME_EVENT,
            Clientbound::InitializeBorder { .. } => ids::play_clientbound::INITIALIZE_BORDER,
            Clientbound::KeepAlive { .. } => ids::play_clientbound::KEEP_ALIVE,
            Clientbound::OpenScreen { .. } => ids::play_clientbound::OPEN_SCREEN,
            Clientbound::LightUpdate { .. } => ids::play_clientbound::LIGHT_UPDATE,
            Clientbound::Login(_) => ids::play_clientbound::LOGIN,
            Clientbound::Ping { .. } => ids::play_clientbound::PING,
            Clientbound::PlayerAbilities { .. } => ids::play_clientbound::PLAYER_ABILITIES,
            Clientbound::PlayerCombatKill { .. } => ids::play_clientbound::PLAYER_COMBAT_KILL,
            Clientbound::PlayerInfoRemove { .. } => ids::play_clientbound::PLAYER_INFO_REMOVE,
            Clientbound::PlayerInfoUpdate { .. } => ids::play_clientbound::PLAYER_INFO_UPDATE,
            Clientbound::PlayerPosition { .. } => ids::play_clientbound::PLAYER_POSITION,
            Clientbound::Pong { .. } => ids::play_clientbound::PONG_RESPONSE,
            Clientbound::PostEffects { .. } => ids::play_clientbound::POST_EFFECTS,
            Clientbound::RemoveEntities { .. } => ids::play_clientbound::REMOVE_ENTITIES,
            Clientbound::Respawn { .. } => ids::play_clientbound::RESPAWN,
            Clientbound::ServerData { .. } => ids::play_clientbound::SERVER_DATA,
            Clientbound::SetActionBarText { .. } => ids::play_clientbound::SET_ACTION_BAR_TEXT,
            Clientbound::SetCenterChunk { .. } => ids::play_clientbound::SET_CHUNK_CACHE_CENTER,
            Clientbound::SetDefaultSpawnPosition { .. } => ids::play_clientbound::SET_DEFAULT_SPAWN_POSITION,
            Clientbound::SetEntityData { .. } => ids::play_clientbound::SET_ENTITY_DATA,
            Clientbound::SetEntityMotion { .. } => ids::play_clientbound::SET_ENTITY_MOTION,
            Clientbound::SetExperience { .. } => ids::play_clientbound::SET_EXPERIENCE,
            Clientbound::SetHealth { .. } => ids::play_clientbound::SET_HEALTH,
            Clientbound::SetHeldSlot { .. } => ids::play_clientbound::SET_HELD_SLOT,
            Clientbound::SetSimulationDistance { .. } => ids::play_clientbound::SET_SIMULATION_DISTANCE,
            Clientbound::SetTime { .. } => ids::play_clientbound::SET_TIME,
            Clientbound::SetTickingState { .. } => ids::play_clientbound::TICKING_STATE,
            Clientbound::SetTickingStep { .. } => ids::play_clientbound::TICKING_STEP,
            Clientbound::SystemChat { .. } => ids::play_clientbound::SYSTEM_CHAT,
            Clientbound::TabList { .. } => ids::play_clientbound::TAB_LIST,
            Clientbound::TeleportEntity { .. } => ids::play_clientbound::TELEPORT_ENTITY,
            Clientbound::UpdateAttributes { .. } => ids::play_clientbound::UPDATE_ATTRIBUTES,
            Clientbound::Raw { id, .. } => *id,
        }
    }

    /// Serializes the full packet payload (packet id + body).
    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer::with_capacity(64);
        if let Clientbound::Raw { id, payload } = self {
            w.write_varint(*id);
            w.write_raw(payload);
            return w.into_inner().to_vec();
        }
        w.write_varint(self.id());
        match self {
            Clientbound::BundleDelimiter => {}
            Clientbound::AddEntity { entity_id, uuid, entity_type, x, y, z, velocity, yaw, pitch, head_yaw, data } => {
                w.write_varint(*entity_id);
                w.write_uuid(uuid);
                w.write_varint(*entity_type);
                w.write_f64(*x);
                w.write_f64(*y);
                w.write_f64(*z);
                write_lpvec3(&mut w, *velocity);
                w.write_u8(pack_angle(*pitch));
                w.write_u8(pack_angle(*yaw));
                w.write_u8(pack_angle(*head_yaw));
                w.write_varint(*data);
            }
            Clientbound::BlockChangedAck { sequence } => w.write_varint(*sequence),
            Clientbound::BlockUpdate { x, y, z, state } => {
                w.write_i64(pack_position(*x, *y, *z));
                w.write_varint(*state);
            }
            Clientbound::ChangeDifficulty { difficulty, locked } => {
                w.write_u8(*difficulty);
                w.write_bool(*locked);
            }
            Clientbound::ChunkBatchFinished { batch_size } => w.write_varint(*batch_size),
            Clientbound::ChunkBatchStart => {}
            Clientbound::CommandSuggestions { transaction_id, start, length, matches } => {
                w.write_varint(*transaction_id);
                w.write_varint(*start);
                w.write_varint(*length);
                w.write_varint(matches.len() as i32);
                for (text, tooltip) in matches {
                    w.write_string(text);
                    w.write_optional_nbt(tooltip.as_ref());
                }
            }
            Clientbound::ContainerClose { window_id } => w.write_varint(*window_id),
            Clientbound::ContainerSetContent { window_id, state_id, items, carried } => {
                w.write_varint(*window_id);
                w.write_varint(*state_id);
                w.write_varint(items.len() as i32);
                for item in items {
                    item.encode(&mut w);
                }
                carried.encode(&mut w);
            }
            Clientbound::ContainerSetProperty { window_id, property, value } => {
                w.write_varint(*window_id);
                w.write_i16(*property);
                w.write_i16(*value);
            }
            Clientbound::ContainerSetSlot { window_id, state_id, slot, item } => {
                w.write_varint(*window_id);
                w.write_varint(*state_id);
                w.write_i16(*slot);
                item.encode(&mut w);
            }
            Clientbound::Disconnect { reason } => w.write_nbt(reason),
            Clientbound::EntityEvent { entity_id, status } => {
                w.write_i32(*entity_id);
                w.write_i8(*status);
            }
            Clientbound::ForgetLevelChunk { x, z } => {
                // 26.3 writes Chunk Z first, then Chunk X.
                w.write_i32(*z);
                w.write_i32(*x);
            }
            Clientbound::GameEvent { event, value } => {
                w.write_u8(*event);
                w.write_f32(*value);
            }
            Clientbound::InitializeBorder {
                center_x,
                center_z,
                old_diameter,
                new_diameter,
                lerp_time_ms,
                portal_boundary,
                warning_blocks,
                warning_time,
            } => {
                w.write_f64(*center_x);
                w.write_f64(*center_z);
                w.write_f64(*old_diameter);
                w.write_f64(*new_diameter);
                w.write_varlong(*lerp_time_ms);
                w.write_varint(*portal_boundary);
                w.write_varint(*warning_blocks);
                w.write_varint(*warning_time);
            }
            Clientbound::KeepAlive { id } => w.write_i64(*id),
            Clientbound::OpenScreen { window_id, window_type, title } => {
                w.write_varint(*window_id);
                w.write_varint(*window_type);
                w.write_nbt(title);
            }
            Clientbound::LightUpdate { x, z, data } => {
                w.write_varint(*x);
                w.write_varint(*z);
                w.write_raw(data);
            }
            Clientbound::Login(login) => login.encode_body(&mut w),
            Clientbound::Ping { id } => w.write_i32(*id),
            Clientbound::PlayerAbilities { flags, flying_speed, fov } => {
                w.write_u8(*flags);
                w.write_f32(*flying_speed);
                w.write_f32(*fov);
            }
            Clientbound::PlayerCombatKill { player_id, message } => {
                w.write_varint(*player_id);
                w.write_nbt(message);
            }
            Clientbound::PlayerInfoRemove { uuids } => {
                w.write_varint(uuids.len() as i32);
                for uuid in uuids {
                    w.write_uuid(uuid);
                }
            }
            Clientbound::PlayerInfoUpdate { entries } => {
                let mut actions = 0u8;
                for entry in entries {
                    actions |= entry.actions();
                }
                w.write_u8(actions);
                w.write_varint(entries.len() as i32);
                for entry in entries {
                    w.write_uuid(&entry.uuid);
                    if let Some(name) = &entry.name {
                        w.write_string(name);
                        w.write_varint(entry.properties.len() as i32);
                        for prop in &entry.properties {
                            w.write_string(&prop.name);
                            w.write_string(&prop.value);
                            match &prop.signature {
                                Some(sig) => {
                                    w.write_bool(true);
                                    w.write_string(sig);
                                }
                                None => w.write_bool(false),
                            }
                        }
                    }
                    if let Some(mode) = entry.gamemode {
                        w.write_varint(mode);
                    }
                    if let Some(listed) = entry.listed {
                        w.write_bool(listed);
                    }
                    if let Some(latency) = entry.latency {
                        w.write_varint(latency);
                    }
                    if let Some(display_name) = &entry.display_name {
                        w.write_optional_nbt(display_name.as_ref());
                    }
                    if let Some(priority) = entry.list_priority {
                        w.write_varint(priority);
                    }
                    if let Some(hat) = entry.hat {
                        w.write_bool(hat);
                    }
                }
            }
            Clientbound::PlayerPosition { teleport_id, x, y, z, vx, vy, vz, yaw, pitch, flags } => {
                w.write_varint(*teleport_id);
                w.write_f64(*x);
                w.write_f64(*y);
                w.write_f64(*z);
                w.write_f64(*vx);
                w.write_f64(*vy);
                w.write_f64(*vz);
                w.write_f32(*yaw);
                w.write_f32(*pitch);
                w.write_i32(*flags);
            }
            Clientbound::Respawn {
                dimension_type,
                dimension,
                hashed_seed,
                gamemode,
                previous_gamemode,
                is_debug,
                is_flat,
                death_location,
                portal_cooldown,
                sea_level,
                data_kept,
            } => {
                w.write_varint(*dimension_type);
                w.write_identifier(dimension);
                w.write_i64(*hashed_seed);
                w.write_varint(*gamemode as i32);
                w.write_varint(match previous_gamemode {
                    Some(g) => *g as i32 + 1,
                    None => 0,
                });
                w.write_bool(*is_debug);
                w.write_bool(*is_flat);
                match death_location {
                    Some((dim, pos)) => {
                        w.write_bool(true);
                        w.write_identifier(dim);
                        w.write_i64(*pos);
                    }
                    None => w.write_bool(false),
                }
                w.write_varint(*portal_cooldown);
                w.write_varint(*sea_level);
                w.write_u8(*data_kept);
            }
            Clientbound::Pong { id } => w.write_i32(*id),
            Clientbound::PostEffects { effects } => {
                w.write_varint(effects.len() as i32);
                for effect in effects {
                    w.write_identifier(effect);
                }
            }
            Clientbound::RemoveEntities { entity_ids } => {
                w.write_varint(entity_ids.len() as i32);
                for id in entity_ids {
                    w.write_varint(*id);
                }
            }
            Clientbound::ServerData { motd, icon_png } => {
                w.write_nbt(motd);
                match icon_png {
                    Some(png) => {
                        w.write_bool(true);
                        w.write_byte_array(png);
                    }
                    None => w.write_bool(false),
                }
            }
            Clientbound::SetActionBarText { text } => w.write_nbt(text),
            Clientbound::SetCenterChunk { x, z } => {
                w.write_varint(*x);
                w.write_varint(*z);
            }
            Clientbound::SetDefaultSpawnPosition { dimension, x, y, z, yaw, pitch } => {
                w.write_identifier(dimension);
                w.write_i64(pack_position(*x, *y, *z));
                w.write_f32(*yaw);
                w.write_f32(*pitch);
            }
            Clientbound::SetEntityData { entity_id, metadata } => {
                w.write_varint(*entity_id);
                for entry in metadata {
                    w.write_u8(entry.index);
                    entry.value.encode(&mut w);
                }
                w.write_u8(0xFF);
            }
            Clientbound::SetEntityMotion { entity_id, velocity } => {
                w.write_varint(*entity_id);
                write_lpvec3(&mut w, *velocity);
            }
            Clientbound::SetExperience { experience_bar, level, total_experience } => {
                w.write_f32(*experience_bar);
                w.write_varint(*level);
                w.write_varint(*total_experience);
            }
            Clientbound::SetHealth { health, food, saturation } => {
                w.write_f32(*health);
                w.write_varint(*food);
                w.write_f32(*saturation);
            }
            Clientbound::SetHeldSlot { slot } => w.write_varint(*slot),
            Clientbound::SetSimulationDistance { distance } => w.write_varint(*distance),
            Clientbound::SetTime { world_age, clocks } => {
                w.write_i64(*world_age);
                w.write_varint(clocks.len() as i32);
                for clock in clocks {
                    w.write_varint(clock.id);
                    w.write_varlong(clock.time);
                    w.write_f32(clock.fraction);
                    w.write_f32(clock.rate);
                }
            }
            Clientbound::SetTickingState { tick_rate, frozen } => {
                w.write_f32(*tick_rate);
                w.write_bool(*frozen);
            }
            Clientbound::SetTickingStep { step } => w.write_varint(*step),
            Clientbound::SystemChat { content, overlay } => {
                w.write_nbt(content);
                w.write_bool(*overlay);
            }
            Clientbound::TabList { header, footer } => {
                w.write_nbt(header);
                w.write_nbt(footer);
            }
            Clientbound::TeleportEntity { entity_id, x, y, z, yaw, pitch, on_ground } => {
                w.write_varint(*entity_id);
                w.write_varint(0); // position path type: linear
                w.write_f64(*x);
                w.write_f64(*y);
                w.write_f64(*z);
                w.write_f32(*yaw);
                w.write_f32(*pitch);
                w.write_bool(*on_ground);
            }
            Clientbound::UpdateAttributes { entity_id, attributes } => {
                w.write_varint(*entity_id);
                w.write_varint(attributes.len() as i32);
                for (id, value) in attributes {
                    w.write_varint(*id);
                    w.write_f64(*value);
                    w.write_varint(0); // modifiers
                }
            }
            Clientbound::Raw { .. } => unreachable!(),
        }
        w.into_inner().to_vec()
    }
}

// ---------------------------------------------------------------------------
// Serverbound
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub enum Serverbound {
    AcceptTeleportation { teleport_id: i32, x: f64, y: f64, z: f64, yaw: f32, pitch: f32 },
    Attack { target: i32 },
    Chat { message: String },
    ChatAck { message_count: i32 },
    ChatCommand { command: String },
    ChatCommandSigned { command: String },
    ChunkBatchReceived { chunks_per_tick: f32 },
    ClientCommand { action: i32 },
    ClientInformation(ClientInfo),
    ClientTickEnd,
    CommandSuggestion { transaction_id: i32, text: String },
    ConfigurationAcknowledged,
    ContainerButtonClick { window_id: i32, button_id: i32 },
    ContainerClick {
        window_id: i32,
        state_id: i32,
        slot: i16,
        button: i8,
        mode: i32,
        changed: Vec<(i16, ItemStack)>,
        carried: ItemStack,
    },
    ContainerClose { window_id: i32 },
    ContainerSlotStateChanged { slot_id: i32, window_id: i32, state: bool },
    CustomPayload { channel: String, data: Vec<u8> },
    KeepAlive { id: i64 },
    MovePlayerPos { x: f64, y: f64, z: f64, flags: u8 },
    MovePlayerPosRot { x: f64, y: f64, z: f64, yaw: f32, pitch: f32, flags: u8 },
    MovePlayerRot { yaw: f32, pitch: f32, flags: u8 },
    MovePlayerStatusOnly { flags: u8 },
    PingRequest { id: i32 },
    PlayerAction { status: i32, x: i32, y: i32, z: i32, face: i8, sequence: i32 },
    PlayerCommand { entity_id: i32, action: i32, data: i32 },
    PlayerInput { flags: u8 },
    PlaceRecipe { window_id: i32, recipe_id: i32, make_all: bool },
    PlayerLoaded,
    Pong { id: i32 },
    SetCarriedItem { slot: i16 },
    SetCreativeModeSlot { slot: i16, item: ItemStack },
    UseItem { hand: i32, sequence: i32, yaw: f32, pitch: f32 },
    UseItemOn {
        hand: i32,
        x: i32,
        y: i32,
        z: i32,
        face: i32,
        cursor_x: f32,
        cursor_y: f32,
        cursor_z: f32,
        inside_block: bool,
        world_border_hit: bool,
        sequence: i32,
    },
    Unhandled { id: i32 },
}

fn skip_chat_proof(r: &mut Reader, signed: bool) -> Result<(), ProtocolError> {
    let _timestamp = r.read_i64()?;
    let _salt = r.read_i64()?;
    if signed {
        let count = r.read_varint()?;
        if count < 0 || count > 8 {
            return Err(ProtocolError::InvalidEnum { name: "chat argument signatures", value: count });
        }
        for _ in 0..count {
            let _name = r.read_string(16)?;
            let _sig = r.read_fixed(256)?;
        }
    } else if r.read_bool()? {
        // Fixed 256-byte RSA signature, not length-prefixed.
        let _sig = r.read_fixed(256)?;
    }
    let _message_count = r.read_varint()?;
    // Acknowledged: Fixed BitSet of 20 bits (3 bytes).
    let _acknowledged = r.read_fixed(3)?;
    let _checksum = r.read_u8()?;
    Ok(())
}

/// Decodes a slot (26.3 format: count, then item id, added components and
/// removed components when non-empty). Stacks with data components are
/// rejected because Aether does not model components.
pub fn read_slot(r: &mut Reader) -> Result<ItemStack, ProtocolError> {
    let count = r.read_varint()?;
    if count <= 0 {
        return Ok(ItemStack::EMPTY);
    }
    let item_id = r.read_varint()?;
    let added = r.read_varint()?;
    let removed = r.read_varint()?;
    if added != 0 || removed != 0 {
        return Err(ProtocolError::InvalidEnum {
            name: "item data components",
            value: added.max(removed),
        });
    }
    if item_id <= 0 {
        return Ok(ItemStack::EMPTY);
    }
    Ok(ItemStack::new(item_id, count.min(64)))
}

/// Decodes a play-state packet body. Unsupported ids return
/// [`Serverbound::Unhandled`] without touching the body.
pub fn decode_serverbound(id: i32, r: &mut Reader) -> Result<Serverbound, ProtocolError> {
    use ids::play_serverbound as sb;
    Ok(match id {
        sb::ACCEPT_TELEPORTATION => Serverbound::AcceptTeleportation {
            teleport_id: r.read_varint()?,
            x: r.read_f64()?,
            y: r.read_f64()?,
            z: r.read_f64()?,
            yaw: r.read_f32()?,
            pitch: r.read_f32()?,
        },
        sb::ATTACK => Serverbound::Attack { target: r.read_varint()? },
        sb::CHAT_ACK => Serverbound::ChatAck { message_count: r.read_varint()? },
        sb::CHAT_COMMAND => {
            let command = r.read_string(32767)?;
            skip_chat_proof(r, true)?;
            Serverbound::ChatCommand { command }
        }
        sb::CHAT_COMMAND_SIGNED => {
            let command = r.read_string(32767)?;
            // The remaining proof fields are not used by Aether yet.
            Serverbound::ChatCommandSigned { command }
        }
        sb::CHAT => {
            let message = r.read_string(256)?;
            skip_chat_proof(r, false)?;
            Serverbound::Chat { message }
        }
        sb::CHUNK_BATCH_RECEIVED => Serverbound::ChunkBatchReceived { chunks_per_tick: r.read_f32()? },
        sb::CLIENT_COMMAND => Serverbound::ClientCommand { action: r.read_varint()? },
        sb::CLIENT_INFORMATION => Serverbound::ClientInformation(read_client_info(r)?),
        sb::CLIENT_TICK_END => Serverbound::ClientTickEnd,
        sb::COMMAND_SUGGESTION => Serverbound::CommandSuggestion {
            transaction_id: r.read_varint()?,
            text: r.read_string(32767)?,
        },
        sb::CONFIGURATION_ACKNOWLEDGED => Serverbound::ConfigurationAcknowledged,
        sb::CONTAINER_BUTTON_CLICK => Serverbound::ContainerButtonClick {
            window_id: r.read_varint()?,
            button_id: r.read_varint()?,
        },
        sb::CONTAINER_CLICK => {
            let window_id = r.read_varint()?;
            let state_id = r.read_varint()?;
            let slot = r.read_i16()?;
            let button = r.read_i8()?;
            let mode = r.read_varint()?;
            let count = r.read_varint()?;
            if !(0..=128).contains(&count) {
                return Err(ProtocolError::InvalidEnum { name: "changed slots count", value: count });
            }
            let mut changed = Vec::with_capacity(count as usize);
            for _ in 0..count {
                let changed_slot = r.read_i16()?;
                let stack = read_slot(r)?;
                changed.push((changed_slot, stack));
            }
            let carried = read_slot(r)?;
            Serverbound::ContainerClick { window_id, state_id, slot, button, mode, changed, carried }
        }
        sb::CONTAINER_CLOSE => Serverbound::ContainerClose { window_id: r.read_varint()? },
        sb::CONTAINER_SLOT_STATE_CHANGED => Serverbound::ContainerSlotStateChanged {
            slot_id: r.read_varint()?,
            window_id: r.read_varint()?,
            state: r.read_bool()?,
        },
        sb::CUSTOM_PAYLOAD => {
            let channel = r.read_identifier()?;
            let data = r.read_remaining();
            Serverbound::CustomPayload { channel, data }
        }
        sb::KEEP_ALIVE => Serverbound::KeepAlive { id: r.read_i64()? },
        sb::MOVE_PLAYER_POS => Serverbound::MovePlayerPos {
            x: r.read_f64()?,
            y: r.read_f64()?,
            z: r.read_f64()?,
            flags: r.read_u8()?,
        },
        sb::MOVE_PLAYER_POS_ROT => Serverbound::MovePlayerPosRot {
            x: r.read_f64()?,
            y: r.read_f64()?,
            z: r.read_f64()?,
            yaw: r.read_f32()?,
            pitch: r.read_f32()?,
            flags: r.read_u8()?,
        },
        sb::MOVE_PLAYER_ROT => Serverbound::MovePlayerRot {
            yaw: r.read_f32()?,
            pitch: r.read_f32()?,
            flags: r.read_u8()?,
        },
        sb::MOVE_PLAYER_STATUS_ONLY => Serverbound::MovePlayerStatusOnly { flags: r.read_u8()? },
        sb::PING_REQUEST => Serverbound::PingRequest { id: r.read_i32()? },
        sb::PLAYER_ACTION => {
            let status = r.read_varint()?;
            let (x, y, z) = unpack_position(r.read_i64()?);
            let face = r.read_i8()?;
            let sequence = r.read_varint()?;
            Serverbound::PlayerAction { status, x, y, z, face, sequence }
        }
        sb::PLAYER_COMMAND => Serverbound::PlayerCommand {
            entity_id: r.read_varint()?,
            action: r.read_varint()?,
            data: r.read_varint()?,
        },
        sb::PLAYER_INPUT => Serverbound::PlayerInput { flags: r.read_u8()? },
        sb::PLACE_RECIPE => Serverbound::PlaceRecipe {
            window_id: r.read_varint()?,
            recipe_id: r.read_varint()?,
            make_all: r.read_bool()?,
        },
        sb::PLAYER_LOADED => Serverbound::PlayerLoaded,
        sb::PONG => Serverbound::Pong { id: r.read_i32()? },
        sb::SET_CARRIED_ITEM => Serverbound::SetCarriedItem { slot: r.read_i16()? },
        sb::SET_CREATIVE_MODE_SLOT => Serverbound::SetCreativeModeSlot {
            slot: r.read_i16()?,
            item: read_slot(r)?,
        },
        sb::USE_ITEM => Serverbound::UseItem {
            hand: r.read_varint()?,
            sequence: r.read_varint()?,
            yaw: r.read_f32()?,
            pitch: r.read_f32()?,
        },
        sb::USE_ITEM_ON => {
            let hand = r.read_varint()?;
            let (x, y, z) = unpack_position(r.read_i64()?);
            let face = r.read_varint()?;
            let cursor_x = r.read_f32()?;
            let cursor_y = r.read_f32()?;
            let cursor_z = r.read_f32()?;
            let inside_block = r.read_bool()?;
            let world_border_hit = r.read_bool()?;
            let sequence = r.read_varint()?;
            Serverbound::UseItemOn {
                hand,
                x,
                y,
                z,
                face,
                cursor_x,
                cursor_y,
                cursor_z,
                inside_block,
                world_border_hit,
                sequence,
            }
        }
        other => Serverbound::Unhandled { id: other },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn position_pack_roundtrip() {
        for (x, y, z) in [(0, -60, 0), (-5, 70, 123456), (29999999, 319, -29999999)] {
            let packed = pack_position(x, y, z);
            assert_eq!(unpack_position(packed), (x, y, z));
        }
        // Observed in vanilla 26.3 Set Default Spawn Position: 0, -60, 0.
        assert_eq!(pack_position(0, -60, 0), 0x0FC4);
    }

    #[test]
    fn play_login_encode_field_order() {
        let login = PlayLogin {
            entity_id: 1,
            hardcore: false,
            dimension_names: vec!["minecraft:overworld".into()],
            max_players: 20,
            view_distance: 10,
            simulation_distance: 10,
            reduced_debug_info: false,
            enable_respawn_screen: true,
            do_limited_crafting: false,
            dimension_type: 0,
            dimension_name: "minecraft:overworld".into(),
            hashed_seed: 0,
            game_mode: 0,
            previous_game_mode: 0,
            is_debug: false,
            is_flat: true,
            death_location: None,
            portal_cooldown: 0,
            sea_level: 63,
            online_mode: true,
            enforces_secure_chat: false,
        };
        let bytes = Clientbound::Login(Box::new(login)).encode();
        let mut r = Reader::new(&bytes[1..]);
        assert_eq!(r.read_i32().unwrap(), 1);
        assert!(!r.read_bool().unwrap());
        assert_eq!(r.read_varint().unwrap(), 1);
        assert_eq!(r.read_identifier().unwrap(), "minecraft:overworld");
        assert_eq!(r.read_varint().unwrap(), 20);
        assert_eq!(r.read_varint().unwrap(), 10);
        assert_eq!(r.read_varint().unwrap(), 10);
        assert!(!r.read_bool().unwrap());
        assert!(r.read_bool().unwrap());
        assert!(!r.read_bool().unwrap());
        assert_eq!(r.read_varint().unwrap(), 0);
        assert_eq!(r.read_identifier().unwrap(), "minecraft:overworld");
        assert_eq!(r.read_i64().unwrap(), 0);
        assert_eq!(r.read_u8().unwrap(), 0);
        assert_eq!(r.read_i8().unwrap(), 0);
        assert!(!r.read_bool().unwrap());
        assert!(r.read_bool().unwrap());
        assert!(!r.read_bool().unwrap());
        assert_eq!(r.read_varint().unwrap(), 0);
        assert_eq!(r.read_varint().unwrap(), 63);
        assert!(r.read_bool().unwrap());
        assert!(!r.read_bool().unwrap());
        assert!(r.is_empty());
    }

    #[test]
    fn teleport_entity_uses_26_3_position_path() {
        let pkt = Clientbound::TeleportEntity {
            entity_id: 7,
            x: 1.0,
            y: 2.0,
            z: 3.0,
            yaw: 90.0,
            pitch: 0.0,
            on_ground: true,
        };
        let bytes = pkt.encode();
        let mut r = Reader::new(&bytes);
        assert_eq!(r.read_varint().unwrap(), ids::play_clientbound::TELEPORT_ENTITY);
        assert_eq!(r.read_varint().unwrap(), 7);
        assert_eq!(r.read_varint().unwrap(), 0);
        assert_eq!(r.read_f64().unwrap(), 1.0);
        assert_eq!(r.read_f64().unwrap(), 2.0);
        assert_eq!(r.read_f64().unwrap(), 3.0);
        assert_eq!(r.read_f32().unwrap(), 90.0);
        assert_eq!(r.read_f32().unwrap(), 0.0);
        assert!(r.read_bool().unwrap());
        assert!(r.is_empty());
    }

    #[test]
    fn zero_velocity_lpvec3_is_single_zero_byte() {
        let mut w = Writer::new();
        write_lpvec3(&mut w, [0.0, 0.0, 0.0]);
        assert_eq!(&w.into_inner()[..], &[0u8]);
    }

    #[test]
    fn decode_use_item_on_and_action() {
        let mut w = Writer::new();
        w.write_varint(0); // hand
        w.write_i64(pack_position(1, 64, -2));
        w.write_varint(1); // face top
        w.write_f32(0.5);
        w.write_f32(0.5);
        w.write_f32(0.5);
        w.write_bool(false);
        w.write_bool(false);
        w.write_varint(42);
        let body = w.into_inner();
        let mut r = Reader::new(&body);
        let decoded = decode_serverbound(ids::play_serverbound::USE_ITEM_ON, &mut r).unwrap();
        assert_eq!(
            decoded,
            Serverbound::UseItemOn {
                hand: 0,
                x: 1,
                y: 64,
                z: -2,
                face: 1,
                cursor_x: 0.5,
                cursor_y: 0.5,
                cursor_z: 0.5,
                inside_block: false,
                world_border_hit: false,
                sequence: 42,
            }
        );

        let mut w = Writer::new();
        w.write_varint(0); // start digging
        w.write_i64(pack_position(3, 60, 4));
        w.write_i8(1);
        w.write_varint(7);
        let body = w.into_inner();
        let mut r = Reader::new(&body);
        let decoded = decode_serverbound(ids::play_serverbound::PLAYER_ACTION, &mut r).unwrap();
        assert_eq!(
            decoded,
            Serverbound::PlayerAction { status: 0, x: 3, y: 60, z: 4, face: 1, sequence: 7 }
        );
    }

    #[test]
    fn decode_chat_message_layout() {
        let mut w = Writer::new();
        w.write_string("hello world");
        w.write_i64(1234567890);
        w.write_i64(42);
        w.write_bool(false);
        w.write_varint(0);
        w.write_raw(&[0, 0, 0]);
        w.write_u8(1);
        let body = w.into_inner();
        let mut r = Reader::new(&body);
        let decoded = decode_serverbound(ids::play_serverbound::CHAT, &mut r).unwrap();
        assert_eq!(decoded, Serverbound::Chat { message: "hello world".into() });
        assert!(r.is_empty());
    }
}
