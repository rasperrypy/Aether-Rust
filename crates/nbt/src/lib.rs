//! NBT (Named Binary Tag) model and codec.
//!
//! Supports both on-disk NBT (named root tag) and the unnamed network variant
//! used by the Minecraft protocol since 1.20.3.

use std::fmt;

mod codec;

pub use codec::{read_network, read_network_prefix, read_root, write_network, write_network_compound, write_root, NbtError};

/// Tag type ids as defined by the NBT specification.
pub mod tag_type {
    pub const END: u8 = 0;
    pub const BYTE: u8 = 1;
    pub const SHORT: u8 = 2;
    pub const INT: u8 = 3;
    pub const LONG: u8 = 4;
    pub const FLOAT: u8 = 5;
    pub const DOUBLE: u8 = 6;
    pub const BYTE_ARRAY: u8 = 7;
    pub const STRING: u8 = 8;
    pub const LIST: u8 = 9;
    pub const COMPOUND: u8 = 10;
    pub const INT_ARRAY: u8 = 11;
    pub const LONG_ARRAY: u8 = 12;
}

#[derive(Clone, Debug, PartialEq)]
pub enum Tag {
    End,
    Byte(i8),
    Short(i16),
    Int(i32),
    Long(i64),
    Float(f32),
    Double(f64),
    ByteArray(Vec<u8>),
    String(String),
    List(Vec<Tag>),
    Compound(Compound),
    IntArray(Vec<i32>),
    LongArray(Vec<i64>),
}

impl Tag {
    pub fn type_id(&self) -> u8 {
        match self {
            Tag::End => tag_type::END,
            Tag::Byte(_) => tag_type::BYTE,
            Tag::Short(_) => tag_type::SHORT,
            Tag::Int(_) => tag_type::INT,
            Tag::Long(_) => tag_type::LONG,
            Tag::Float(_) => tag_type::FLOAT,
            Tag::Double(_) => tag_type::DOUBLE,
            Tag::ByteArray(_) => tag_type::BYTE_ARRAY,
            Tag::String(_) => tag_type::STRING,
            Tag::List(_) => tag_type::LIST,
            Tag::Compound(_) => tag_type::COMPOUND,
            Tag::IntArray(_) => tag_type::INT_ARRAY,
            Tag::LongArray(_) => tag_type::LONG_ARRAY,
        }
    }

    pub fn as_compound(&self) -> Option<&Compound> {
        match self {
            Tag::Compound(c) => Some(c),
            _ => None,
        }
    }

    pub fn as_compound_mut(&mut self) -> Option<&mut Compound> {
        match self {
            Tag::Compound(c) => Some(c),
            _ => None,
        }
    }

    /// Integer value of any numeric tag (Byte, Short, Int or Long).
    pub fn as_int(&self) -> Option<i64> {
        match self {
            Tag::Byte(v) => Some(*v as i64),
            Tag::Short(v) => Some(*v as i64),
            Tag::Int(v) => Some(*v as i64),
            Tag::Long(v) => Some(*v),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Tag::String(s) => Some(s),
            _ => None,
        }
    }

    pub fn as_byte_array(&self) -> Option<&[u8]> {
        match self {
            Tag::ByteArray(b) => Some(b),
            _ => None,
        }
    }

    pub fn as_long_array(&self) -> Option<&[i64]> {
        match self {
            Tag::LongArray(v) => Some(v),
            _ => None,
        }
    }

    pub fn as_list(&self) -> Option<&[Tag]> {
        match self {
            Tag::List(v) => Some(v),
            _ => None,
        }
    }

    pub fn string<S: Into<String>>(s: S) -> Tag {
        Tag::String(s.into())
    }

