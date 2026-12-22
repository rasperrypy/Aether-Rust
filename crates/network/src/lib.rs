//! Connection framing for the Minecraft Java protocol.
//!
//! A frame is `VarInt length` followed by either the packet (no compression)
//! or `VarInt uncompressed length` + zlib data (compression enabled). Once
//! encryption is enabled every byte on the socket is AES-128/CFB8 encrypted.

use std::io;
use std::time::Duration;

use aether_compression::{compress, decompress};
use aether_crypto::{CryptoError, StreamCipher};
use bytes::{Buf, BytesMut};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::TcpStream;

/// Maximum accepted packet length (protocol limit: 2^21 - 1).
pub const MAX_PACKET_SIZE: usize = 2_097_151;
/// Maximum accepted compressed frame length.
const MAX_FRAME_SIZE: usize = MAX_PACKET_SIZE + 1024;

#[derive(Debug, thiserror::Error)]
pub enum NetError {
    #[error("i/o error: {0}")]
    Io(#[from] io::Error),
    #[error("connection closed")]
    Closed,
    #[error("packet too large: {0} bytes")]
    TooLarge(usize),
    #[error("invalid packet frame: {0}")]
    Frame(String),
    #[error("compression error: {0}")]
    Compression(#[from] aether_compression::CompressionError),
    #[error("encryption error: {0}")]
    Crypto(#[from] CryptoError),
}

/// Reads a VarInt from the front of `data`. Returns `None` if incomplete.
fn peek_varint(data: &[u8]) -> Result<Option<(i32, usize)>, NetError> {
    let mut value: u32 = 0;
    for i in 0..5 {
        let Some(&b) = data.get(i) else {
            return Ok(None);
        };
        value |= ((b & 0x7F) as u32) << (7 * i);
        if b & 0x80 == 0 {
            return Ok(Some((value as i32, i + 1)));
        }
    }
    Err(NetError::Frame("VarInt is longer than 5 bytes".into()))
}

fn put_varint(out: &mut Vec<u8>, value: i32) {
    let mut v = value as u32;
    loop {
        if v & !0x7F == 0 {
            out.push(v as u8);
            return;
        }
        out.push(((v & 0x7F) | 0x80) as u8);
        v >>= 7;
    }
}

/// Encodes one packet (id + body) into a wire frame. Exposed for tests.
pub fn encode_frame(packet: &[u8], threshold: i32) -> Result<Vec<u8>, NetError> {
    if packet.is_empty() {
        return Err(NetError::Frame("empty packet".into()));
    }
    if packet.len() > MAX_PACKET_SIZE {
        return Err(NetError::TooLarge(packet.len()));
    }
    let mut inner = Vec::with_capacity(packet.len() + 8);
    if threshold >= 0 {
        if packet.len() >= threshold as usize {
            let compressed = compress(packet, 6)?;
            put_varint(&mut inner, packet.len() as i32);
            inner.extend_from_slice(&compressed);
        } else {
            put_varint(&mut inner, 0);
            inner.extend_from_slice(packet);
        }
    } else {
        inner.extend_from_slice(packet);
    }
    if inner.len() > MAX_FRAME_SIZE {
        return Err(NetError::TooLarge(inner.len()));
    }
    let mut frame = Vec::with_capacity(inner.len() + 5);
    put_varint(&mut frame, inner.len() as i32);
    frame.extend_from_slice(&inner);
    Ok(frame)
}

/// Tries to decode one frame from `buf`. Returns the packet and the number of
/// consumed bytes, or `None` when more data is needed.
pub fn decode_frame(buf: &[u8], threshold: i32) -> Result<Option<(Vec<u8>, usize)>, NetError> {
    let Some((length, prefix)) = peek_varint(buf)? else {
        return Ok(None);
    };
    if length <= 0 || length as usize > MAX_FRAME_SIZE {
        return Err(NetError::TooLarge(length.max(0) as usize));
    }
    let total = prefix + length as usize;
    if buf.len() < total {
        return Ok(None);
    }
    let body = &buf[prefix..total];
    let packet = if threshold >= 0 {
        let Some((data_length, p)) = peek_varint(body)? else {
            return Err(NetError::Frame("truncated compressed packet".into()));
        };
        if data_length == 0 {
            body[p..].to_vec()
        } else {
            if data_length < 0 || data_length as usize > MAX_PACKET_SIZE {
                return Err(NetError::TooLarge(data_length.max(0) as usize));
            }
            if data_length < threshold {
                return Err(NetError::Frame("compressed packet below threshold".into()));
            }
            let out = decompress(&body[p..], data_length as usize)?;
            if out.len() != data_length as usize {
                return Err(NetError::Frame("decompressed length mismatch".into()));
            }
            out
        }
    } else {
        body.to_vec()
    };
    if packet.is_empty() {
        return Err(NetError::Frame("empty packet".into()));
    }
    Ok(Some((packet, total)))
}

/// A connection used during handshake, status, login and configuration, where
/// the server reads and writes one packet at a time.
pub struct RawConn {
    stream: TcpStream,
    buf: BytesMut,
    read_cipher: Option<StreamCipher>,
    write_cipher: Option<StreamCipher>,
    threshold: i32,
    pub bytes_in: u64,
    pub bytes_out: u64,
}

impl RawConn {
    pub fn new(stream: TcpStream) -> io::Result<Self> {
        stream.set_nodelay(true)?;
        Ok(RawConn {
            stream,
            buf: BytesMut::with_capacity(8192),
            read_cipher: None,
            write_cipher: None,
            threshold: -1,
            bytes_in: 0,
            bytes_out: 0,
        })
    }

    pub fn threshold(&self) -> i32 {
        self.threshold
    }

    /// Enables AES-128/CFB8 encryption in both directions. Must be called at
    /// the exact point where the client switches to encryption.
    pub fn enable_encryption(&mut self, secret: &[u8; 16]) -> Result<(), CryptoError> {
        self.read_cipher = Some(StreamCipher::new_direction(secret, false)?);
        self.write_cipher = Some(StreamCipher::new_direction(secret, true)?);
        Ok(())
    }

    /// Enables zlib compression for packets at or above `threshold`. A negative
    /// threshold is invalid here (compression can only be enabled, not disabled).
    pub fn enable_compression(&mut self, threshold: i32) -> Result<(), NetError> {
        if threshold < 0 {
            return Err(NetError::Frame("negative compression threshold".into()));
        }
        self.threshold = threshold;
        Ok(())
    }

    async fn fill(&mut self) -> Result<usize, NetError> {
        let mut tmp = [0u8; 8192];
        let n = self.stream.read(&mut tmp).await?;
        if n == 0 {
            return Ok(0);
        }
        if let Some(cipher) = self.read_cipher.as_mut() {
            cipher.apply(&mut tmp[..n]);
        }
        self.buf.extend_from_slice(&tmp[..n]);
        self.bytes_in += n as u64;
        Ok(n)
    }

    /// Reads the next packet (id + body). Servers should wrap this in a
    /// timeout during handshake and configuration states.
    pub async fn read_packet(&mut self) -> Result<Vec<u8>, NetError> {
        loop {
            if let Some((packet, consumed)) = decode_frame(&self.buf, self.threshold)? {
                self.buf.advance(consumed);
                return Ok(packet);
            }
            if self.fill().await? == 0 {
                return Err(NetError::Closed);
            }
        }
    }

    pub async fn write_packet(&mut self, packet: &[u8]) -> Result<(), NetError> {
        let mut frame = encode_frame(packet, self.threshold)?;
        if let Some(cipher) = self.write_cipher.as_mut() {
            cipher.apply(&mut frame);
        }
        self.stream.write_all(&frame).await?;
        self.stream.flush().await?;
        self.bytes_out += frame.len() as u64;
        Ok(())
    }

    /// Flushes and closes the write side.
    pub async fn shutdown(&mut self) {
        let _ = self.stream.shutdown().await;
    }

    /// Splits the connection for the play state: a reader task and a writer
    /// task each own one half as well as the cipher and compression state.
    pub fn into_split(self) -> (PacketReader, PacketWriter) {
        let (read_half, write_half) = self.stream.into_split();
        (
            PacketReader {
                half: read_half,
                buf: self.buf,
                cipher: self.read_cipher,
                threshold: self.threshold,
                bytes_in: self.bytes_in,
            },
            PacketWriter {
                half: write_half,
                cipher: self.write_cipher,
                threshold: self.threshold,
                bytes_out: self.bytes_out,
            },
        )
    }
}

/// Read half of an established play connection.
pub struct PacketReader {
    half: OwnedReadHalf,
    buf: BytesMut,
    cipher: Option<StreamCipher>,
    threshold: i32,
    pub bytes_in: u64,
}

impl PacketReader {
    pub async fn read_packet(&mut self) -> Result<Vec<u8>, NetError> {
        loop {
            if let Some((packet, consumed)) = decode_frame(&self.buf, self.threshold)? {
                self.buf.advance(consumed);
                return Ok(packet);
            }
            let mut tmp = [0u8; 8192];
            let n = self.half.read(&mut tmp).await?;
            if n == 0 {
                return Err(NetError::Closed);
            }
            if let Some(cipher) = self.cipher.as_mut() {
                cipher.apply(&mut tmp[..n]);
            }
            self.buf.extend_from_slice(&tmp[..n]);
            self.bytes_in += n as u64;
        }
    }
}

/// Write half of an established play connection.
pub struct PacketWriter {
    half: OwnedWriteHalf,
    cipher: Option<StreamCipher>,
    threshold: i32,
    pub bytes_out: u64,
}

impl PacketWriter {
    pub async fn write_packet(&mut self, packet: &[u8]) -> Result<(), NetError> {
        let mut frame = encode_frame(packet, self.threshold)?;
        if let Some(cipher) = self.cipher.as_mut() {
            cipher.apply(&mut frame);
        }
        self.half.write_all(&frame).await?;
        self.half.flush().await?;
        self.bytes_out += frame.len() as u64;
        Ok(())
    }

    pub async fn shutdown(&mut self) {
        let _ = self.half.shutdown().await;
    }
}

/// Builds the response of a legacy (pre-1.7 / 0xFE) server list ping.
pub fn legacy_ping_response(protocol: i32, version: &str, motd: &str, online: usize, max: usize) -> Vec<u8> {
    let text = format!(
        "\u{00a7}1\u{0000}{}\u{0000}{}\u{0000}{}\u{0000}{}\u{0000}{}",
        protocol, version, motd, online, max
    );
    let units: Vec<u16> = text.encode_utf16().collect();
    let mut out = Vec::with_capacity(3 + units.len() * 2);
    out.push(0xFF);
    out.extend_from_slice(&((units.len() * 2) as u16).to_be_bytes());
    for unit in units {
        out.extend_from_slice(&unit.to_be_bytes());
    }
    out
}

/// Answers a legacy ping: consumes the request byte(s), then writes `response`.
pub async fn answer_legacy_ping(stream: &mut TcpStream, response: &[u8]) -> io::Result<()> {
    let mut buf = [0u8; 64];
    let _ = tokio::time::timeout(Duration::from_millis(250), stream.read(&mut buf)).await;
    stream.write_all(response).await?;
    stream.flush().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uncompressed_frame_roundtrip() {
        let packet = vec![0x42, 1, 2, 3, 4, 5];
        let frame = encode_frame(&packet, -1).unwrap();
        assert_eq!(frame[0], packet.len() as u8);
        let (decoded, used) = decode_frame(&frame, -1).unwrap().unwrap();
        assert_eq!(decoded, packet);
        assert_eq!(used, frame.len());
        // Partial frame needs more data.
        assert!(decode_frame(&frame[..frame.len() - 1], -1).unwrap().is_none());
    }

    #[test]
    fn compressed_frame_threshold_behaviour() {
        let small = vec![0x42, 1, 2];
        let frame = encode_frame(&small, 256).unwrap();
        // Below threshold: data length 0 and raw packet.
        let (decoded, _) = decode_frame(&frame, 256).unwrap().unwrap();
        assert_eq!(decoded, small);
        assert_eq!(&frame[1..3], &[0x00, 0x42]);

        let large = vec![0x11; 1000];
        let frame = encode_frame(&large, 256).unwrap();
        assert!(frame.len() < 200);
        let (decoded, _) = decode_frame(&frame, 256).unwrap().unwrap();
        assert_eq!(decoded, large);

        // A compressed packet that claims to be below the threshold is invalid.
        let mut bad = vec![0x05, 0x08, 0x00, 0x00];
        bad.extend_from_slice(&[0; 4]);
        assert!(decode_frame(&bad, 256).is_err());
    }

    #[test]
    fn packet_size_limit() {
        let huge = vec![0u8; MAX_PACKET_SIZE + 1];
        assert!(matches!(encode_frame(&huge, -1), Err(NetError::TooLarge(_))));
        let frame = [0xFF, 0xFF, 0xFF, 0xFF, 0x07];
        assert!(decode_frame(&frame, -1).is_err());
    }

    #[test]
    fn legacy_ping_utf16_format() {
        let response = legacy_ping_response(777, "26.3", "Aether", 3, 20);
        assert_eq!(response[0], 0xFF);
        let len = u16::from_be_bytes([response[1], response[2]]) as usize;
        assert_eq!(len, response.len() - 3);
        let units: Vec<u16> = response[3..]
            .chunks(2)
            .map(|c| u16::from_be_bytes([c[0], c[1]]))
            .collect();
        let text = String::from_utf16(&units).unwrap();
        assert_eq!(text, "\u{00a7}1\u{0000}777\u{0000}26.3\u{0000}Aether\u{0000}3\u{0000}20");
    }
}
