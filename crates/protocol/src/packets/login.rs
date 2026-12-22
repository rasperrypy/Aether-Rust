//! Login state packets.

use aether_util::Uuid;

use crate::buf::{Reader, Writer};
use crate::ids;
use crate::packets::{write_game_profile, GameProfile};
use crate::ProtocolError;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Clientbound {
    Disconnect { reason_json: String },
    EncryptionRequest { server_id: String, public_key: Vec<u8>, verify_token: Vec<u8>, should_authenticate: bool },
    LoginSuccess { profile: GameProfile, session_id: Uuid },
    SetCompression { threshold: i32 },
}

impl Clientbound {
    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer::new();
        match self {
            Clientbound::Disconnect { reason_json } => {
                w.write_varint(ids::login_clientbound::LOGIN_DISCONNECT);
                w.write_string(reason_json);
            }
            Clientbound::EncryptionRequest { server_id, public_key, verify_token, should_authenticate } => {
                w.write_varint(ids::login_clientbound::HELLO);
                w.write_string(server_id);
                w.write_byte_array(public_key);
                w.write_byte_array(verify_token);
                w.write_bool(*should_authenticate);
            }
            Clientbound::LoginSuccess { profile, session_id } => {
                w.write_varint(ids::login_clientbound::LOGIN_FINISHED);
                write_game_profile(&mut w, profile);
                w.write_uuid(session_id);
            }
            Clientbound::SetCompression { threshold } => {
                w.write_varint(ids::login_clientbound::LOGIN_COMPRESSION);
                w.write_varint(*threshold);
            }
        }
        w.into_inner().to_vec()
    }

    pub fn id(&self) -> i32 {
        match self {
            Clientbound::Disconnect { .. } => ids::login_clientbound::LOGIN_DISCONNECT,
            Clientbound::EncryptionRequest { .. } => ids::login_clientbound::HELLO,
            Clientbound::LoginSuccess { .. } => ids::login_clientbound::LOGIN_FINISHED,
            Clientbound::SetCompression { .. } => ids::login_clientbound::LOGIN_COMPRESSION,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Serverbound {
    Start { name: String, uuid: Uuid },
    EncryptionResponse { shared_secret: Vec<u8>, verify_token: Vec<u8> },
    LoginPluginResponse { message_id: i32, data: Option<Vec<u8>> },
    LoginAcknowledged,
    CookieResponse { key: String, payload: Option<Vec<u8>> },
    Unknown { id: i32 },
}

pub fn decode(id: i32, r: &mut Reader) -> Result<Serverbound, ProtocolError> {
    match id {
        ids::login_serverbound::HELLO => {
            let name = r.read_string(16)?;
            let uuid = r.read_uuid()?;
            Ok(Serverbound::Start { name, uuid })
        }
        ids::login_serverbound::KEY => {
            let shared_secret = r.read_byte_array(1024)?;
            let verify_token = r.read_byte_array(1024)?;
            Ok(Serverbound::EncryptionResponse { shared_secret, verify_token })
        }
        ids::login_serverbound::CUSTOM_QUERY_ANSWER => {
            let message_id = r.read_varint()?;
            let data = if r.read_bool()? { Some(r.read_remaining()) } else { None };
            Ok(Serverbound::LoginPluginResponse { message_id, data })
        }
        ids::login_serverbound::LOGIN_ACKNOWLEDGED => Ok(Serverbound::LoginAcknowledged),
        ids::login_serverbound::COOKIE_RESPONSE => {
            let key = r.read_identifier()?;
            let payload = if r.read_bool()? { Some(r.read_byte_array(5120)?) } else { None };
            Ok(Serverbound::CookieResponse { key, payload })
        }
        other => Ok(Serverbound::Unknown { id: other }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::packets::GameProfileProperty;

    #[test]
    fn login_success_matches_vanilla_length() {
        // Vanilla 26.3 capture: Login Success for "AetherProbe" was 45 bytes.
        let profile = GameProfile::new(
            "d598b12d-4dc4-3c8a-9d56-e1322dfd76db".parse().unwrap(),
            "AetherProbe",
        );
        let packet = Clientbound::LoginSuccess { profile, session_id: Uuid::NIL };
        let bytes = packet.encode();
        assert_eq!(bytes.len(), 1 + 16 + 1 + 11 + 1 + 16);
        assert_eq!(bytes[0], 2);
    }

    #[test]
    fn login_success_with_property() {
        let mut profile = GameProfile::new(Uuid::NIL, "Steve");
        profile.properties.push(GameProfileProperty {
            name: "textures".into(),
            value: "abc".into(),
            signature: Some("sig".into()),
        });
        let bytes = Clientbound::LoginSuccess { profile, session_id: Uuid::NIL }.encode();
        let mut r = Reader::new(&bytes[1..]);
        let uuid = r.read_uuid().unwrap();
        assert_eq!(uuid, Uuid::NIL);
        assert_eq!(r.read_string(16).unwrap(), "Steve");
        assert_eq!(r.read_varint().unwrap(), 1);
        assert_eq!(r.read_string(32767).unwrap(), "textures");
        assert_eq!(r.read_string(32767).unwrap(), "abc");
        assert!(r.read_bool().unwrap());
        assert_eq!(r.read_string(32767).unwrap(), "sig");
    }
}
