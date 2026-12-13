use assetstudio_core::{AssetStudioError, Result};
use parking_lot::Mutex;
use std::collections::{BTreeMap, HashSet};
use std::io::{Cursor, Write};
use std::path::{Component, Path, PathBuf};

/// Sanitizes a single path segment (file or directory name) so it is safe across
/// macOS, Linux, Windows, and virtual ZIP archives and cannot cause path traversal.
pub fn sanitize_filename_component(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '\0' => '_',
            c if c.is_control() => '_',
            _ => c,
        })
        .collect();
    let trimmed = cleaned.trim().trim_end_matches(['.', ' ']);
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
        return "unnamed".to_string();
    }
    let stem_upper = trimmed
        .split('.')
        .next()
        .unwrap_or(trimmed)
        .to_ascii_uppercase();
    if matches!(
        stem_upper.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    ) {
        format!("_{trimmed}")
    } else {
        trimmed.to_string()
    }
}

/// Sanitizes an arbitrary relative directory path (e.g. from Unity container or scene path)
/// into a guaranteed-relative `PathBuf` consisting solely of safe normal components.
pub fn sanitize_relative_dir(raw: &str) -> PathBuf {
    let normalized = raw.replace('\\', "/");
    let mut out = PathBuf::new();
    for seg in normalized.split('/') {
        let trimmed = seg.trim();
        if trimmed.is_empty() || trimmed == "." {
            continue;
        }
        if trimmed == ".." {
            out.push("_");
            continue;
        }
        // Strip Windows drive letter prefix like `C:`
        if trimmed.len() == 2 && trimmed.as_bytes()[1] == b':' {
            continue;
        }
        out.push(sanitize_filename_component(trimmed));
    }
    out
}

/// Validates that `rel` is a pure relative path without `..`, root, or drive prefixes.
pub fn validate_relative_path(rel: &Path) -> Result<PathBuf> {
    let mut clean = PathBuf::new();
    for comp in rel.components() {
        match comp {
            Component::Normal(part) => {
                let s = part.to_string_lossy();
                if s.is_empty() || s.contains('\0') {
                    return Err(AssetStudioError::InvalidData(format!(
                        "invalid empty/NUL component in relative path '{}'",
                        rel.display()
                    )));
                }
                clean.push(part);
            }
            Component::CurDir => {}
            _ => {
                return Err(AssetStudioError::InvalidData(format!(
                    "disallowed component in output path '{}'",
                    rel.display()
                )));
            }
        }
    }
    Ok(clean)
}

/// Abstraction over export output targets: real filesystem (`FsSink`) on desktop/CLI
/// and virtual in-memory file trees (`MemorySink`) for WebAssembly / browser downloads.
pub trait ExportSink: Send + Sync {
    fn create_dir_all(&self, path: &Path) -> Result<()>;
    fn write_file(&self, path: &Path, data: &[u8]) -> Result<()>;
    /// Atomically creates and writes a brand-new file; returns `Ok(false)` if it already exists.
    fn write_file_exclusive(&self, path: &Path, data: &[u8]) -> Result<bool>;
    /// Atomically creates a single directory; returns `Ok(false)` if it already exists.
    fn create_dir_exclusive(&self, path: &Path) -> Result<bool>;
    fn exists(&self, path: &Path) -> bool;

    /// Returns true if a file OR directory exists at `path` (including virtual directories in `MemorySink`).
    fn path_or_dir_exists(&self, path: &Path) -> bool {
        self.exists(path)
    }

    /// Ensures `target` stays strictly inside `root` (including symlink resolution on real filesystems).
    fn ensure_contained(&self, root: &Path, target: &Path) -> Result<()> {
        let _ = (root, target);
        Ok(())
    }
}

/// Native filesystem output sink with symlink & root-boundary containment checks.
pub struct FsSink;

