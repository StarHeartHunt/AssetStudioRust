use crate::class_id::ClassIDType;
use crate::error::{AssetStudioError, Result};
use crate::io::{ByteSource, EndianType};
use crate::unity_version::UnityVersion;
use parking_lot::RwLock;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn normalize_scope(scope: &str) -> String {
    let norm = scope.replace('\\', "/");
    norm.trim_end_matches('/').to_ascii_lowercase()
}

/// Segment-boundary-safe scope ancestry check: `"pack.web!/a"` matches `"pack.web!/a/sub"`
/// and `"pack.web!/a"`, but NEVER matches sibling `"pack.web!/ab"`.
fn scope_is_ancestor_or_same(parent: &str, child: &str) -> bool {
    if parent == child {
        return true;
    }
    if let Some(rest) = child.strip_prefix(parent) {
        return rest.starts_with('/') || rest.starts_with("!/");
    }
    false
}

/// Resolves relative directory components (including `..`) in an external Unity resource path
/// (e.g. `../B/shared.resS` or `sub/shared.resS`) against `source_scope`, returning
/// `(effective_scope, file_name, relative_dir_opt)`.
fn resolve_scoped_resource_target(
    source_scope: &str,
    resolved_path: &str,
) -> (String, String, Option<String>) {
    let trimmed = resolved_path
        .strip_prefix("archive:/")
        .or_else(|| resolved_path.strip_prefix("archive:\\"))
        .unwrap_or(resolved_path);
    let norm = trimmed.replace('\\', "/");
    let Some(slash_idx) = norm.rfind('/') else {
        return (source_scope.to_string(), norm, None);
    };
    let dir_part = &norm[..slash_idx];
    let file_name = norm[slash_idx + 1..].to_string();
    if dir_part.is_empty() || dir_part == "." {
        return (source_scope.to_string(), file_name, None);
    }

    // Resolve `dir_part` relative to `source_scope`, preserving any `archive!/` boundary
    let norm_scope = source_scope.replace('\\', "/");
    let (archive_prefix, base_dir) = if let Some(bang_idx) = norm_scope.rfind("!/") {
        (Some(&norm_scope[..bang_idx]), &norm_scope[bang_idx + 2..])
    } else {
        (None, norm_scope.as_str())
    };
    let is_abs_base = archive_prefix.is_none() && base_dir.starts_with('/');
    let mut stack: Vec<&str> = base_dir
        .split('/')
        .filter(|s| !s.is_empty() && *s != ".")
        .collect();
    for seg in dir_part.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                stack.pop();
            }
            other => stack.push(other),
        }
    }
    let resolved_scope = match archive_prefix {
        Some(prefix) => {
            if stack.is_empty() {
                prefix.to_string()
            } else {
                format!("{prefix}!/{}", stack.join("/"))
            }
        }
        None => {
            if is_abs_base {
                format!("/{}", stack.join("/"))
            } else {
                stack.join("/")
            }
        }
    };
    (resolved_scope, file_name, Some(dir_part.to_string()))
}

#[derive(Debug, Default)]
struct RegistryInner {
    /// Exact `(normalized_scope, filename_lower)` -> ByteSource
    scoped: HashMap<(String, String), ByteSource>,
    /// `filename_lower` -> list of `(normalized_scope, ByteSource)` candidates
    by_name: HashMap<String, Vec<(String, ByteSource)>>,
}

/// Scope-aware, case-insensitive registry of auxiliary resource files (`.resS`, `.resource`, extracted typetrees).
/// Keeps identically named resources from different directories or archives separate instead of silently
/// overwriting or cross-contaminating them.
#[derive(Debug, Default)]
pub struct ResourceRegistry {
    inner: RwLock<RegistryInner>,
}

