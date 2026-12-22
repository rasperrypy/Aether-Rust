//! Minecraft Java Edition 26.3 (protocol 777) wire format.
//!
//! The crate contains the primitive data types ([`buf`]), the exact packet
//! identifiers generated from the official 26.3 data generator report
//! ([`ids`]) and typed packet definitions for the packets Aether implements
//! ([`packets`]).

pub mod buf;
pub mod ids;
pub mod packets;

pub use buf::{Reader, Writer};
pub use ids::PROTOCOL_VERSION;

use aether_nbt::Tag;

#[derive(Debug, thiserror::Error)]
pub enum ProtocolError {
    #[error("unexpected end of packet")]
    UnexpectedEof,
    #[error("VarInt is longer than 5 bytes")]
    VarIntTooLong,
    #[error("VarLong is longer than 10 bytes")]
    VarLongTooLong,
    #[error("string of {len} bytes exceeds the limit of {max} characters")]
    StringTooLong { len: usize, max: usize },
    #[error("invalid UTF-8 in string")]
    InvalidUtf8,
    #[error("invalid identifier: {0}")]
    InvalidIdentifier(String),
    #[error("invalid boolean value {0}")]
    InvalidBool(u8),
    #[error("NBT error: {0}")]
    Nbt(#[from] aether_nbt::NbtError),
    #[error("trailing bytes after packet: {0}")]
    TrailingBytes(usize),
    #[error("invalid text component payload")]
    InvalidComponent,
    #[error("unknown packet id {id} in state {state}")]
    UnknownPacket { state: &'static str, id: i32 },
    #[error("invalid enum value {value} for {name}")]
    InvalidEnum { name: &'static str, value: i32 },
}

/// A text component sent as unnamed network NBT.
pub type TextComponent = Tag;

/// Produces a JSON text component string for packets that still use JSON
/// (status response, login disconnect, server list ping).
pub fn json_text(text: &str) -> String {
    serde_json::json!({ "text": text }).to_string()
}

/// Escapes a string for embedding in a JSON string literal.
pub fn json_escape(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_else(|_| "\"\"".to_string())
}