impl FsSink {
    fn check_fs_contained(root: &Path, target: &Path) -> Result<()> {
        if root.as_os_str().is_empty() {
            return Ok(());
        }
        // Reject raw parent-dir components inside the relative suffix
        if let Ok(rel) = target.strip_prefix(root) {
            for comp in rel.components() {
                if matches!(comp, Component::ParentDir | Component::RootDir | Component::Prefix(_)) {
                    return Err(AssetStudioError::InvalidData(format!(
                        "output path '{}' attempts to escape output directory '{}'",
                        target.display(),
                        root.display()
                    )));
                }
            }
        } else if target != root {
            return Err(AssetStudioError::InvalidData(format!(
                "output path '{}' is outside output directory '{}'",
                target.display(),
                root.display()
            )));
        }

        if !root.exists() {
            return Ok(());
        }
        let canon_root = std::fs::canonicalize(root)?;

        // Check deepest existing ancestor does not escape via symlink
        let mut probe = target;
        while !probe.exists() {
            let Some(parent) = probe.parent() else {
                break;
            };
            probe = parent;
        }
        if probe.exists() {
            let canon_probe = std::fs::canonicalize(probe)?;
            if !canon_probe.starts_with(&canon_root) {
                return Err(AssetStudioError::InvalidData(format!(
                    "output path '{}' resolves outside '{}' via symlink",
                    target.display(),
                    root.display()
                )));
            }
        }
        // Refuse to write directly through a symlink at target
        if let Ok(meta) = std::fs::symlink_metadata(target) {
            if meta.file_type().is_symlink() {
                return Err(AssetStudioError::InvalidData(format!(
                    "refusing to write through symlink '{}'",
                    target.display()
                )));
            }
        }
        Ok(())
    }
}

impl ExportSink for FsSink {
    fn create_dir_all(&self, path: &Path) -> Result<()> {
        if !path.as_os_str().is_empty() {
            std::fs::create_dir_all(path)?;
        }
        Ok(())
    }

    fn write_file(&self, path: &Path, data: &[u8]) -> Result<()> {
        if let Ok(meta) = std::fs::symlink_metadata(path) {
            if meta.file_type().is_symlink() {
                return Err(AssetStudioError::InvalidData(format!(
                    "refusing to overwrite symlink '{}'",
                    path.display()
                )));
            }
        }
        std::fs::write(path, data)?;
        Ok(())
    }

    fn write_file_exclusive(&self, path: &Path, data: &[u8]) -> Result<bool> {
        if let Ok(meta) = std::fs::symlink_metadata(path) {
            if meta.file_type().is_symlink() {
                return Err(AssetStudioError::InvalidData(format!(
                    "refusing to write through symlink '{}'",
                    path.display()
                )));
            }
            return Ok(false);
        }
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
        {
            Ok(mut f) => {
                f.write_all(data)?;
                Ok(true)
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(false),
            Err(e) => Err(e.into()),
        }
    }

    fn create_dir_exclusive(&self, path: &Path) -> Result<bool> {
        if path.as_os_str().is_empty() {
            return Ok(true);
        }
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        if let Ok(meta) = std::fs::symlink_metadata(path) {
            if meta.file_type().is_symlink() {
                return Err(AssetStudioError::InvalidData(format!(
                    "refusing to use symlinked directory '{}'",
                    path.display()
                )));
            }
            return Ok(false);
        }
        match std::fs::create_dir(path) {
            Ok(()) => Ok(true),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(false),
            Err(e) => Err(e.into()),
        }
    }

    fn exists(&self, path: &Path) -> bool {
        path.exists()
    }

    fn path_or_dir_exists(&self, path: &Path) -> bool {
        path.exists() || std::fs::symlink_metadata(path).is_ok()
    }

    fn ensure_contained(&self, root: &Path, target: &Path) -> Result<()> {
        Self::check_fs_contained(root, target)
    }
}

/// In-memory virtual filesystem sink collecting exported `(relative_path, bytes)` entries.
#[derive(Default)]
pub struct MemorySink {
    files: Mutex<BTreeMap<String, Vec<u8>>>,
    dirs: Mutex<HashSet<String>>,
}

impl MemorySink {
    pub fn new() -> Self {
        Self::default()
    }

    fn normalize_checked_key(path: &Path) -> Result<String> {
        let mut parts = Vec::new();
        for comp in path.components() {
            match comp {
                Component::Normal(s) => {
                    let s = s.to_string_lossy();
                    if !s.is_empty() {
                        parts.push(s.into_owned());
                    }
                }
                Component::CurDir => {}
                Component::ParentDir => {
                    return Err(AssetStudioError::InvalidData(format!(
                        "disallowed parent traversal '..' in virtual export path '{}'",
                        path.display()
                    )));
                }
                Component::RootDir | Component::Prefix(_) => {
                    return Err(AssetStudioError::InvalidData(format!(
                        "disallowed absolute component in virtual export path '{}'",
                        path.display()
                    )));
                }
            }
        }
        Ok(parts.join("/"))
    }

