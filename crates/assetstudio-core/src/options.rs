use crate::error::{AssetStudioError, Result};
use crate::io::{CompressionType, DEFAULT_MAX_DECOMPRESSED_BYTES};
use crate::unity_version::UnityVersion;
use base64::Engine;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const DEFAULT_MAX_ARCHIVE_DEPTH: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[repr(i32)]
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

/// Disk-format representation matching AssetStudioMod's `GameSpecificOptions` JSON schema
/// (`System.Text.Json` PascalCase properties + integer enum discriminants).
///
/// Note on Mod compatibility: AssetStudioMod's `UnityVersion` uses
/// `[JsonConstructor] UnityVersion(int major = 0, int minor = 0, int patch = 0)`,
/// which restores `Major`/`Minor`/`Patch` and defaults nonzero builds to `f1`.
/// We also emit `Build`, `BuildType`, and `FullVersion` so Rust round-trips preserve
/// exact suffixes (e.g., `t8`, `b2`) while Mod deserializes `Major`/`Minor`/`Patch`.
#[derive(Debug, Serialize)]
#[serde(rename_all = "PascalCase")]
struct AsmoDiskOptions<'a> {
    bundles: AsmoBundleOptions,
    meshes: AsmoMeshOptions,
    custom_unity_version: Option<AsmoUnityVersion<'a>>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "PascalCase")]
struct AsmoBundleOptions {
    custom_block_compression: i32,
    custom_block_info_compression: i32,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "PascalCase")]
struct AsmoMeshOptions {
    tuanjie_mesh_parsing_mode: i32,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "PascalCase")]
struct AsmoUnityVersion<'a> {
    major: i32,
    minor: i32,
    patch: i32,
    build: i32,
    build_type: Option<&'a str>,
    full_version: &'a str,
    is_stripped: bool,
    is_alpha: bool,
    is_beta: bool,
    is_patch: bool,
    is_tuanjie: bool,
}

fn parse_asmo_compression(val: &serde_json::Value) -> Option<CompressionType> {
    if let Some(code) = val.as_i64() {
        return match code {
            -1 => Some(CompressionType::Auto),
            0 => Some(CompressionType::None),
            1 => Some(CompressionType::Lzma),
            2 => Some(CompressionType::Lz4),
            3 => Some(CompressionType::Lz4HC),
            4 => Some(CompressionType::Lzham),
            5 => Some(CompressionType::Zstd),
            6 => Some(CompressionType::Oodle),
            _ => None,
        };
    }
    if let Some(name) = val.as_str() {
        return match name.to_ascii_lowercase().as_str() {
            "auto" => Some(CompressionType::Auto),
            "none" => Some(CompressionType::None),
            "lzma" => Some(CompressionType::Lzma),
            "lz4" => Some(CompressionType::Lz4),
            "lz4hc" => Some(CompressionType::Lz4HC),
            "lzham" => Some(CompressionType::Lzham),
            "zstd" => Some(CompressionType::Zstd),
            "oodle" => Some(CompressionType::Oodle),
            _ => None,
        };
    }
    None
}

fn parse_asmo_mesh_mode(val: &serde_json::Value) -> Option<TuanjieMeshParsingMode> {
    if let Some(code) = val.as_i64() {
        return match code {
            0 => Some(TuanjieMeshParsingMode::Auto),
            1 => Some(TuanjieMeshParsingMode::Tuanjie),
            2 => Some(TuanjieMeshParsingMode::Unity),
            _ => None,
        };
    }
    if let Some(name) = val.as_str() {
        return match name.to_ascii_lowercase().as_str() {
            "auto" => Some(TuanjieMeshParsingMode::Auto),
            "tuanjie" => Some(TuanjieMeshParsingMode::Tuanjie),
            "unity" => Some(TuanjieMeshParsingMode::Unity),
            _ => None,
        };
    }
    None
}

