//! Small shared building blocks for Aether Server.
//!
//! This crate deliberately has no dependencies so that every other crate can
//! use it without pulling in extra code.

use std::fmt;
use std::str::FromStr;
use std::time::{SystemTime, UNIX_EPOCH};

/// A 128-bit UUID stored as raw big-endian bytes (network order).
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct Uuid(pub [u8; 16]);

impl Uuid {
    pub const NIL: Uuid = Uuid([0u8; 16]);

    pub const fn from_bytes(bytes: [u8; 16]) -> Self {
        Uuid(bytes)
    }

    pub const fn as_bytes(&self) -> &[u8; 16] {
        &self.0
    }

    pub fn from_i128(v: u128) -> Self {
        Uuid(v.to_be_bytes())
    }

    pub fn as_i128(&self) -> u128 {
        u128::from_be_bytes(self.0)
    }

    /// Returns the 32 lowercase hex digits without dashes.
    pub fn simple(&self) -> String {
        let mut s = String::with_capacity(32);
        for b in self.0 {
            use std::fmt::Write;
            let _ = write!(s, "{:02x}", b);
        }
        s
    }

    /// Returns the canonical hyphenated form, e.g. `d598b12d-4dc4-3c8a-...`.
    pub fn hyphenated(&self) -> String {
        let s = self.simple();
        format!("{}-{}-{}-{}-{}", &s[0..8], &s[8..12], &s[12..16], &s[16..20], &s[20..32])
    }

    /// Parses a UUID in hyphenated or simple form.
    pub fn parse(text: &str) -> Option<Uuid> {
        text.parse().ok()
    }

    /// Creates a name-based UUID (version 3, MD5) from a precomputed digest.
    pub fn from_md5(mut digest: [u8; 16]) -> Uuid {
        digest[6] = (digest[6] & 0x0F) | 0x30;
        digest[8] = (digest[8] & 0x3F) | 0x80;
        Uuid(digest)
    }
}

impl fmt::Display for Uuid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.hyphenated())
    }
}

impl fmt::Debug for Uuid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Uuid({})", self.hyphenated())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UuidParseError;

impl fmt::Display for UuidParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("invalid UUID")
    }
}

impl std::error::Error for UuidParseError {}

impl FromStr for Uuid {
    type Err = UuidParseError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let hex: String = text.chars().filter(|c| *c != '-').collect();
        if hex.len() != 32 {
            return Err(UuidParseError);
        }
        let mut bytes = [0u8; 16];
        for (i, byte) in bytes.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).map_err(|_| UuidParseError)?;
        }
        Ok(Uuid(bytes))
    }
}

/// Current UNIX time in milliseconds.
pub fn unix_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Current UNIX time in seconds.
pub fn unix_seconds() -> i64 {
    unix_millis() / 1000
}

/// Formats a byte slice as lowercase hex.
pub fn hex_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(out, "{:02x}", b);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uuid_roundtrip() {
        let u = Uuid::parse("d598b12d-4dc4-3c8a-9d56-e1322dfd76db").unwrap();
        assert_eq!(u.hyphenated(), "d598b12d-4dc4-3c8a-9d56-e1322dfd76db");
        assert_eq!(Uuid::parse(&u.simple()).unwrap(), u);
        assert!(Uuid::parse("not-a-uuid").is_none());
    }

    #[test]
    fn uuid_md5_version_bits() {
        let u = Uuid::from_md5([0xFF; 16]);
        assert_eq!(u.0[6] >> 4, 3);
        assert_eq!(u.0[8] >> 6, 2);
    }
}
