//! Status state: server list ping and pong.

use crate::buf::{Reader, Writer};
use crate::ids;
use crate::ProtocolError;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatusResponse {
    pub json: String,
}

impl StatusResponse {
    pub const ID: i32 = ids::status_clientbound::STATUS_RESPONSE;

    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer::new();
        w.write_varint(Self::ID);
        w.write_string(&self.json);
        w.into_inner().to_vec()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PongResponse {
    pub timestamp: i64,
}

impl PongResponse {
    pub const ID: i32 = ids::status_clientbound::PONG_RESPONSE;

    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer::new();
        w.write_varint(Self::ID);
        w.write_i64(self.timestamp);
        w.into_inner().to_vec()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Serverbound {
    Request,
    Ping { timestamp: i64 },
    Unknown { id: i32 },
}

pub fn decode(id: i32, r: &mut Reader) -> Result<Serverbound, ProtocolError> {
    match id {
        ids::status_serverbound::STATUS_REQUEST => Ok(Serverbound::Request),
        ids::status_serverbound::PING_REQUEST => Ok(Serverbound::Ping { timestamp: r.read_i64()? }),
        other => Ok(Serverbound::Unknown { id: other }),
    }
}
