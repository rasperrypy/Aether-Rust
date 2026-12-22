use crate::tag_type;
use crate::{Compound, Tag};

/// Maximum nesting depth accepted while decoding, to stop hostile input.
const MAX_DEPTH: usize = 512;

#[derive(Debug, thiserror::Error)]
pub enum NbtError {
    #[error("unexpected end of NBT data")]
    UnexpectedEof,
    #[error("invalid NBT tag type {0}")]
    InvalidTag(u8),
    #[error("invalid UTF-8 in NBT string")]
    InvalidUtf8,
    #[error("NBT nesting is too deep")]
    TooDeep,
    #[error("invalid NBT list length {length} for element type {elem_type}")]
    InvalidListLength { length: i32, elem_type: u8 },
    #[error("NBT number {0} does not fit into a non-negative length")]
    InvalidLength(i32),
    #[error("trailing bytes after NBT value: {0}")]
    TrailingBytes(usize),
    #[error("expected an NBT compound at the root, found tag type {0}")]
    ExpectedCompound(u8),
    #[error("invalid text component payload: {0}")]
    InvalidComponent(&'static str),
}

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Reader { data, pos: 0 }
    }

    fn remaining(&self) -> usize {
        self.data.len() - self.pos
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], NbtError> {
        if self.remaining() < n {
            return Err(NbtError::UnexpectedEof);
        }
        let s = &self.data[self.pos..self.pos + n];
        self.pos += n;
        Ok(s)
    }

    fn u8(&mut self) -> Result<u8, NbtError> {
        Ok(self.take(1)?[0])
    }

    fn i8(&mut self) -> Result<i8, NbtError> {
        Ok(self.u8()? as i8)
    }

    fn u16(&mut self) -> Result<u16, NbtError> {
        let b = self.take(2)?;
        Ok(u16::from_be_bytes([b[0], b[1]]))
    }

    fn i16(&mut self) -> Result<i16, NbtError> {
        Ok(self.u16()? as i16)
    }

    fn i32(&mut self) -> Result<i32, NbtError> {
        let b = self.take(4)?;
        Ok(i32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn i64(&mut self) -> Result<i64, NbtError> {
        let b = self.take(8)?;
        Ok(i64::from_be_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]))
    }

    fn string(&mut self) -> Result<String, NbtError> {
        let len = self.u16()? as usize;
        let raw = self.take(len)?;
        String::from_utf8(raw.to_vec()).map_err(|_| NbtError::InvalidUtf8)
    }

    fn length(&mut self, elem_size: usize) -> Result<usize, NbtError> {
        let raw = self.i32()?;
        if raw < 0 {
            return Err(NbtError::InvalidLength(raw));
        }
        let len = raw as usize;
        if elem_size > 0 && len.saturating_mul(elem_size) > self.remaining() {
            return Err(NbtError::UnexpectedEof);
        }
        Ok(len)
    }

    fn payload(&mut self, type_id: u8, depth: usize) -> Result<Tag, NbtError> {
        if depth > MAX_DEPTH {
            return Err(NbtError::TooDeep);
        }
        Ok(match type_id {
            tag_type::END => Tag::End,
            tag_type::BYTE => Tag::Byte(self.i8()?),
            tag_type::SHORT => Tag::Short(self.i16()?),
            tag_type::INT => Tag::Int(self.i32()?),
            tag_type::LONG => Tag::Long(self.i64()?),
            tag_type::FLOAT => Tag::Float(f32::from_bits(self.i32()? as u32)),
            tag_type::DOUBLE => Tag::Double(f64::from_bits(self.i64()? as u64)),
            tag_type::BYTE_ARRAY => {
                let len = self.length(1)?;
                Tag::ByteArray(self.take(len)?.to_vec())
            }
            tag_type::STRING => Tag::String(self.string()?),
            tag_type::LIST => {
                let elem_type = self.u8()?;
                let len = self.length(if elem_type == tag_type::END { 0 } else { 1 })?;
                if elem_type == tag_type::END && len > 0 {
                    return Err(NbtError::InvalidListLength { length: len as i32, elem_type });
                }
                let mut items = Vec::with_capacity(len.min(4096));
                for _ in 0..len {
                    items.push(self.payload(elem_type, depth + 1)?);
                }
                Tag::List(items)
            }
            tag_type::COMPOUND => {
                let mut c = Compound::new();
                loop {
                    let t = self.u8()?;
                    if t == tag_type::END {
                        break;
                    }
                    if t > tag_type::LONG_ARRAY {
                        return Err(NbtError::InvalidTag(t));
                    }
                    let name = self.string()?;
                    let value = self.payload(t, depth + 1)?;
                    c.insert(name, value);
                }
                Tag::Compound(c)
            }
            tag_type::INT_ARRAY => {
                let len = self.length(4)?;
                let mut v = Vec::with_capacity(len.min(4096));
                for _ in 0..len {
                    v.push(self.i32()?);
                }
                Tag::IntArray(v)
            }
            tag_type::LONG_ARRAY => {
                let len = self.length(8)?;
                let mut v = Vec::with_capacity(len.min(4096));
                for _ in 0..len {
                    v.push(self.i64()?);
                }
                Tag::LongArray(v)
            }
            other => return Err(NbtError::InvalidTag(other)),
        })
    }
}