    pub fn compound(entries: impl IntoIterator<Item = (&'static str, Tag)>) -> Tag {
        let mut c = Compound::new();
        for (k, v) in entries {
            c.insert(k, v);
        }
        Tag::Compound(c)
    }

    /// Builds a plain text component: `{"text": "..."}` with optional color.
    pub fn text_component(text: &str, color: Option<&str>) -> Tag {
        let mut c = Compound::new();
        c.insert("text", Tag::String(text.to_string()));
        if let Some(color) = color {
            c.insert("color", Tag::String(color.to_string()));
        }
        Tag::Compound(c)
    }

    /// Builds a translatable text component.
    pub fn translate_component(key: &str, args: Vec<Tag>) -> Tag {
        let mut c = Compound::new();
        c.insert("translate", Tag::String(key.to_string()));
        if !args.is_empty() {
            c.insert("with", Tag::List(args));
        }
        Tag::Compound(c)
    }
}

/// An ordered NBT compound. Insertion order is preserved so that round trips
/// stay byte-for-byte stable where possible.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Compound {
    entries: Vec<(String, Tag)>,
}

impl Compound {
    pub fn new() -> Self {
        Compound { entries: Vec::new() }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &Tag)> {
        self.entries.iter().map(|(k, v)| (k.as_str(), v))
    }

    pub fn keys(&self) -> impl Iterator<Item = &str> {
        self.entries.iter().map(|(k, _)| k.as_str())
    }

    pub fn contains(&self, key: &str) -> bool {
        self.entries.iter().any(|(k, _)| k == key)
    }

    pub fn get(&self, key: &str) -> Option<&Tag> {
        self.entries.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }

    pub fn get_mut(&mut self, key: &str) -> Option<&mut Tag> {
        self.entries.iter_mut().find(|(k, _)| k == key).map(|(_, v)| v)
    }

    /// Inserts or replaces a tag. Existing keys keep their position.
    pub fn insert(&mut self, key: impl Into<String>, value: Tag) -> Option<Tag> {
        let key = key.into();
        if let Some(slot) = self.entries.iter_mut().find(|(k, _)| *k == key) {
            return Some(std::mem::replace(&mut slot.1, value));
        }
        self.entries.push((key, value));
        None
    }

    pub fn remove(&mut self, key: &str) -> Option<Tag> {
        let pos = self.entries.iter().position(|(k, _)| k == key)?;
        Some(self.entries.remove(pos).1)
    }

    pub fn get_compound(&self, key: &str) -> Option<&Compound> {
        self.get(key).and_then(|t| t.as_compound())
    }

    pub fn get_str(&self, key: &str) -> Option<&str> {
        self.get(key).and_then(|t| t.as_str())
    }

    pub fn get_i32(&self, key: &str) -> Option<i32> {
        match self.get(key)? {
            Tag::Int(v) => Some(*v),
            Tag::Byte(v) => Some(*v as i32),
            Tag::Short(v) => Some(*v as i32),
            _ => None,
        }
    }

    pub fn get_i64(&self, key: &str) -> Option<i64> {
        match self.get(key)? {
            Tag::Long(v) => Some(*v),
            Tag::Int(v) => Some(*v as i64),
            _ => None,
        }
    }

    pub fn get_f64(&self, key: &str) -> Option<f64> {
        match self.get(key)? {
            Tag::Double(v) => Some(*v),
            Tag::Float(v) => Some(*v as f64),
            _ => None,
        }
    }

    pub fn get_bool(&self, key: &str) -> Option<bool> {
        match self.get(key)? {
            Tag::Byte(v) => Some(*v != 0),
            _ => None,
        }
    }

    /// Returns the compound stored at `key` or creates an empty one.
    pub fn compound_mut(&mut self, key: &str) -> &mut Compound {
        if !matches!(self.get(key), Some(Tag::Compound(_))) {
            self.insert(key, Tag::Compound(Compound::new()));
        }
        self.get_mut(key).and_then(|t| t.as_compound_mut()).expect("just inserted")
    }

    pub fn insert_all(&mut self, other: Compound) {
        for (k, v) in other.entries {
            self.insert(k, v);
        }
    }
}

impl fmt::Display for Tag {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}", self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compound_preserves_order() {
        let mut c = Compound::new();
        c.insert("b", Tag::Int(2));
        c.insert("a", Tag::Int(1));
        c.insert("b", Tag::Int(3));
        let keys: Vec<_> = c.keys().collect();
        assert_eq!(keys, vec!["b", "a"]);
        assert_eq!(c.get_i32("b"), Some(3));
    }
}
