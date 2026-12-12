use crate::error::{AssetStudioError, Result};
use serde::{Deserialize, Serialize};
use std::io::{Cursor, Read};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(i32)]
pub enum CompressionType {
    Auto = -1,
    None = 0,
    Lzma = 1,
    Lz4 = 2,
    Lz4HC = 3,
    Lzham = 4,
    Zstd = 5,
    Oodle = 6,
}

impl CompressionType {
    pub fn from_u32(v: u32) -> Result<Self> {
        match v {
            0 => Ok(Self::None),
            1 => Ok(Self::Lzma),
            2 => Ok(Self::Lz4),
            3 => Ok(Self::Lz4HC),
            4 => Ok(Self::Lzham),
            5 => Ok(Self::Zstd),
            6 => Ok(Self::Oodle),
            other => Err(AssetStudioError::Unsupported(format!(
                "unsupported compression type {other}"
            ))),
        }
    }
}

/// Decompresses a UnityFS block of known `uncompressed_size`.
pub fn decompress_block(
    compression: CompressionType,
    compressed: &[u8],
    uncompressed_size: usize,
) -> Result<Vec<u8>> {
    match compression {
        CompressionType::None | CompressionType::Auto => {
            if compressed.len() < uncompressed_size {
                return Err(AssetStudioError::Decompression {
                    algorithm: "None",
                    message: format!(
                        "input len {} < expected {uncompressed_size}",
                        compressed.len()
                    ),
                });
            }
            Ok(compressed[..uncompressed_size].to_vec())
        }
        CompressionType::Lzma => {
            // UnityFS LZMA: 5-byte properties + raw LZMA stream (no 8-byte unpacked size header)
            if compressed.len() < 5 {
                return Err(AssetStudioError::Decompression {
                    algorithm: "LZMA",
                    message: "LZMA block shorter than 5-byte properties header".into(),
                });
            }
            // Prepend 8-byte LE unpacked size so lzma_rs::lzma_decompress works cleanly.
            let mut framed = Vec::with_capacity(compressed.len() + 8);
            framed.extend_from_slice(&compressed[..5]);
            framed.extend_from_slice(&(uncompressed_size as u64).to_le_bytes());
            framed.extend_from_slice(&compressed[5..]);

            let mut input = Cursor::new(&framed);
            let mut out = Vec::with_capacity(uncompressed_size);
            lzma_rs::lzma_decompress(&mut input, &mut out).map_err(|e| {
                AssetStudioError::Decompression {
                    algorithm: "LZMA",
                    message: e.to_string(),
                }
            })?;
            Ok(out)
        }
        CompressionType::Lz4 | CompressionType::Lz4HC => {
            lz4_flex::block::decompress(compressed, uncompressed_size).map_err(|e| {
                AssetStudioError::Decompression {
                    algorithm: "LZ4",
                    message: e.to_string(),
                }
            })
        }
        CompressionType::Zstd => {
            #[cfg(not(target_arch = "wasm32"))]
            {
                let out = zstd::bulk::decompress(compressed, uncompressed_size)
                    .or_else(|_| {
                        let mut decoder = zstd::stream::read::Decoder::new(Cursor::new(compressed))?;
                        let mut buf = Vec::with_capacity(uncompressed_size);
                        decoder.read_to_end(&mut buf)?;
                        Ok::<Vec<u8>, std::io::Error>(buf)
                    })
                    .map_err(|e| AssetStudioError::Decompression {
                        algorithm: "Zstd",
                        message: e.to_string(),
                    })?;
                Ok(out)
            }
            #[cfg(target_arch = "wasm32")]
            {
                let mut decoder = ruzstd::decoding::StreamingDecoder::new(Cursor::new(compressed))
                    .map_err(|e| AssetStudioError::Decompression {
                        algorithm: "Zstd",
                        message: e.to_string(),
                    })?;
                let mut out = Vec::with_capacity(uncompressed_size);
                decoder.read_to_end(&mut out).map_err(|e| {
                    AssetStudioError::Decompression {
                        algorithm: "Zstd",
                        message: e.to_string(),
                    }
                })?;
                Ok(out)
            }
        }
        CompressionType::Oodle => {
            let mut extractor = oozextract::Extractor::new();
            let mut out = vec![0u8; uncompressed_size];
            extractor
                .read_from_slice(compressed, &mut out)
                .map_err(|e| AssetStudioError::Decompression {
                    algorithm: "Oodle",
                    message: format!("{e:?}"),
                })?;
            Ok(out)
        }
        CompressionType::Lzham => Err(AssetStudioError::Unsupported(
            "LZHAM compression is not supported".into(),
        )),
    }
}

/// Decompresses a legacy UnityWeb standalone LZMA stream (`[5B props][8B LE size][LZMA stream]`).
pub fn decompress_lzma_web(compressed: &[u8]) -> Result<Vec<u8>> {
    let mut input = Cursor::new(compressed);
    let mut out = Vec::new();
    lzma_rs::lzma_decompress(&mut input, &mut out).map_err(|e| AssetStudioError::Decompression {
        algorithm: "LZMA (UnityWeb)",
        message: e.to_string(),
    })?;
    Ok(out)
}

pub fn decompress_gzip(compressed: &[u8]) -> Result<Vec<u8>> {
    let mut decoder = flate2::read::GzDecoder::new(Cursor::new(compressed));
    let mut out = Vec::new();
    decoder
        .read_to_end(&mut out)
        .map_err(|e| AssetStudioError::Decompression {
            algorithm: "GZip",
            message: e.to_string(),
        })?;
    Ok(out)
}

pub fn decompress_brotli(compressed: &[u8]) -> Result<Vec<u8>> {
    let mut decoder = brotli::Decompressor::new(Cursor::new(compressed), 4096);
    let mut out = Vec::new();
    decoder
        .read_to_end(&mut out)
        .map_err(|e| AssetStudioError::Decompression {
            algorithm: "Brotli",
            message: e.to_string(),
        })?;
    Ok(out)
}