struct Writer {
    buf: Vec<u8>,
}

impl Writer {
    fn new() -> Self {
        Writer { buf: Vec::with_capacity(64) }
    }

    fn u8(&mut self, v: u8) {
        self.buf.push(v);
    }

    fn i16(&mut self, v: i16) {
        self.buf.extend_from_slice(&v.to_be_bytes());
    }

    fn u16(&mut self, v: u16) {
        self.buf.extend_from_slice(&v.to_be_bytes());
    }

    fn i32(&mut self, v: i32) {
        self.buf.extend_from_slice(&v.to_be_bytes());
    }

    fn i64(&mut self, v: i64) {
        self.buf.extend_from_slice(&v.to_be_bytes());
    }

    fn string(&mut self, s: &str) {
        let bytes = s.as_bytes();
        debug_assert!(bytes.len() <= u16::MAX as usize);
        self.u16(bytes.len() as u16);
        self.buf.extend_from_slice(bytes);
    }

    fn payload(&mut self, tag: &Tag) {
        match tag {
            Tag::End => {}
            Tag::Byte(v) => self.u8(*v as u8),
            Tag::Short(v) => self.i16(*v),
            Tag::Int(v) => self.i32(*v),
            Tag::Long(v) => self.i64(*v),
            Tag::Float(v) => self.i32(v.to_bits() as i32),
            Tag::Double(v) => self.i64(v.to_bits() as i64),
            Tag::ByteArray(v) => {
                self.i32(v.len() as i32);
                self.buf.extend_from_slice(v);
            }
            Tag::String(s) => self.string(s),
            Tag::List(items) => {
                let elem_type = items.first().map(|t| t.type_id()).unwrap_or(tag_type::END);
                self.u8(elem_type);
                self.i32(items.len() as i32);
                for item in items {
                    self.payload(item);
                }
            }
            Tag::Compound(c) => {
                for (name, value) in c.iter() {
                    self.u8(value.type_id());
                    self.string(name);
                    self.payload(value);
                }
                self.u8(tag_type::END);
            }
            Tag::IntArray(v) => {
                self.i32(v.len() as i32);
                for x in v {
                    self.i32(*x);
                }
            }
            Tag::LongArray(v) => {
                self.i32(v.len() as i32);
                for x in v {
                    self.i64(*x);
                }
            }
        }
    }
}

