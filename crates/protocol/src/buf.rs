//! Packet buffer reader and writer implementing the Minecraft data types.

use aether_nbt::Tag;
use aether_util::Uuid;
use bytes::{BufMut, BytesMut};

use crate::ProtocolError;

/// Cursor over a single packet payload (without the leading packet id).
pub struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Reader { data, pos: 0 }
    }

    pub fn remaining(&self) -> usize {
        self.data.len() - self.pos
    }

    pub fn position(&self) -> usize {
        self.pos
    }

    pub fn is_empty(&self) -> bool {
        self.remaining() == 0
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], ProtocolError> {
        if self.remaining() < n {
            return Err(ProtocolError::UnexpectedEof);
        }
        let s = &self.data[self.pos..self.pos + n];
        self.pos += n;
        Ok(s)
    }

    pub fn read_u8(&mut self) -> Result<u8, ProtocolError> {
        Ok(self.take(1)?[0])
    }

    pub fn read_i8(&mut self) -> Result<i8, ProtocolError> {
        Ok(self.read_u8()? as i8)
    }

    pub fn read_u16(&mut self) -> Result<u16, ProtocolError> {
        let b = self.take(2)?;
        Ok(u16::from_be_bytes([b[0], b[1]]))
    }

    pub fn read_i16(&mut self) -> Result<i16, ProtocolError> {
        Ok(self.read_u16()? as i16)
    }

    pub fn read_u32(&mut self) -> Result<u32, ProtocolError> {
        let b = self.take(4)?;
        Ok(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }

    pub fn read_i32(&mut self) -> Result<i32, ProtocolError> {
        Ok(self.read_u32()? as i32)
    }

    pub fn read_i64(&mut self) -> Result<i64, ProtocolError> {
        let b = self.take(8)?;
        Ok(i64::from_be_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]))
    }

    pub fn read_f32(&mut self) -> Result<f32, ProtocolError> {
        Ok(f32::from_bits(self.read_u32()?))
    }

    pub fn read_f64(&mut self) -> Result<f64, ProtocolError> {
        Ok(f64::from_bits(self.read_i64()? as u64))
    }

    pub fn read_bool(&mut self) -> Result<bool, ProtocolError> {
        match self.read_u8()? {
            0 => Ok(false),
            1 => Ok(true),
            other => Err(ProtocolError::InvalidBool(other)),
        }
    }

    /// Reads a VarInt (LEB128, at most 5 bytes).
    pub fn read_varint(&mut self) -> Result<i32, ProtocolError> {
        let mut value: u32 = 0;
        for i in 0..5 {
            let b = self.read_u8()?;
            value |= ((b & 0x7F) as u32) << (7 * i);
            if b & 0x80 == 0 {
                return Ok(value as i32);
            }
        }
        Err(ProtocolError::VarIntTooLong)
    }

    /// Reads a VarLong (LEB128, at most 10 bytes).
    pub fn read_varlong(&mut self) -> Result<i64, ProtocolError> {
        let mut value: u64 = 0;
        for i in 0..10 {
            let b = self.read_u8()?;
            value |= ((b & 0x7F) as u64) << (7 * i);
            if b & 0x80 == 0 {
                return Ok(value as i64);
            }
        }
        Err(ProtocolError::VarLongTooLong)
    }

    /// Reads a UTF-8 string with a VarInt byte-length prefix.
    pub fn read_string(&mut self, max_chars: usize) -> Result<String, ProtocolError> {
        let len = self.read_varint()?;
        if len < 0 || len as usize > max_chars.saturating_mul(4).max(16) + 3 {
            return Err(ProtocolError::StringTooLong { len: len.max(0) as usize, max: max_chars });
        }
        let raw = self.take(len as usize)?;
        let s = std::str::from_utf8(raw).map_err(|_| ProtocolError::InvalidUtf8)?;
        if s.chars().count() > max_chars {
            return Err(ProtocolError::StringTooLong { len: raw.len(), max: max_chars });
        }
        Ok(s.to_string())
    }

    /// Reads an identifier (namespaced string). The vanilla protocol allows
    /// up to 32767 characters here; we keep a generous but bounded limit.
    pub fn read_identifier(&mut self) -> Result<String, ProtocolError> {
        let s = self.read_string(32767)?;
        if s.is_empty() || !s.bytes().all(|b| b > 0x20 && b < 0x7F) {
            return Err(ProtocolError::InvalidIdentifier(s));
        }
        Ok(s)
    }

    pub fn read_uuid(&mut self) -> Result<Uuid, ProtocolError> {
        let b = self.take(16)?;
        let mut out = [0u8; 16];
        out.copy_from_slice(b);
        Ok(Uuid(out))
    }

    /// Reads exactly `n` bytes with no length prefix.
    pub fn read_fixed(&mut self, n: usize) -> Result<&'a [u8], ProtocolError> {
        self.take(n)
    }

    /// Reads a VarInt-prefixed byte array with an upper bound.
    pub fn read_byte_array(&mut self, max: usize) -> Result<Vec<u8>, ProtocolError> {
        let len = self.read_varint()?;
        if len < 0 || len as usize > max {
            return Err(ProtocolError::StringTooLong { len: len.max(0) as usize, max });
        }
        Ok(self.take(len as usize)?.to_vec())
    }

    /// Consumes and returns all remaining bytes.
    pub fn read_remaining(&mut self) -> Vec<u8> {
        let out = self.data[self.pos..].to_vec();
        self.pos = self.data.len();
        out
    }

    /// Decodes an unnamed network NBT tag.
    pub fn read_nbt(&mut self) -> Result<Tag, ProtocolError> {
        let (tag, used) = aether_nbt::read_network_prefix(&self.data[self.pos..])?;
        self.pos += used;
        Ok(tag)
    }

    /// Decodes a prefixed optional unnamed NBT tag.
    pub fn read_optional_nbt(&mut self) -> Result<Option<Tag>, ProtocolError> {
        if self.read_bool()? {
            Ok(Some(self.read_nbt()?))
        } else {
            Ok(None)
        }
    }

    pub fn expect_end(&self) -> Result<(), ProtocolError> {
        if self.remaining() == 0 {
            Ok(())
        } else {
            Err(ProtocolError::TrailingBytes(self.remaining()))
        }
    }
}

