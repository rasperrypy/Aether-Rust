//! Configuration state packets.

use aether_nbt::Tag;
use aether_util::Uuid;
use bytes::Bytes;

use crate::buf::{Reader, Writer};
use crate::ids;
use crate::packets::{
    read_client_info, read_known_packs, write_known_packs, ClientInfo, KnownPack,
};
use crate::ProtocolError;

#[derive(Clone, Debug)]
pub enum Clientbound {
    CookieRequest { key: String },
    PluginMessage { channel: String, data: Vec<u8> },
    Disconnect { reason: Tag },
    FinishConfiguration,
    KeepAlive { id: i64 },
    Ping { id: i32 },
    ResetChat,
    /// A pre-serialized Registry Data payload (registry id + entries) taken
    /// verbatim from the official 26.3 synchronized registry data.
    RegistryDataRaw { payload: Bytes },
    /// A pre-serialized Update Tags payload (official 26.3 tag data).
    UpdateTagsRaw { payload: Bytes },
    UpdateEnabledFeatures { features: Vec<String> },
    SelectKnownPacks { packs: Vec<KnownPack> },
    ClearDialog,
    PostEffects { effects: Vec<String> },
}

impl Clientbound {
    pub fn id(&self) -> i32 {
        match self {
            Clientbound::CookieRequest { .. } => ids::configuration_clientbound::COOKIE_REQUEST,
            Clientbound::PluginMessage { .. } => ids::configuration_clientbound::CUSTOM_PAYLOAD,
            Clientbound::Disconnect { .. } => ids::configuration_clientbound::DISCONNECT,
            Clientbound::FinishConfiguration => ids::configuration_clientbound::FINISH_CONFIGURATION,
            Clientbound::KeepAlive { .. } => ids::configuration_clientbound::KEEP_ALIVE,
            Clientbound::Ping { .. } => ids::configuration_clientbound::PING,
            Clientbound::ResetChat => ids::configuration_clientbound::RESET_CHAT,
            Clientbound::RegistryDataRaw { .. } => ids::configuration_clientbound::REGISTRY_DATA,
            Clientbound::UpdateTagsRaw { .. } => ids::configuration_clientbound::UPDATE_TAGS,
            Clientbound::UpdateEnabledFeatures { .. } => {
                ids::configuration_clientbound::UPDATE_ENABLED_FEATURES
            }
            Clientbound::SelectKnownPacks { .. } => ids::configuration_clientbound::SELECT_KNOWN_PACKS,
            Clientbound::ClearDialog => ids::configuration_clientbound::CLEAR_DIALOG,
            Clientbound::PostEffects { .. } => ids::configuration_clientbound::POST_EFFECTS,
        }
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer::new();
        w.write_varint(self.id());
        match self {
            Clientbound::CookieRequest { key } => w.write_identifier(key),
            Clientbound::PluginMessage { channel, data } => {
                w.write_identifier(channel);
                w.write_raw(data);
            }
            Clientbound::Disconnect { reason } => w.write_nbt(reason),
            Clientbound::FinishConfiguration => {}
            Clientbound::KeepAlive { id } => w.write_i64(*id),
            Clientbound::Ping { id } => w.write_i32(*id),
            Clientbound::ResetChat => {}
            Clientbound::RegistryDataRaw { payload } | Clientbound::UpdateTagsRaw { payload } => {
                w.write_raw(payload)
            }
            Clientbound::UpdateEnabledFeatures { features } => {
                w.write_varint(features.len() as i32);
                for f in features {
                    w.write_identifier(f);
                }
            }
            Clientbound::SelectKnownPacks { packs } => write_known_packs(&mut w, packs),
            Clientbound::ClearDialog => {}
            Clientbound::PostEffects { effects } => {
                w.write_varint(effects.len() as i32);
                for e in effects {
                    w.write_identifier(e);
                }
            }
        }
        w.into_inner().to_vec()
    }
}

#[derive(Clone, Debug)]
pub enum Serverbound {
    ClientInformation(ClientInfo),
    CookieResponse { key: String, payload: Option<Vec<u8>> },
    PluginMessage { channel: String, data: Vec<u8> },
    FinishConfiguration,
    KeepAlive { id: i64 },
    Pong { id: i32 },
    ResourcePackResponse { uuid: Uuid, result: i32 },
    SelectKnownPacks { packs: Vec<KnownPack> },
    AcceptCodeOfConduct,
    Unknown { id: i32 },
}

pub fn decode(id: i32, r: &mut Reader) -> Result<Serverbound, ProtocolError> {
    match id {
        ids::configuration_serverbound::CLIENT_INFORMATION => {
            Ok(Serverbound::ClientInformation(read_client_info(r)?))
        }
        ids::configuration_serverbound::COOKIE_RESPONSE => {
            let key = r.read_identifier()?;
            let payload = if r.read_bool()? { Some(r.read_byte_array(5120)?) } else { None };
            Ok(Serverbound::CookieResponse { key, payload })
        }
        ids::configuration_serverbound::CUSTOM_PAYLOAD => {
            let channel = r.read_identifier()?;
            let data = r.read_remaining();
            Ok(Serverbound::PluginMessage { channel, data })
        }
        ids::configuration_serverbound::FINISH_CONFIGURATION => Ok(Serverbound::FinishConfiguration),
        ids::configuration_serverbound::KEEP_ALIVE => Ok(Serverbound::KeepAlive { id: r.read_i64()? }),
        ids::configuration_serverbound::PONG => Ok(Serverbound::Pong { id: r.read_i32()? }),
        ids::configuration_serverbound::RESOURCE_PACK => {
            let uuid = r.read_uuid()?;
            let result = r.read_varint()?;
            Ok(Serverbound::ResourcePackResponse { uuid, result })
        }
        ids::configuration_serverbound::SELECT_KNOWN_PACKS => {
            Ok(Serverbound::SelectKnownPacks { packs: read_known_packs(r, 64)? })
        }
        ids::configuration_serverbound::ACCEPT_CODE_OF_CONDUCT => Ok(Serverbound::AcceptCodeOfConduct),
        other => Ok(Serverbound::Unknown { id: other }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn brand_plugin_message_matches_vanilla() {
        let packet = Clientbound::PluginMessage {
            channel: "minecraft:brand".into(),
            data: {
                let mut w = Writer::new();
                w.write_string("vanilla");
                w.into_inner().to_vec()
            },
        };
        let bytes = packet.encode();
        // Vanilla 26.3 configuration custom_payload with brand "vanilla":
        // 01 | 0f "minecraft:brand" | 07 "vanilla" = 25 bytes.
        assert_eq!(bytes.len(), 25);
        assert_eq!(bytes[0], 0x01);
        assert_eq!(&bytes[1..17], b"\x0fminecraft:brand");
        assert_eq!(&bytes[17..], b"\x07vanilla");
    }

    #[test]
    fn finish_configuration_is_empty() {
        assert_eq!(Clientbound::FinishConfiguration.encode(), vec![0x03]);
    }
}
