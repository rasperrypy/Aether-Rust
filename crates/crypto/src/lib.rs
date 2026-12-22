//! Cryptography used by the Minecraft Java protocol.
//!
//! - RSA-1024 with PKCS#1 v1.5 padding for the login key exchange.
//! - AES-128/CFB8 as a stream cipher for the encrypted connection.
//! - SHA-1 based Minecraft server hash for session verification.
//!
//! Primitives come from maintained RustCrypto crates; no primitive is
//! re-implemented here.

use aes::cipher::{BlockEncrypt, KeyInit};
use rand::rngs::OsRng;
use rsa::pkcs1v15::Pkcs1v15Encrypt;
use rsa::pkcs8::{DecodePublicKey, EncodePublicKey};
use rsa::{RsaPrivateKey, RsaPublicKey};
use sha1::{Digest, Sha1};

#[derive(Debug, thiserror::Error)]
pub enum CryptoError {
    #[error("RSA key generation failed: {0}")]
    Keygen(rsa::Error),
    #[error("RSA encryption failed: {0}")]
    Encrypt(rsa::Error),
    #[error("RSA decryption failed: {0}")]
    Decrypt(rsa::Error),
    #[error("invalid public key encoding: {0}")]
    PublicKeyEncoding(String),
    #[error("invalid key or IV length")]
    InvalidKeyLength,
}

/// Server RSA key pair (1024 bits, matching the vanilla protocol).
pub struct ServerKey {
    private: RsaPrivateKey,
    public_der: Vec<u8>,
}

impl ServerKey {
    pub fn generate() -> Result<Self, CryptoError> {
        let private = RsaPrivateKey::new(&mut OsRng, 1024).map_err(CryptoError::Keygen)?;
        let public_der = private
            .to_public_key()
            .to_public_key_der()
            .map_err(|e| CryptoError::PublicKeyEncoding(e.to_string()))?
            .as_bytes()
            .to_vec();
        Ok(ServerKey { private, public_der })
    }

    /// X.509 SubjectPublicKeyInfo DER bytes, as sent in Encryption Request.
    pub fn public_key_der(&self) -> &[u8] {
        &self.public_der
    }

    /// Decrypts RSA PKCS#1 v1.5 ciphertext (shared secret or verify token).
    pub fn decrypt(&self, ciphertext: &[u8]) -> Result<Vec<u8>, CryptoError> {
        self.private.decrypt(Pkcs1v15Encrypt, ciphertext).map_err(CryptoError::Decrypt)
    }
}

/// Encrypts with a DER-encoded RSA public key (used by the test client).
pub fn encrypt_with_public_der(public_der: &[u8], plaintext: &[u8]) -> Result<Vec<u8>, CryptoError> {
    let key = RsaPublicKey::from_public_key_der(public_der)
        .map_err(|e| CryptoError::PublicKeyEncoding(e.to_string()))?;
    key.encrypt(&mut OsRng, Pkcs1v15Encrypt, plaintext).map_err(CryptoError::Encrypt)
}

/// AES-128/CFB8 stream cipher. Minecraft uses the shared secret as both key
/// and IV, and encrypts both directions independently with the same keystream
/// cipher (CFB8 encryption is symmetric).
pub struct StreamCipher {
    cipher: aes::Aes128,
    shift: [u8; 16],
    encrypting: bool,
}

impl StreamCipher {
    /// Creates a cipher for one direction of an encrypted connection.
    /// `encrypting` selects whether the input (`false`, decrypt) or the output
    /// (`true`, encrypt) byte feeds the CFB8 shift register.
    pub fn new_direction(shared_secret: &[u8], encrypting: bool) -> Result<Self, CryptoError> {
        if shared_secret.len() != 16 {
            return Err(CryptoError::InvalidKeyLength);
        }
        let cipher = aes::Aes128::new_from_slice(shared_secret).map_err(|_| CryptoError::InvalidKeyLength)?;
        let mut shift = [0u8; 16];
        shift.copy_from_slice(shared_secret);
        Ok(StreamCipher { cipher, shift, encrypting })
    }

    /// CFB8 encryption/decryption in place, keeping state across calls.
    pub fn apply(&mut self, data: &mut [u8]) {
        for byte in data.iter_mut() {
            let input = *byte;
            let mut block = aes::cipher::generic_array::GenericArray::clone_from_slice(&self.shift);
            self.cipher.encrypt_block(&mut block);
            let out = input ^ block[0];
            *byte = out;
            let feedback = if self.encrypting { out } else { input };
            self.shift.copy_within(1..16, 0);
            self.shift[15] = feedback;
        }
    }
}