fn parse_asmo_unity_version(val: &serde_json::Value) -> Result<Option<UnityVersion>> {
    if val.is_null() {
        return Ok(None);
    }
    if let Some(s) = val.as_str() {
        let trimmed = s.trim();
        if trimmed.is_empty() {
            return Ok(None);
        }
        let parsed = UnityVersion::parse(trimmed)?;
        return Ok(if parsed.is_stripped() { None } else { Some(parsed) });
    }
    if let Some(obj) = val.as_object() {
        if let Some(full) = obj
            .get("FullVersion")
            .or_else(|| obj.get("full_version"))
            .and_then(|x| x.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if let Ok(parsed) = UnityVersion::parse(full) {
                return Ok(if parsed.is_stripped() { None } else { Some(parsed) });
            }
        }
        let major = obj
            .get("Major")
            .or_else(|| obj.get("major"))
            .and_then(|x| x.as_i64());
        let minor = obj
            .get("Minor")
            .or_else(|| obj.get("minor"))
            .and_then(|x| x.as_i64());
        let patch = obj
            .get("Patch")
            .or_else(|| obj.get("patch"))
            .and_then(|x| x.as_i64());
        if let (Some(ma), Some(mi), Some(pa)) = (major, minor, patch) {
            if ma == 0 && mi == 0 && pa == 0 {
                return Ok(None);
            }
            let build = obj
                .get("Build")
                .or_else(|| obj.get("build"))
                .and_then(|x| x.as_i64())
                .unwrap_or(1);
            let build_type = obj
                .get("BuildType")
                .or_else(|| obj.get("build_type"))
                .and_then(|x| x.as_str())
                .filter(|s| !s.is_empty())
                .unwrap_or("f");
            let synthesized = format!("{ma}.{mi}.{pa}{build_type}{build}");
            return UnityVersion::parse(&synthesized).map(Some);
        }
    }
    Err(AssetStudioError::InvalidData(
        "unrecognized CustomUnityVersion format in .asmo file".into(),
    ))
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
    /// Accepts both AssetStudioMod PascalCase JSON (with or without `$id`) and legacy Rust snake_case JSON.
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
        let val: serde_json::Value = serde_json::from_slice(&json_bytes)?;
        let Some(root) = val.as_object() else {
            return Err(AssetStudioError::InvalidData(
                ".asmo payload must be a JSON object".into(),
            ));
        };

        // 1. Legacy Rust full struct snake_case format (when serialized directly from serde derive)
        if root.contains_key("custom_unity_version")
            || root.contains_key("bundles")
            || root.contains_key("meshes")
        {
            if let Ok(parsed) = serde_json::from_value::<Self>(val.clone()) {
                return Ok(parsed);
            }
        }

        // 2. AssetStudioMod PascalCase JSON format (tolerates ReferenceHandler.Preserve `$id`)
        //    and partial legacy snake_case JSON payloads
        let mut opts = Self::default();
        let mut recognized_any = false;

        if let Some(uv_val) = root
            .get("CustomUnityVersion")
            .or_else(|| root.get("custom_unity_version"))
        {
            recognized_any = true;
            opts.custom_unity_version = parse_asmo_unity_version(uv_val)?;
        }

        if let Some(bundles) = root
            .get("Bundles")
            .or_else(|| root.get("bundles"))
            .and_then(|x| x.as_object())
        {
            recognized_any = true;
            if let Some(c_val) = bundles
                .get("CustomBlockCompression")
                .or_else(|| bundles.get("custom_block_compression"))
            {
                opts.bundles.custom_block_compression =
                    parse_asmo_compression(c_val).ok_or_else(|| {
                        AssetStudioError::InvalidData(format!(
                            "unrecognized Bundles.CustomBlockCompression value: {c_val}"
                        ))
                    })?;
            }
            if let Some(c_val) = bundles
                .get("CustomBlockInfoCompression")
                .or_else(|| bundles.get("custom_block_info_compression"))
            {
                opts.bundles.custom_block_info_compression =
                    parse_asmo_compression(c_val).ok_or_else(|| {
                        AssetStudioError::InvalidData(format!(
                            "unrecognized Bundles.CustomBlockInfoCompression value: {c_val}"
                        ))
                    })?;
            }
        }

        if let Some(meshes) = root
            .get("Meshes")
            .or_else(|| root.get("meshes"))
            .and_then(|x| x.as_object())
        {
            recognized_any = true;
            if let Some(m_val) = meshes
                .get("TuanjieMeshParsingMode")
                .or_else(|| meshes.get("tuanjie_mesh_parsing_mode"))
            {
                opts.meshes.tuanjie_mesh_parsing_mode =
                    parse_asmo_mesh_mode(m_val).ok_or_else(|| {
                        AssetStudioError::InvalidData(format!(
                            "unrecognized Meshes.TuanjieMeshParsingMode value: {m_val}"
                        ))
                    })?;
            }
        }

        if !recognized_any {
            return Err(AssetStudioError::InvalidData(
                ".asmo JSON contains no recognized GameSpecificOptions fields".into(),
            ));
        }

        Ok(opts)
    }

    pub fn to_asmo_bytes(&self) -> Result<Vec<u8>> {
        let disk = AsmoDiskOptions {
            bundles: AsmoBundleOptions {
                custom_block_compression: self.bundles.custom_block_compression as i32,
                custom_block_info_compression: self.bundles.custom_block_info_compression as i32,
            },
            meshes: AsmoMeshOptions {
                tuanjie_mesh_parsing_mode: self.meshes.tuanjie_mesh_parsing_mode as i32,
            },
            custom_unity_version: self
                .custom_unity_version
                .as_ref()
                .filter(|v| !v.is_stripped())
                .map(|v| AsmoUnityVersion {
                major: v.major,
                minor: v.minor,
                patch: v.patch,
                build: v.build,
                build_type: v.build_type.as_deref(),
                full_version: &v.full_version,
                is_stripped: v.is_stripped(),
                is_alpha: v.is_alpha(),
                is_beta: v.is_beta(),
                is_patch: v.is_patch(),
                is_tuanjie: v.is_tuanjie(),
            }),
        };
        let json_bytes = serde_json::to_vec(&disk)?;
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

fn default_max_archive_depth() -> usize {
    DEFAULT_MAX_ARCHIVE_DEPTH
}

fn default_max_decompressed_bytes() -> u64 {
    DEFAULT_MAX_DECOMPRESSED_BYTES
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AssetsManagerOptions {
    pub game_specific: GameSpecificOptions,
    pub parse_by_typetree: bool,
    pub mesh_pre_processing: bool,
    pub decompress_to_disk: bool,
    pub custom_cache_path: Option<PathBuf>,
    #[serde(default = "default_max_archive_depth")]
    pub max_archive_depth: usize,
    #[serde(default = "default_max_decompressed_bytes")]
    pub max_decompressed_bytes: u64,
}

impl Default for AssetsManagerOptions {
    fn default() -> Self {
        Self {
            game_specific: GameSpecificOptions::default(),
            parse_by_typetree: true,
            mesh_pre_processing: false,
            decompress_to_disk: false,
            custom_cache_path: None,
            max_archive_depth: DEFAULT_MAX_ARCHIVE_DEPTH,
            max_decompressed_bytes: DEFAULT_MAX_DECOMPRESSED_BYTES,
        }
    }
}
