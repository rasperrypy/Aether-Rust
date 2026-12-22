//! Handshaking state (serverbound `minecraft:intention`).

use crate::buf::Reader;
use crate::ids;
use crate::ProtocolError;

pub const INTENT_STATUS: i32 = 1;
pub const INTENT_LOGIN: i32 = 2;
pub const INTENT_TRANSFER: i32 = 3;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Handshake {
    pub protocol_version: i32,
    pub server_address: String,
    pub server_port: u16,
    pub intent: i32,
}

impl Handshake {
    pub const ID: i32 = ids::handshake_serverbound::INTENTION;

    pub fn decode(r: &mut Reader) -> Result<Self, ProtocolError> {
        let protocol_version = r.read_varint()?;
        let server_address = r.read_string(255)?;
        let server_port = r.read_u16()?;
        let intent = r.read_varint()?;
        Ok(Handshake { protocol_version, server_address, server_port, intent })
    }
}
