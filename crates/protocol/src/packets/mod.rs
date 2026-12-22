//! Typed packets for every protocol state of Minecraft 26.3.

pub mod config;
pub mod handshake;
pub mod login;
pub mod play;
pub mod status;

use aether_util::Uuid;

use crate::buf::{Reader, Writer};
use crate::ProtocolError;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KnownPack {
    pub namespace: String,
    pub id: String,
    pub version: String,
}

pub fn write_known_packs(w: &mut Writer, packs: &[KnownPack]) {
    w.write_varint(packs.len() as i32);
    for pack in packs {
        w.write_string(&pack.namespace);
        w.write_string(&pack.id);
        w.write_string(&pack.version);
    }
}

pub fn read_known_packs(r: &mut Reader, max: usize) -> Result<Vec<KnownPack>, ProtocolError> {
    let count = r.read_varint()?;
    if count < 0 || count as usize > max {
        return Err(ProtocolError::InvalidEnum { name: "known packs count", value: count });
    }
    let mut packs = Vec::with_capacity(count as usize);
    for _ in 0..count {
        packs.push(KnownPack {
            namespace: r.read_string(32767)?,
            id: r.read_string(32767)?,
            version: r.read_string(32767)?,
        });
    }
    Ok(packs)
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct GameProfileProperty {
    pub name: String,
    pub value: String,
    pub signature: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GameProfile {
    pub uuid: Uuid,
    pub name: String,
    pub properties: Vec<GameProfileProperty>,
}

impl GameProfile {
    pub fn new(uuid: Uuid, name: impl Into<String>) -> Self {
        GameProfile { uuid, name: name.into(), properties: Vec::new() }
    }
}

pub fn write_game_profile(w: &mut Writer, profile: &GameProfile) {
    w.write_uuid(&profile.uuid);
    w.write_string(&profile.name);
    w.write_varint(profile.properties.len() as i32);
    for prop in &profile.properties {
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

pub fn read_game_profile(r: &mut Reader) -> Result<GameProfile, ProtocolError> {
    let uuid = r.read_uuid()?;
    let name = r.read_string(16)?;
    let count = r.read_varint()?;
    if count < 0 || count > 32 {
        return Err(ProtocolError::InvalidEnum { name: "profile property count", value: count });
    }
    let mut properties = Vec::with_capacity(count as usize);
    for _ in 0..count {
        let name = r.read_string(32767)?;
        let value = r.read_string(32767)?;
        let signature = if r.read_bool()? { Some(r.read_string(32767)?) } else { None };
        properties.push(GameProfileProperty { name, value, signature });
    }
    Ok(GameProfile { uuid, name, properties })
}

/// An item stack without data components (26.3 slot format).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct ItemStack {
    pub item_id: i32,
    pub count: i32,
}

impl ItemStack {
    pub const EMPTY: ItemStack = ItemStack { item_id: 0, count: 0 };

    pub fn new(item_id: i32, count: i32) -> Self {
        ItemStack { item_id, count }
    }

    pub fn is_empty(&self) -> bool {
        self.count <= 0 || self.item_id <= 0
    }

    /// Encodes the slot: count, then item id, added components (0) and removed
    /// components (0) when the stack is non-empty.
    pub fn encode(&self, w: &mut Writer) {
        if self.is_empty() {
            w.write_varint(0);
        } else {
            w.write_varint(self.count);
            w.write_varint(self.item_id);
            w.write_varint(0); // added data components
            w.write_varint(0); // removed data components
        }
    }
}

/// Client settings sent in configuration and play.
#[derive(Clone, Debug, PartialEq)]
pub struct ClientInfo {
    pub locale: String,
    pub view_distance: i8,
    pub chat_mode: i32,
    pub chat_colors: bool,
    pub skin_parts: u8,
    pub main_hand: i32,
    pub enable_text_filtering: bool,
    pub allow_server_listings: bool,
    pub particle_status: i32,
}

impl Default for ClientInfo {
    fn default() -> Self {
        ClientInfo {
            locale: "en_us".into(),
            view_distance: 10,
            chat_mode: 0,
            chat_colors: true,
            skin_parts: 0x7F,
            main_hand: 1,
            enable_text_filtering: false,
            allow_server_listings: true,
            particle_status: 0,
        }
    }
}

pub fn read_client_info(r: &mut Reader) -> Result<ClientInfo, ProtocolError> {
    Ok(ClientInfo {
        locale: r.read_string(16)?,
        view_distance: r.read_i8()?,
        chat_mode: r.read_varint()?,
        chat_colors: r.read_bool()?,
        skin_parts: r.read_u8()?,
        main_hand: r.read_varint()?,
        enable_text_filtering: r.read_bool()?,
        allow_server_listings: r.read_bool()?,
        particle_status: r.read_varint()?,
    })
}

pub fn write_client_info(w: &mut Writer, info: &ClientInfo) {
    w.write_string(&info.locale);
    w.write_i8(info.view_distance);
    w.write_varint(info.chat_mode);
    w.write_bool(info.chat_colors);
    w.write_u8(info.skin_parts);
    w.write_varint(info.main_hand);
    w.write_bool(info.enable_text_filtering);
    w.write_bool(info.allow_server_listings);
    w.write_varint(info.particle_status);
}