/// Growable writer for a single packet payload.
#[derive(Default)]
pub struct Writer {
    buf: BytesMut,
}

impl Writer {
    pub fn new() -> Self {
        Writer { buf: BytesMut::with_capacity(64) }
    }

    pub fn with_capacity(cap: usize) -> Self {
        Writer { buf: BytesMut::with_capacity(cap) }
    }

    pub fn len(&self) -> usize {
        self.buf.len()
    }

    pub fn is_empty(&self) -> bool {
        self.buf.is_empty()
    }

    pub fn as_slice(&self) -> &[u8] {
        &self.buf
    }

    pub fn into_inner(self) -> BytesMut {
        self.buf
    }

    pub fn write_u8(&mut self, v: u8) {
        self.buf.put_u8(v);
    }

    pub fn write_i8(&mut self, v: i8) {
        self.buf.put_u8(v as u8);
    }

    pub fn write_u16(&mut self, v: u16) {
        self.buf.put_u16(v);
    }

    pub fn write_i16(&mut self, v: i16) {
        self.buf.put_i16(v);
    }

    pub fn write_i32(&mut self, v: i32) {
        self.buf.put_i32(v);
    }

    pub fn write_i64(&mut self, v: i64) {
        self.buf.put_i64(v);
    }

    pub fn write_f32(&mut self, v: f32) {
        self.buf.put_f32(v);
    }

    pub fn write_f64(&mut self, v: f64) {
        self.buf.put_f64(v);
    }