/// Decodes a named-root NBT document (file format) and returns its root compound.
pub fn read_root(data: &[u8]) -> Result<Compound, NbtError> {
    let mut r = Reader::new(data);
    let t = r.u8()?;
    if t != tag_type::COMPOUND {
        return Err(NbtError::ExpectedCompound(t));
    }
    let _name = r.string()?;
    match r.payload(t, 0)? {
        Tag::Compound(c) => Ok(c),
        _ => unreachable!(),
    }
}

/// Encodes a compound as a named-root NBT document (file format).
pub fn write_root(name: &str, root: &Compound) -> Vec<u8> {
    let mut w = Writer::new();
    w.u8(tag_type::COMPOUND);
    w.string(name);
    w.payload(&Tag::Compound(root.clone()));
    w.buf
}

/// Decodes an unnamed network NBT value (single tag, no name).
pub fn read_network(data: &[u8]) -> Result<Tag, NbtError> {
    let mut r = Reader::new(data);
    let t = r.u8()?;
    let tag = r.payload(t, 0)?;
    if r.remaining() != 0 {
        return Err(NbtError::TrailingBytes(r.remaining()));
    }
    Ok(tag)
}

/// Decodes an unnamed network NBT value from a prefix of `data`, returning the
/// tag and the number of consumed bytes. Used for registry blobs.
pub fn read_network_prefix(data: &[u8]) -> Result<(Tag, usize), NbtError> {
    let mut r = Reader::new(data);
    let t = r.u8()?;
    let tag = r.payload(t, 0)?;
    Ok((tag, r.pos))
}

/// Encodes a single tag in unnamed network form.
pub fn write_network(tag: &Tag) -> Vec<u8> {
    let mut w = Writer::new();
    w.u8(tag.type_id());
    w.payload(tag);
    w.buf
}

/// Encodes a network compound (text components, etc.).
pub fn write_network_compound(c: &Compound) -> Vec<u8> {
    write_network(&Tag::Compound(c.clone()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn root_roundtrip() {
        let mut level = Compound::new();
        level.insert("LevelName", Tag::String("world".into()));
        level.insert("DataVersion", Tag::Int(5023));
        level.insert("version_history", Tag::List(vec![Tag::Int(5023)]));
        let mut spawn = Compound::new();
        spawn.insert("pos", Tag::List(vec![Tag::Int(0), Tag::Int(-60), Tag::Int(0)]));
        spawn.insert("yaw", Tag::Float(0.0));
        level.insert("spawn", Tag::Compound(spawn));
        let bytes = write_root("Data", &level);
        let read = read_root(&bytes).unwrap();
        assert_eq!(read, level);
    }

    #[test]
    fn network_roundtrip_empty_list_and_negative_lengths() {
        let mut c = Compound::new();
        c.insert("empty", Tag::List(vec![]));
        c.insert("longs", Tag::LongArray(vec![1, -2, i64::MAX]));
        let bytes = write_network(&Tag::Compound(c.clone()));
        assert_eq!(read_network(&bytes).unwrap(), Tag::Compound(c));
        // Truncated input must fail cleanly.
        assert!(read_network(&bytes[..bytes.len() - 1]).is_err());
        // Negative array length must fail cleanly.
        assert!(read_network(&[7, 0xFF, 0xFF, 0xFF, 0xFF]).is_err());
    }

    #[test]
    fn deep_nesting_is_rejected() {
        // 600 nested compound headers using empty names.
        let mut bytes = vec![10u8];
        for _ in 0..600 {
            bytes.extend_from_slice(&[10, 0, 0]);
        }
        assert!(matches!(read_network(&bytes), Err(NbtError::TooDeep)));
    }

    #[test]
    fn text_component_matches_vanilla_server_data() {
        // Vanilla 26.3 Server Data MOTD "Aether probe" (captured):
        // 08 00 0c "Aether probe" then icon-present=false.
        let tag = Tag::String("Aether probe".into());
        let bytes = write_network(&tag);
        assert_eq!(
            bytes,
            vec![8, 0, 12, b'A', b'e', b't', b'h', b'e', b'r', b' ', b'p', b'r', b'o', b'b', b'e']
        );
    }
}
