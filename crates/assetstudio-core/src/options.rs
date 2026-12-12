use crate::error::{AssetStudioError, Result};
use crate::io::CompressionType;
use crate::unity_version::UnityVersion;
use base64::Engine;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TuanjieMeshParsingMode {
    Auto = 0,
    Tuanjie = 1,
    Unity = 2,
}

impl Default for TuanjieMeshParsingMode {
    fn default() -> Self {
        Self::Auto
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CustomBundleOptions {
    pub custom_block_compression: CompressionType,
    pub custom_block_info_compression: CompressionType,
}

impl Default for CustomBundleOptions {
    fn default() -> Self {
        Self {
            custom_block_compression: CompressionType::Auto,
            custom_block_info_compression: CompressionType::Auto,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CustomMeshOptions {
    pub tuanjie_mesh_parsing_mode: TuanjieMeshParsingMode,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GameSpecificOptions {
    pub custom_unity_version: Option<UnityVersion>,
    pub bundles: CustomBundleOptions,
    pub meshes: CustomMeshOptions,
}

impl GameSpecificOptions {
    const ASMO_MAGIC: &'static [u8; 4] = b"ASMO";
    const ASMO_VERSION: i16 = 1;

    /// Loads AssetStudioMod `.asmo` game options file (16B BE header + CRC32 + Base64 UTF-8 JSON).
    pub fn load_asmo(path: impl AsRef<Path>) -> Result<Self> {
        let raw = std::fs::read(path.as_ref())?;
        Self::load_asmo_bytes(&raw)
    }

    /// Loads AssetStudioMod `.asmo` game options directly from raw bytes (works in WASM/in-memory).
    pub fn load_asmo_bytes(raw: &[u8]) -> Result<Self> {
        if raw.len() < 16 || &raw[0..4] != Self::ASMO_MAGIC {
            return Err(AssetStudioError::InvalidData(
                "invalid .asmo file signature".into(),
            ));
        }
        let version = i16::from_be_bytes([raw[4], raw[5]]);
        if version != Self::ASMO_VERSION {
            return Err(AssetStudioError::Unsupported(format!(
                "unsupported .asmo version {version}"
            )));
        }
        let reserved = i16::from_be_bytes([raw[6], raw[7]]);
        if reserved != 0 {
            return Err(AssetStudioError::Unsupported(format!(
                "non-GameSpecificOptions .asmo reserved tag {reserved}"
            )));
        }
        let expected_crc = u32::from_be_bytes([raw[8], raw[9], raw[10], raw[11]]);
        let data_size = i32::from_be_bytes([raw[12], raw[13], raw[14], raw[15]]);
        if data_size <= 0 || 16 + (data_size as usize) > raw.len() {
            return Err(AssetStudioError::InvalidData(
                "invalid .asmo data size".into(),
            ));
        }
        let b64_slice = &raw[16..16 + data_size as usize];
        let json_bytes = base64::engine::general_purpose::STANDARD
            .decode(b64_slice)
            .map_err(|e| AssetStudioError::InvalidData(format!("invalid .asmo base64: {e}")))?;
        let actual_crc = crc32fast::hash(&json_bytes);
        if actual_crc != expected_crc {
            return Err(AssetStudioError::InvalidData(format!(
                ".asmo CRC32 mismatch: expected {expected_crc:#010X}, got {actual_crc:#010X}"
            )));
        }
        // Accept both our snake_case format and AssetStudioMod PascalCase JSON
        let val: serde_json::Value = serde_json::from_slice(&json_bytes)?;
        if let Ok(parsed) = serde_json::from_value::<Self>(val.clone()) {
            return Ok(parsed);
        }
        let mut opts = Self::default();
        if let Some(v) = val
            .get("CustomUnityVersion")
            .and_then(|x| x.get("FullVersion").or(Some(x)))
            .and_then(|x| x.as_str())
        {
            opts.custom_unity_version = UnityVersion::try_parse(v);
        }
        if let Some(bundles) = val.get("Bundles") {
            if let Some(c) = bundles.get("CustomBlockCompression").and_then(|x| x.as_i64()) {
                opts.bundles.custom_block_compression = match c {
                    0 => CompressionType::None,
                    1 => CompressionType::Lzma,
                    2 => CompressionType::Lz4,
                    3 => CompressionType::Lz4HC,
                    5 => CompressionType::Zstd,
                    6 => CompressionType::Oodle,
                    _ => CompressionType::Auto,
                };
            }
            if let Some(c) = bundles
                .get("CustomBlockInfoCompression")
                .and_then(|x| x.as_i64())
            {
                opts.bundles.custom_block_info_compression = match c {
                    0 => CompressionType::None,
                    1 => CompressionType::Lzma,
                    2 => CompressionType::Lz4,
                    3 => CompressionType::Lz4HC,
                    5 => CompressionType::Zstd,
                    6 => CompressionType::Oodle,
                    _ => CompressionType::Auto,
                };
            }
        }
        if let Some(m) = val
            .get("Meshes")
            .and_then(|x| x.get("TuanjieMeshParsingMode"))
            .and_then(|x| x.as_i64())
        {
            opts.meshes.tuanjie_mesh_parsing_mode = match m {
                1 => TuanjieMeshParsingMode::Tuanjie,
                2 => TuanjieMeshParsingMode::Unity,
                _ => TuanjieMeshParsingMode::Auto,
            };
        }
        Ok(opts)
    }

    pub fn to_asmo_bytes(&self) -> Result<Vec<u8>> {
        let json_bytes = serde_json::to_vec(self)?;
        let crc = crc32fast::hash(&json_bytes);
        let b64 = base64::engine::general_purpose::STANDARD.encode(&json_bytes);
        let b64_bytes = b64.as_bytes();
        let mut out = Vec::with_capacity(16 + b64_bytes.len());
        out.extend_from_slice(Self::ASMO_MAGIC);
        out.extend_from_slice(&Self::ASMO_VERSION.to_be_bytes());
        out.extend_from_slice(&0i16.to_be_bytes());
        out.extend_from_slice(&crc.to_be_bytes());
        out.extend_from_slice(&(b64_bytes.len() as i32).to_be_bytes());
        out.extend_from_slice(b64_bytes);
        Ok(out)
    }

    pub fn save_asmo(&self, path: impl AsRef<Path>) -> Result<()> {
        let out = self.to_asmo_bytes()?;
        std::fs::write(path, out)?;
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AssetsManagerOptions {
    pub game_specific: GameSpecificOptions,
    pub parse_by_typetree: bool,
    pub mesh_pre_processing: bool,
    pub decompress_to_disk: bool,
    pub custom_cache_path: Option<PathBuf>,
}

impl Default for AssetsManagerOptions {
    fn default() -> Self {
        Self {
            game_specific: GameSpecificOptions::default(),
            parse_by_typetree: true,
            mesh_pre_processing: false,
            decompress_to_disk: false,
            custom_cache_path: None,
        }
    }
}