impl ResourceRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert(&self, name: impl Into<String>, source: ByteSource) {
        self.insert_scoped("", name, source);
    }

    pub fn insert_scoped(
        &self,
        scope: impl AsRef<str>,
        name: impl Into<String>,
        source: ByteSource,
    ) {
        let scope_key = normalize_scope(scope.as_ref());
        let name_key = name.into().to_ascii_lowercase();
        let mut guard = self.inner.write();
        if let std::collections::hash_map::Entry::Vacant(e) =
            guard.scoped.entry((scope_key.clone(), name_key.clone()))
        {
            e.insert(source.clone());
            let list = guard.by_name.entry(name_key).or_default();
            if !list.iter().any(|(s, _)| s == &scope_key) {
                list.push((scope_key, source));
            }
        }
    }

    /// Looks up a resource by exact scope first, then unambiguous global fallback.
    pub fn get_scoped(&self, scope: &str, name: &str) -> Result<Option<ByteSource>> {
        let scope_key = normalize_scope(scope);
        let name_key = name.to_ascii_lowercase();
        let guard = self.inner.read();
        if let Some(src) = guard.scoped.get(&(scope_key.clone(), name_key.clone())) {
            return Ok(Some(src.clone()));
        }
        // Check unscoped global entry (empty scope) if present and unique
        if !scope_key.is_empty() {
            if let Some(src) = guard.scoped.get(&(String::new(), name_key.clone())) {
                if guard
                    .by_name
                    .get(&name_key)
                    .is_some_and(|list| list.len() == 1)
                {
                    return Ok(Some(src.clone()));
                }
            }
        }
        let Some(candidates) = guard.by_name.get(&name_key) else {
            return Ok(None);
        };
        if candidates.len() == 1 {
            return Ok(Some(candidates[0].1.clone()));
        }
        // Try segment-boundary-safe ancestor/descendant scope match (never `A` matching sibling `AB`)
        if !scope_key.is_empty() {
            let mut prefix_matches: Vec<&(String, ByteSource)> = candidates
                .iter()
                .filter(|(s, _)| {
                    !s.is_empty()
                        && (scope_is_ancestor_or_same(s.as_str(), scope_key.as_str())
                            || scope_is_ancestor_or_same(scope_key.as_str(), s.as_str()))
                })
                .collect();
            if prefix_matches.len() == 1 {
                return Ok(Some(prefix_matches.pop().unwrap().1.clone()));
            }
        }
        Err(AssetStudioError::InvalidData(format!(
            "ambiguous external resource '{name}': {} candidates exist across different scopes (requested from '{scope}')",
            candidates.len()
        )))
    }

    pub fn get(&self, name: &str) -> Option<ByteSource> {
        let name_key = name.to_ascii_lowercase();
        let guard = self.inner.read();
        guard
            .by_name
            .get(&name_key)
            .and_then(|list| list.first())
            .map(|(_, src)| src.clone())
    }

    pub fn clear(&self) {
        let mut guard = self.inner.write();
        guard.scoped.clear();
        guard.by_name.clear();
    }

    pub fn len(&self) -> usize {
        self.inner.read().scoped.len()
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
        source_scope: String,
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

    #[allow(clippy::too_many_arguments)]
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
        let scope = assets_dir.to_string_lossy().into_owned();
        Self::external_scoped(
            path, assets_dir, scope, offset, size, class_id, version, registry, endian,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn external_scoped(
        path: String,
        assets_dir: PathBuf,
        source_scope: String,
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
                source_scope,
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
                source_scope,
                offset,
                class_id,
                version,
                registry,
                ..
            } => Self {
                location: ResourceLocation::External {
                    path: path.clone(),
                    assets_dir: assets_dir.clone(),
                    source_scope: source_scope.clone(),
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
                source_scope,
                offset,
                class_id,
                version,
                registry,
                ..
            } => {
                let resolved_path = resolve_unity_resource_path(path, *class_id, version);
                let (effective_scope, file_name, rel_dir_opt) =
                    resolve_scoped_resource_target(source_scope, &resolved_path);

                // 1. Direct exact scope match in registry (respecting relative dir segments like `../B/shared.resS`)
                let scope_key = normalize_scope(&effective_scope);
                {
                    let guard = registry.inner.read();
                    if let Some(src) = guard
                        .scoped
                        .get(&(scope_key.clone(), file_name.to_ascii_lowercase()))
                    {
                        return src.read_vec_at(*offset, size);
                    }
                }

                // 2. Direct file on disk in the owning file's assets_dir (preferring relative subdir if present)
                if !assets_dir.as_os_str().is_empty() {
                    let mut disk_candidates = Vec::with_capacity(2);
                    if let Some(rel_dir) = &rel_dir_opt {
                        disk_candidates.push(assets_dir.join(rel_dir).join(&file_name));
                    }
                    disk_candidates.push(assets_dir.join(&file_name));
                    for candidate in disk_candidates {
                        if candidate.is_file() {
                            let src = ByteSource::from_file(&candidate)?;
                            let dir_scope = candidate
                                .parent()
                                .unwrap_or(assets_dir)
                                .to_string_lossy()
                                .into_owned();
                            registry.insert_scoped(&dir_scope, &file_name, src.clone());
                            if !effective_scope.is_empty()
                                && normalize_scope(&dir_scope) != scope_key
                            {
                                registry.insert_scoped(&effective_scope, &file_name, src.clone());
                            }
                            return src.read_vec_at(*offset, size);
                        }
                    }
                }

                // 3. Unambiguous registry fallback across loaded archives/scopes
                match registry.get_scoped(&effective_scope, &file_name)? {
                    Some(src) => return src.read_vec_at(*offset, size),
                    None => {}
                }

                // 4. Recursive fallback under assets_dir
                if !assets_dir.as_os_str().is_empty() {
                    if let Some(found) = find_file_recursive(assets_dir, &file_name) {
                        let src = ByteSource::from_file(&found)?;
                        let dir_scope = assets_dir.to_string_lossy().into_owned();
                        registry.insert_scoped(&dir_scope, &file_name, src.clone());
                        return src.read_vec_at(*offset, size);
                    }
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
        let mut entries: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        entries.sort();
        for path in entries {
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
