use crate::class_id::ClassIDType;
use crate::error::{AssetStudioError, Result};
use crate::io::{ByteSource, EndianType};
use crate::unity_version::UnityVersion;
use parking_lot::RwLock;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Case-insensitive registry of in-memory and disk-backed auxiliary resource files (`.resS`, `.resource`, extracted typetrees).
#[derive(Debug, Default)]
pub struct ResourceRegistry {
    files: RwLock<HashMap<String, ByteSource>>,
}

impl ResourceRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert(&self, name: impl Into<String>, source: ByteSource) {
        let key = name.into().to_ascii_lowercase();
        self.files.write().entry(key).or_insert(source);
    }

    pub fn get(&self, name: &str) -> Option<ByteSource> {
        self.files.read().get(&name.to_ascii_lowercase()).cloned()
    }

    pub fn clear(&self) {
        self.files.write().clear();
    }

    pub fn len(&self) -> usize {
        self.files.read().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[derive(Debug, Clone)]
pub enum ResourceLocation {
    Inline {
        source: ByteSource,
        offset: u64,
        size: u64,
    },
    External {
        path: String,
        assets_dir: PathBuf,
        offset: u64,
        size: u64,
        class_id: ClassIDType,
        version: UnityVersion,
        registry: Arc<ResourceRegistry>,
    },
}

/// Thread-safe handle to raw asset payload bytes (inline or external `.resS` / `.resource`).
#[derive(Debug, Clone)]
pub struct ResourceData {
    pub location: ResourceLocation,
    pub endian: EndianType,
}

impl ResourceData {
    pub fn inline(source: ByteSource, offset: u64, size: u64, endian: EndianType) -> Self {
        Self {
            location: ResourceLocation::Inline {
                source,
                offset,
                size,
            },
            endian,
        }
    }

    pub fn external(
        path: String,
        assets_dir: PathBuf,
        offset: u64,
        size: u64,
        class_id: ClassIDType,
        version: UnityVersion,
        registry: Arc<ResourceRegistry>,
        endian: EndianType,
    ) -> Self {
        Self {
            location: ResourceLocation::External {
                path,
                assets_dir,
                offset,
                size,
                class_id,
                version,
                registry,
            },
            endian,
        }
    }

    pub fn empty(endian: EndianType) -> Self {
        Self::inline(ByteSource::from_vec(Vec::new()), 0, 0, endian)
    }

    #[inline]
    pub fn size(&self) -> u64 {
        match &self.location {
            ResourceLocation::Inline { size, .. } | ResourceLocation::External { size, .. } => *size,
        }
    }

    #[inline]
    pub fn offset(&self) -> u64 {
        match &self.location {
            ResourceLocation::Inline { offset, .. } | ResourceLocation::External { offset, .. } => {
                *offset
            }
        }
    }

    #[inline]
    pub fn is_external(&self) -> bool {
        matches!(self.location, ResourceLocation::External { .. })
    }

    pub fn external_path(&self) -> Option<&str> {
        match &self.location {
            ResourceLocation::External { path, .. } => Some(path.as_str()),
            ResourceLocation::Inline { .. } => None,
        }
    }

    pub fn slice_with_offset(&self, rel_offset: u64, new_size: u64) -> Self {
        match &self.location {
            ResourceLocation::Inline { source, offset, .. } => Self {
                location: ResourceLocation::Inline {
                    source: source.clone(),
                    offset: *offset + rel_offset,
                    size: new_size,
                },
                endian: self.endian,
            },
            ResourceLocation::External {
                path,
                assets_dir,
                offset,
                class_id,
                version,
                registry,
                ..
            } => Self {
                location: ResourceLocation::External {
                    path: path.clone(),
                    assets_dir: assets_dir.clone(),
                    offset: *offset + rel_offset,
                    size: new_size,
                    class_id: *class_id,
                    version: version.clone(),
                    registry: Arc::clone(registry),
                },
                endian: self.endian,
            },
        }
    }

    /// Reads the entire payload bytes from either inline stream or external resource file.
    pub fn get_data(&self) -> Result<Vec<u8>> {
        let size = usize::try_from(self.size())
            .map_err(|_| AssetStudioError::InvalidData("resource size overflow".into()))?;
        if size == 0 {
            return Ok(Vec::new());
        }
        match &self.location {
            ResourceLocation::Inline { source, offset, .. } => source.read_vec_at(*offset, size),
            ResourceLocation::External {
                path,
                assets_dir,
                offset,
                class_id,
                version,
                registry,
                ..
            } => {
                let resolved_path = resolve_unity_resource_path(path, *class_id, version);
                let file_name = Path::new(&resolved_path)
                    .file_name()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| resolved_path.clone());

                if let Some(src) = registry.get(&file_name) {
                    return src.read_vec_at(*offset, size);
                }

                // Try direct file in assets_dir
                let candidate = assets_dir.join(&file_name);
                if candidate.is_file() {
                    let src = ByteSource::from_file(&candidate)?;
                    registry.insert(&file_name, src.clone());
                    return src.read_vec_at(*offset, size);
                }

                // Recursive fallback under assets_dir
                if let Some(found) = find_file_recursive(assets_dir, &file_name) {
                    let src = ByteSource::from_file(&found)?;
                    registry.insert(&file_name, src.clone());
                    return src.read_vec_at(*offset, size);
                }

                Err(AssetStudioError::ResourceNotFound(format!(
                    "can't find the resource file {file_name} (from {path})"
                )))
            }
        }
    }

    pub fn hash_xxh3(&self) -> Result<u64> {
        let bytes = self.get_data()?;
        Ok(xxhash_rust::xxh3::xxh3_64(&bytes))
    }
}

/// Unity 6000.6+ `cah:/` virtual path fixup matching AssetStudioMod `ResourceReader.cs`.
fn resolve_unity_resource_path(path: &str, class_id: ClassIDType, version: &UnityVersion) -> String {
    let normalized = path.replace('\\', "/");
    if version.ge_tuple2(6000, 6)
        && normalized.starts_with("cah:/")
        && Path::new(&normalized).extension().is_none()
    {
        let ext = match class_id {
            ClassIDType::AudioClip | ClassIDType::VideoClip => ".resource",
            _ => ".resS",
        };
        format!("{normalized}{ext}")
    } else {
        normalized
    }
}

fn find_file_recursive(dir: &Path, target_name: &str) -> Option<PathBuf> {
    if !dir.is_dir() {
        return None;
    }
    let target_lower = target_name.to_ascii_lowercase();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(cur) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&cur) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if let Some(name) = path.file_name() {
                if name.to_string_lossy().to_ascii_lowercase() == target_lower {
                    return Some(path);
                }
            }
        }
    }
    None
}