    fn normalize_lookup_key(path: &Path) -> Option<String> {
        Self::normalize_checked_key(path).ok()
    }

    pub fn into_files(self) -> BTreeMap<String, Vec<u8>> {
        self.files.into_inner()
    }

    pub fn len(&self) -> usize {
        self.files.lock().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn into_zip_bytes(self) -> Result<Vec<u8>> {
        pack_files_to_zip(&self.into_files())
    }
}

impl ExportSink for MemorySink {
    fn create_dir_all(&self, path: &Path) -> Result<()> {
        let key = Self::normalize_checked_key(path)?;
        if !key.is_empty() {
            self.dirs.lock().insert(key.to_ascii_lowercase());
        }
        Ok(())
    }

    fn write_file(&self, path: &Path, data: &[u8]) -> Result<()> {
        let key = Self::normalize_checked_key(path)?;
        if key.is_empty() {
            return Err(AssetStudioError::InvalidData(
                "cannot write file to empty virtual path".into(),
            ));
        }
        self.files.lock().insert(key, data.to_vec());
        Ok(())
    }

    fn write_file_exclusive(&self, path: &Path, data: &[u8]) -> Result<bool> {
        let key = Self::normalize_checked_key(path)?;
        if key.is_empty() {
            return Err(AssetStudioError::InvalidData(
                "cannot write file to empty virtual path".into(),
            ));
        }
        let lower = key.to_ascii_lowercase();
        let mut guard = self.files.lock();
        if guard.keys().any(|k| k.to_ascii_lowercase() == lower) {
            return Ok(false);
        }
        guard.insert(key, data.to_vec());
        Ok(true)
    }

    fn create_dir_exclusive(&self, path: &Path) -> Result<bool> {
        let key = Self::normalize_checked_key(path)?;
        if key.is_empty() {
            return Ok(true);
        }
        let lower = key.to_ascii_lowercase();
        let prefix = format!("{lower}/");
        let files = self.files.lock();
        if files.keys().any(|k| {
            let kl = k.to_ascii_lowercase();
            kl == lower || kl.starts_with(&prefix)
        }) {
            return Ok(false);
        }
        let mut dirs = self.dirs.lock();
        if !dirs.insert(lower) {
            return Ok(false);
        }
        Ok(true)
    }

    fn exists(&self, path: &Path) -> bool {
        let Some(key) = Self::normalize_lookup_key(path) else {
            return false;
        };
        let lower = key.to_ascii_lowercase();
        self.files
            .lock()
            .keys()
            .any(|k| k.to_ascii_lowercase() == lower)
    }

    fn path_or_dir_exists(&self, path: &Path) -> bool {
        let Some(key) = Self::normalize_lookup_key(path) else {
            return false;
        };
        if key.is_empty() {
            return true;
        }
        let lower = key.to_ascii_lowercase();
        if self.dirs.lock().contains(&lower) {
            return true;
        }
        let prefix = format!("{lower}/");
        self.files.lock().keys().any(|k| {
            let kl = k.to_ascii_lowercase();
            kl == lower || kl.starts_with(&prefix)
        })
    }

