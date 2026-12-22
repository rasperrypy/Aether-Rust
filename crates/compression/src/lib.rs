//! Zlib compression helpers with decompression bomb protection.

use std::io::{Read, Write};

use flate2::read::ZlibDecoder;
use flate2::write::ZlibEncoder;
use flate2::Compression;

#[derive(Debug, thiserror::Error)]
pub enum CompressionError {
    #[error("zlib compression failed: {0}")]
    Compress(std::io::Error),
    #[error("zlib decompression failed: {0}")]
    Decompress(std::io::Error),
    #[error("decompressed data exceeds the limit of {limit} bytes")]
    TooLarge { limit: usize },
    #[error("compressed data exceeds the limit of {limit} bytes")]
    CompressedTooLarge { limit: usize },
}

/// Compresses `data` with the zlib format (RFC 1950), as used by the Minecraft
/// protocol and by Anvil region files (compression type 2).
pub fn compress(data: &[u8], level: u32) -> Result<Vec<u8>, CompressionError> {
    let mut encoder = ZlibEncoder::new(Vec::with_capacity(data.len() / 2 + 64), Compression::new(level.min(9)));
    encoder.write_all(data).map_err(CompressionError::Compress)?;
    encoder.finish().map_err(CompressionError::Compress)
}

/// Decompresses zlib data, refusing to allocate more than `max_size` bytes.
pub fn decompress(data: &[u8], max_size: usize) -> Result<Vec<u8>, CompressionError> {
    let decoder = ZlibDecoder::new(data);
    let mut out = Vec::with_capacity(data.len().min(64 * 1024));
    let mut limited = decoder.take(max_size as u64 + 1);
    limited.read_to_end(&mut out).map_err(CompressionError::Decompress)?;
    if out.len() > max_size {
        return Err(CompressionError::TooLarge { limit: max_size });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        let data = b"hello aether hello aether hello aether".repeat(100);
        let packed = compress(&data, 6).unwrap();
        assert!(packed.len() < data.len());
        assert_eq!(decompress(&packed, 1 << 20).unwrap(), data);
    }

    #[test]
    fn rejects_bomb() {
        let packed = compress(&vec![0u8; 1 << 20], 9).unwrap();
        assert!(matches!(decompress(&packed, 1024), Err(CompressionError::TooLarge { .. })));
    }

    #[test]
    fn rejects_garbage() {
        assert!(decompress(b"not zlib at all", 1024).is_err());
    }
}
