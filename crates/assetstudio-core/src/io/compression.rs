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
            let max_len = uncompressed_size as u64;
            #[cfg(not(target_arch = "wasm32"))]
            {
                let out = zstd::bulk::decompress(compressed, uncompressed_size)
                    .or_else(|_| {
                        let decoder = zstd::stream::read::Decoder::new(Cursor::new(compressed))?;
                        let mut buf = Vec::with_capacity(uncompressed_size.min(16 * 1024 * 1024));
                        decoder.take(max_len.saturating_add(1)).read_to_end(&mut buf)?;
                        if (buf.len() as u64) > max_len {
                            return Err(std::io::Error::new(
                                std::io::ErrorKind::InvalidData,
                                format!("Zstd decompressed stream exceeded declared limit ({max_len} bytes)"),
                            ));
                        }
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
                let decoder = ruzstd::decoding::StreamingDecoder::new(Cursor::new(compressed))
                    .map_err(|e| AssetStudioError::Decompression {
                        algorithm: "Zstd",
                        message: e.to_string(),
                    })?;
                let mut out = Vec::with_capacity(uncompressed_size.min(16 * 1024 * 1024));
                decoder
                    .take(max_len.saturating_add(1))
                    .read_to_end(&mut out)
                    .map_err(|e| AssetStudioError::Decompression {
                        algorithm: "Zstd",
                        message: e.to_string(),
                    })?;
                if (out.len() as u64) > max_len {
                    return Err(AssetStudioError::Decompression {
                        algorithm: "Zstd",
                        message: format!(
                            "Zstd decompressed stream exceeded declared limit ({max_len} bytes)"
                        ),
                    });
                }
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

/// Default upper bound for unbounded stream decompression (GZip / Brotli / legacy UnityWeb LZMA).
#[cfg(not(target_arch = "wasm32"))]
pub const DEFAULT_MAX_DECOMPRESSED_BYTES: u64 = 2 * 1024 * 1024 * 1024; // 2 GiB
#[cfg(target_arch = "wasm32")]
pub const DEFAULT_MAX_DECOMPRESSED_BYTES: u64 = 512 * 1024 * 1024; // 512 MiB

fn read_to_end_limited<R: Read>(
    reader: R,
    max_bytes: u64,
    algorithm: &'static str,
) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    let limit = max_bytes.saturating_add(1);
    reader
        .take(limit)
        .read_to_end(&mut out)
        .map_err(|e| AssetStudioError::Decompression {
            algorithm,
            message: e.to_string(),
        })?;
    if (out.len() as u64) > max_bytes {
        return Err(AssetStudioError::Decompression {
            algorithm,
            message: format!("decompressed stream exceeds configured limit of {max_bytes} bytes"),
        });
    }
    Ok(out)
}

/// Decompresses a legacy UnityWeb standalone LZMA stream (`[5B props][8B LE size][LZMA stream]`).
pub fn decompress_lzma_web(compressed: &[u8]) -> Result<Vec<u8>> {
    decompress_lzma_web_limited(compressed, DEFAULT_MAX_DECOMPRESSED_BYTES)
}

pub fn decompress_lzma_web_limited(compressed: &[u8], max_bytes: u64) -> Result<Vec<u8>> {
    if compressed.len() >= 13 {
        let declared_size = u64::from_le_bytes(compressed[5..13].try_into().unwrap());
        if declared_size != u64::MAX && declared_size > max_bytes {
            return Err(AssetStudioError::Decompression {
                algorithm: "LZMA (UnityWeb)",
                message: format!(
                    "declared decompressed size {declared_size} exceeds configured limit of {max_bytes} bytes"
                ),
            });
        }
    }
    struct LimitedWriter {
        buf: Vec<u8>,
        max_bytes: u64,
    }
    impl std::io::Write for LimitedWriter {
        fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
            let next = (self.buf.len() as u64).saturating_add(data.len() as u64);
            if next > self.max_bytes {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    format!(
                        "decompressed stream exceeds configured limit of {} bytes",
                        self.max_bytes
                    ),
                ));
            }
            self.buf.extend_from_slice(data);
            Ok(data.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut input = Cursor::new(compressed);
    let mut out = LimitedWriter {
        buf: Vec::new(),
        max_bytes,
    };
    lzma_rs::lzma_decompress(&mut input, &mut out).map_err(|e| AssetStudioError::Decompression {
        algorithm: "LZMA (UnityWeb)",
        message: e.to_string(),
    })?;
    Ok(out.buf)
}

pub fn decompress_gzip(compressed: &[u8]) -> Result<Vec<u8>> {
    decompress_gzip_limited(compressed, DEFAULT_MAX_DECOMPRESSED_BYTES)
}

pub fn decompress_gzip_limited(compressed: &[u8], max_bytes: u64) -> Result<Vec<u8>> {
    let decoder = flate2::read::GzDecoder::new(Cursor::new(compressed));
    read_to_end_limited(decoder, max_bytes, "GZip")
}

pub fn decompress_brotli(compressed: &[u8]) -> Result<Vec<u8>> {
    decompress_brotli_limited(compressed, DEFAULT_MAX_DECOMPRESSED_BYTES)
}

pub fn decompress_brotli_limited(compressed: &[u8], max_bytes: u64) -> Result<Vec<u8>> {
    let decoder = brotli::Decompressor::new(Cursor::new(compressed), 4096);
    read_to_end_limited(decoder, max_bytes, "Brotli")
}