    fn ensure_contained(&self, root: &Path, target: &Path) -> Result<()> {
        let root_key = Self::normalize_checked_key(root)?;
        let target_key = Self::normalize_checked_key(target)?;
        if !root_key.is_empty()
            && target_key != root_key
            && !target_key.starts_with(&format!("{root_key}/"))
        {
            return Err(AssetStudioError::InvalidData(format!(
                "virtual path '{target_key}' escapes root '{root_key}'"
            )));
        }
        Ok(())
    }
}

/// Joins `rel_path` onto `root` after checking relative safety and verifying containment on `sink`.
pub fn join_contained(root: &Path, rel_path: &Path, sink: &dyn ExportSink) -> Result<PathBuf> {
    let clean_rel = validate_relative_path(rel_path)?;
    let target = if root.as_os_str().is_empty() {
        clean_rel
    } else if clean_rel.as_os_str().is_empty() {
        root.to_path_buf()
    } else {
        root.join(clean_rel)
    };
    sink.ensure_contained(root, &target)?;
    Ok(target)
}

/// Safely creates directory `target` within `root` on `sink`.
pub fn create_contained_dir(root: &Path, target: &Path, sink: &dyn ExportSink) -> Result<()> {
    sink.ensure_contained(root, target)?;
    sink.create_dir_all(target)?;
    sink.ensure_contained(root, target)?;
    Ok(())
}

/// Safely writes `data` to `target` within `root` on `sink`, ensuring parent directories exist
/// and neither the parent nor target escapes `root` (including via symlinks).
pub fn write_contained_file(
    root: &Path,
    target: &Path,
    data: &[u8],
    sink: &dyn ExportSink,
) -> Result<()> {
    sink.ensure_contained(root, target)?;
    if let Some(parent) = target.parent() {
        if !parent.as_os_str().is_empty() {
            create_contained_dir(root, parent, sink)?;
        }
    }
    sink.ensure_contained(root, target)?;
    sink.write_file(target, data)
}

/// Atomically creates and writes `data` to `target` within `root` without overwriting an existing file.
/// Returns `Ok(false)` if `target` already exists.
pub fn write_contained_file_exclusive(
    root: &Path,
    target: &Path,
    data: &[u8],
    sink: &dyn ExportSink,
) -> Result<bool> {
    sink.ensure_contained(root, target)?;
    if let Some(parent) = target.parent() {
        if !parent.as_os_str().is_empty() {
            create_contained_dir(root, parent, sink)?;
        }
    }
    sink.ensure_contained(root, target)?;
    sink.write_file_exclusive(target, data)
}

/// Reserves a unique subdirectory under `parent_dir` (contained within `root`), respecting
/// `overwrite_existing_files` and same-batch reservations (`claimed_dirs`):
/// - When `overwrite == false`: checks BOTH `claimed_dirs` AND existing entries on `sink`,
///   selecting `Name`, `Name (1)`, `Name (2)`, ... so existing folders/files are never clobbered.
/// - When `overwrite == true`: reuses `Name` for the first item in the batch while still
///   disambiguating same-batch name collisions (`Name (1)`, ...).
pub fn reserve_unique_subdir(
    root: &Path,
    parent_dir: &Path,
    base_name: &str,
    overwrite: bool,
    claimed_dirs: &mut HashSet<String>,
    sink: &dyn ExportSink,
) -> Result<PathBuf> {
    let clean = sanitize_filename_component(base_name);
    let mut suffix = 0usize;
    loop {
        let folder_name = if suffix == 0 {
            clean.clone()
        } else {
            format!("{clean} ({suffix})")
        };
        let candidate = if parent_dir.as_os_str().is_empty() {
            PathBuf::from(&folder_name)
        } else {
            parent_dir.join(&folder_name)
        };
        sink.ensure_contained(root, &candidate)?;
        let claim_key = candidate
            .to_string_lossy()
            .replace('\\', "/")
            .to_ascii_lowercase();
        let taken_in_batch = claimed_dirs.contains(&claim_key);
        if !taken_in_batch {
            if overwrite {
                claimed_dirs.insert(claim_key);
                create_contained_dir(root, &candidate, sink)?;
                return Ok(candidate);
            }
            if !sink.path_or_dir_exists(&candidate) && sink.create_dir_exclusive(&candidate)? {
                sink.ensure_contained(root, &candidate)?;
                claimed_dirs.insert(claim_key);
                return Ok(candidate);
            }
        }
        suffix += 1;
    }
}

/// Packs `(relative_path, bytes)` entries into a standard ZIP archive in memory.
/// Already-compressed media formats use `Stored` for speed; text/raw/mesh/wav use `Deflated`.
pub fn pack_files_to_zip(files: &BTreeMap<String, Vec<u8>>) -> Result<Vec<u8>> {
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut writer = zip::ZipWriter::new(&mut cursor);
        for (rel_path, data) in files {
            let method = if is_precompressed_ext(rel_path) {
                zip::CompressionMethod::Stored
            } else {
                zip::CompressionMethod::Deflated
            };
            let opts = zip::write::SimpleFileOptions::default().compression_method(method);
            writer
                .start_file(rel_path, opts)
                .map_err(|e| AssetStudioError::InvalidData(format!("zip write error: {e}")))?;
            writer.write_all(data)?;
        }
        writer
            .finish()
            .map_err(|e| AssetStudioError::InvalidData(format!("zip finish error: {e}")))?;
    }
    Ok(cursor.into_inner())
}

fn is_precompressed_ext(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    matches!(
        Path::new(&lower).extension().and_then(|e| e.to_str()),
        Some("png" | "jpg" | "jpeg" | "webp" | "ogg" | "mp3" | "m4a" | "mp4" | "ogv" | "glb" | "zip")
    )
}