    pub fn write_bool(&mut self, v: bool) {
        self.buf.put_u8(u8::from(v));
    }

    pub fn write_varint(&mut self, value: i32) {
        let mut v = value as u32;
        loop {
            if v & !0x7F == 0 {
                self.buf.put_u8(v as u8);
                break;
            }
            self.buf.put_u8(((v & 0x7F) | 0x80) as u8);
            v >>= 7;
        }
    }

    pub fn write_varlong(&mut self, value: i64) {
        let mut v = value as u64;
        loop {
            if v & !0x7F == 0 {
                self.buf.put_u8(v as u8);
                break;
            }
            self.buf.put_u8(((v & 0x7F) | 0x80) as u8);
            v >>= 7;
        }
    }

    pub fn write_string(&mut self, s: &str) {
        self.write_varint(s.len() as i32);
        self.buf.put_slice(s.as_bytes());
    }

    pub fn write_identifier(&mut self, s: &str) {
        self.write_string(s);
    }

    pub fn write_uuid(&mut self, uuid: &Uuid) {
        self.buf.put_slice(uuid.as_bytes());
    }

    pub fn write_byte_array(&mut self, data: &[u8]) {
        self.write_varint(data.len() as i32);
        self.buf.put_slice(data);
    }

    pub fn write_raw(&mut self, data: &[u8]) {
        self.buf.put_slice(data);
    }

    /// Writes an unnamed network NBT tag.
    pub fn write_nbt(&mut self, tag: &Tag) {
        self.buf.put_slice(&aether_nbt::write_network(tag));
    }

    pub fn write_optional_nbt(&mut self, tag: Option<&Tag>) {
        match tag {
            Some(t) => {
                self.write_bool(true);
                self.write_nbt(t);
            }
            None => self.write_bool(false),
        }
    }
}

/// Encodes a packet id followed by its body.
pub fn frame_packet(id: i32, body: &[u8]) -> Vec<u8> {
    let mut w = Writer::with_capacity(body.len() + 5);
    w.write_varint(id);
    w.write_raw(body);
    w.into_inner().to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn varint_roundtrip() {
        let values = [0, 1, 127, 128, 255, 300, 25565, 2097151, i32::MAX, -1, -2147483648];
        for v in values {
            let mut w = Writer::new();
            w.write_varint(v);
            let bytes = w.into_inner();
            assert!(bytes.len() <= 5, "VarInt {v} too long");
            let mut r = Reader::new(&bytes);
            assert_eq!(r.read_varint().unwrap(), v);
            assert!(r.is_empty());
        }
        // Known encodings.
        let mut w = Writer::new();
        w.write_varint(300);
        assert_eq!(&w.into_inner()[..], &[0xAC, 0x02]);
        let mut w = Writer::new();
        w.write_varint(-1);
        assert_eq!(&w.into_inner()[..], &[0xFF, 0xFF, 0xFF, 0xFF, 0x0F]);
    }

    #[test]
    fn varint_rejects_overlong() {
        let bytes = [0x80, 0x80, 0x80, 0x80, 0x80, 0x01];
        let mut r = Reader::new(&bytes);
        assert!(matches!(r.read_varint(), Err(ProtocolError::VarIntTooLong)));
    }

    #[test]
    fn varlong_roundtrip() {
        for v in [0i64, 1, 2604, i64::MAX, -1, i64::MIN] {
            let mut w = Writer::new();
            w.write_varlong(v);
            let bytes = w.into_inner();
            let mut r = Reader::new(&bytes);
            assert_eq!(r.read_varlong().unwrap(), v);
        }
    }

    #[test]
    fn strings_and_bounds() {
        let mut w = Writer::new();
        w.write_string("AetherProbe");
        let bytes = w.into_inner();
        let mut r = Reader::new(&bytes);
        assert_eq!(r.read_string(16).unwrap(), "AetherProbe");
        let mut r = Reader::new(&bytes);
        assert!(r.read_string(4).is_err());
    }
}