/// Compares two byte strings without early exit, so that token checks do not
/// leak timing information.
pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// Computes the Minecraft "server hash" used for session verification.
///
/// SHA-1 over `server_id || shared_secret || public_key`, formatted like
/// Java's `new BigInteger(digest).toString(16)` (signed two's complement hex).
pub fn minecraft_server_hash(server_id: &str, shared_secret: &[u8], public_key_der: &[u8]) -> String {
    let mut hasher = Sha1::new();
    hasher.update(server_id.as_bytes());
    hasher.update(shared_secret);
    hasher.update(public_key_der);
    let digest: [u8; 20] = hasher.finalize().into();
    java_signed_hex(&digest)
}

/// Formats a 160-bit digest the way `BigInteger(byte[]).toString(16)` does.
pub fn java_signed_hex(digest: &[u8]) -> String {
    let negative = digest.first().map(|b| b & 0x80 != 0).unwrap_or(false);
    let magnitude: Vec<u8> = if negative {
        // Two's complement negation of the big-endian digest.
        let mut out = Vec::with_capacity(digest.len());
        let mut carry = 1u16;
        for &b in digest.iter().rev() {
            let v = (!b) as u16 + carry;
            out.push(v as u8);
            carry = v >> 8;
        }
        out.reverse();
        out
    } else {
        digest.to_vec()
    };
    let mut hex = String::with_capacity(magnitude.len() * 2 + 1);
    let mut started = false;
    for b in magnitude {
        if !started {
            if b == 0 {
                continue;
            }
            started = true;
            use std::fmt::Write;
            let _ = write!(hex, "{:x}", b);
        } else {
            use std::fmt::Write;
            let _ = write!(hex, "{:02x}", b);
        }
    }
    if hex.is_empty() {
        hex.push('0');
    }
    if negative {
        format!("-{}", hex)
    } else {
        hex
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rsa_exchange_roundtrip() {
        let key = ServerKey::generate().unwrap();
        let secret = [7u8; 16];
        let ct = encrypt_with_public_der(key.public_key_der(), &secret).unwrap();
        assert_eq!(key.decrypt(&ct).unwrap(), secret);
        // Public key DER is SubjectPublicKeyInfo: SEQUENCE of SEQUENCE (algorithm, BIT STRING).
        assert_eq!(key.public_key_der()[0], 0x30);
        assert!(key.public_key_der().len() > 100);
    }

    #[test]
    fn stream_cipher_roundtrip() {
        let mut a = StreamCipher::new_direction(&[9u8; 16], true).unwrap();
        let mut b = StreamCipher::new_direction(&[9u8; 16], false).unwrap();
        let mut msg = b"the quick brown fox".to_vec();
        a.apply(&mut msg);
        assert_ne!(msg, b"the quick brown fox");
        // State is kept across chunked calls on both sides.
        let mut b2 = StreamCipher::new_direction(&[9u8; 16], false).unwrap();
        let mut part1 = msg[..7].to_vec();
        let mut part2 = msg[7..].to_vec();
        b2.apply(&mut part1);
        b2.apply(&mut part2);
        part1.extend_from_slice(&part2);
        assert_eq!(part1, b"the quick brown fox");
        b.apply(&mut msg);
        assert_eq!(msg, b"the quick brown fox");
        assert!(StreamCipher::new_direction(&[0u8; 15], true).is_err());
    }

    #[test]
    fn server_hash_known_vectors() {
        // Positive digest (leading bit clear).
        assert_eq!(java_signed_hex(&[0x12, 0x34, 0x56]), "123456");
        // Leading zero bytes are stripped.
        assert_eq!(java_signed_hex(&[0x00, 0x0a]), "a");
        // Negative digest: two's complement magnitude, like BigInteger.
        assert_eq!(java_signed_hex(&[0x80, 0x00]), "-8000");
        assert_eq!(java_signed_hex(&[0xff, 0xff]), "-1");
        assert_eq!(java_signed_hex(&[0x00]), "0");
        // Hashing is deterministic.
        let h1 = minecraft_server_hash("", &[1u8; 16], b"key");
        let h2 = minecraft_server_hash("", &[1u8; 16], b"key");
        assert_eq!(h1, h2);
        assert!(!h1.is_empty());
    }

    #[test]
    fn constant_time_equality() {
        assert!(constant_time_eq(b"token", b"token"));
        assert!(!constant_time_eq(b"token", b"tokeN"));
        assert!(!constant_time_eq(b"token", b"tokens"));
        assert!(constant_time_eq(b"", b""));
    }
}
