use crate::archive::{BundleFile, StreamFile, WebFile};
use crate::class_id::ClassIDType;
use crate::classes::{ObjectKey, PPtr, ParsedObject};
use crate::error::{AssetStudioError, Result};
use crate::io::byte_source::ByteSourceCursor;
use crate::io::compression::{decompress_brotli_limited, decompress_gzip_limited};
use crate::io::file_reader::{FileReader, FileType};
use crate::io::resource_reader::ResourceRegistry;
use crate::io::{ByteSource, EndianReader, EndianType};
use crate::logger::{NullLogger, NullProgress, SharedLogger, SharedProgress};
use crate::options::{AssetsManagerOptions, GameSpecificOptions};
use crate::serialized::{ObjectInfo, ObjectReader, SerializedFile, SerializedFileFormatVersion};
use crate::typetree::TypeTree;
use crate::typetree::helper::{read_type_string, read_type_value};
use crate::unity_version::UnityVersion;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

#[derive(Debug, Clone)]
pub struct LoadedObject {
    pub key: ObjectKey,
    pub info: ObjectInfo,
    pub class_type: ClassIDType,
    pub parsed: ParsedObject,
}

#[derive(Debug, Clone, Default)]
pub struct GameObjectLinks {
    pub transform: Option<ObjectKey>,
    pub mesh_renderer: Option<ObjectKey>,
    pub mesh_filter: Option<ObjectKey>,
    pub skinned_mesh_renderer: Option<ObjectKey>,
    pub animator: Option<ObjectKey>,
    pub animation: Option<ObjectKey>,
    pub mono_behaviours: Vec<ObjectKey>,
}

/// A single entry extracted from a Unity Bundle or WebFile archive,
/// preserving its sanitized relative internal path.
#[derive(Debug, Clone)]
pub struct ExtractedArchiveEntry {
    pub relative_path: String,
    pub source: ByteSource,
}

/// Summary of an archive extraction operation.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ExtractSummary {
    pub extracted: usize,
    pub skipped: usize,
    pub failed: usize,
    pub errors: Vec<String>,
}

pub struct AssetsManager {
    pub options: AssetsManagerOptions,
    pub assets_file_list: Vec<SerializedFile>,
    /// Legacy first-seen filename -> file_index map (kept for compatibility; prefer `resolve_pptr` / `assets_file_candidates`).
    pub assets_file_index_map: HashMap<String, usize>,
    /// Multi-candidate lowercase filename -> all loaded `file_index`es.
    pub assets_file_candidates: HashMap<String, Vec<usize>>,
    /// Canonical normalized source identifier -> `file_index` (deduplicates exact same file only).
    canonical_file_map: HashMap<String, usize>,
    pub objects: HashMap<ObjectKey, LoadedObject>,
    pub object_order: Vec<ObjectKey>,
    pub game_object_links: HashMap<ObjectKey, GameObjectLinks>,
    /// Authoritative effective Sprite -> SpriteAtlas binding (non-variant master always preferred).
    pub sprite_to_atlas: HashMap<ObjectKey, ObjectKey>,
    pub resource_registry: Arc<ResourceRegistry>,
    pub auto_legacy_version: Option<UnityVersion>,
    pub recognized_containers: usize,
    pub logger: SharedLogger,
    pub progress: SharedProgress,
}

impl Default for AssetsManager {
    fn default() -> Self {
        Self::new()
    }
}

enum DiskSourceSpec {
    Path(PathBuf),
    Loaded(ByteSource),
}

struct PendingDiskSource {
    full_path: String,
    canonical_key: String,
    spec: DiskSourceSpec,
}

struct LoadContext {
    remaining_budget: u64,
    load_errors: Vec<String>,
}

impl LoadContext {
    fn new(max_decompressed_bytes: u64) -> Self {
        Self {
            remaining_budget: max_decompressed_bytes,
            load_errors: Vec::new(),
        }
    }
}

impl AssetsManager {
    pub fn new() -> Self {
        Self {
            options: AssetsManagerOptions::default(),
            assets_file_list: Vec::new(),
            assets_file_index_map: HashMap::new(),
            assets_file_candidates: HashMap::new(),
            canonical_file_map: HashMap::new(),
            objects: HashMap::new(),
            object_order: Vec::new(),
            game_object_links: HashMap::new(),
            sprite_to_atlas: HashMap::new(),
            resource_registry: Arc::new(ResourceRegistry::new()),
            auto_legacy_version: None,
            recognized_containers: 0,
            logger: Arc::new(NullLogger),
            progress: Arc::new(NullProgress),
        }
    }

    pub fn clear(&mut self) {
        self.assets_file_list.clear();
        self.assets_file_index_map.clear();
        self.assets_file_candidates.clear();
        self.canonical_file_map.clear();
        self.objects.clear();
        self.object_order.clear();
        self.game_object_links.clear();
        self.sprite_to_atlas.clear();
        self.resource_registry.clear();
        self.auto_legacy_version = None;
        self.recognized_containers = 0;
    }

    /// Loads files, folders, `.split0` sequences (zero-copy, without mutating input folders),
    /// `.asmo` game option files, zip/apk archives, Unity bundles (including multi-bundles &
    /// fake headers), web files, and serialized assets.
    pub fn load_files_and_folders(&mut self, paths: &[PathBuf]) -> Result<()> {
        let mut missing_paths = Vec::new();
        let mut explicit_files = Vec::new();
        let mut folder_files = Vec::new();

        for p in paths {
            if p.is_dir() {
                collect_files_recursive(p, &mut folder_files);
            } else if p.is_file() {
                explicit_files.push(p.clone());
            } else {
                missing_paths.push(p.display().to_string());
            }
        }

        if !missing_paths.is_empty() {
            let msg = format!("Input path(s) not found: {}", missing_paths.join(", "));
            self.logger.error(msg.clone());
            return Err(AssetStudioError::ResourceNotFound(msg));
        }

        // 1. Load any `.asmo` GameSpecificOptions files first (matching AssetStudioMod)
        let mut ctx = LoadContext::new(self.options.max_decompressed_bytes);
        let mut loaded_asmo_count = 0usize;
        let mut remaining_explicit = Vec::with_capacity(explicit_files.len());
        let mut remaining_folder = Vec::with_capacity(folder_files.len());
        for (is_explicit, p) in explicit_files
            .into_iter()
            .map(|p| (true, p))
            .chain(folder_files.into_iter().map(|p| (false, p)))
        {
            if p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("asmo"))
            {
                match GameSpecificOptions::load_asmo(&p) {
                    Ok(opts) => {
                        self.logger
                            .info(format!("Loaded game options from {}", p.display()));
                        self.options.game_specific = opts;
                        loaded_asmo_count += 1;
                    }
                    Err(e) => {
                        let msg = format!("Failed to load .asmo {}: {e}", p.display());
                        self.logger.error(msg.clone());
                        ctx.load_errors.push(msg);
                    }
                }
            } else if is_explicit {
                remaining_explicit.push(p);
            } else {
                remaining_folder.push(p);
            }
        }

        if remaining_explicit.is_empty() && remaining_folder.is_empty() {
            if !ctx.load_errors.is_empty() {
                return Err(AssetStudioError::InvalidData(ctx.load_errors.join("; ")));
            }
            if loaded_asmo_count == 0 {
                return Err(AssetStudioError::InvalidData(
                    "No readable Unity asset files or archives found in input".into(),
                ));
            }
            return Ok(());
        }

        // 2. Assemble `.split0/.split1...` sequences via zero-copy `ByteSource::Concat`
        //    without mutating the user's input directories (normal files open lazily!).
        let mut work_queue =
            self.prepare_disk_sources(remaining_explicit, remaining_folder, &mut ctx.load_errors);

        // 3. Dynamic work queue (m_Externals appends discovered disk dependencies lazily!)
        let mut queued_canonical: HashSet<String> = work_queue
            .iter()
            .map(|s| s.canonical_key.clone())
            .collect();
        let mut noexist_files: HashSet<String> = HashSet::new();

        let mut i = 0;
        while i < work_queue.len() {
            let full_path = work_queue[i].full_path.clone();
            let source_res = match &work_queue[i].spec {
                DiskSourceSpec::Loaded(src) => Ok(src.clone()),
                DiskSourceSpec::Path(p) => ByteSource::from_file(p),
            };
            self.progress.report(
                i + 1,
                work_queue.len(),
                Some(&format!("Loading {full_path}")),
            );
            let source = match source_res {
                Ok(s) => s,
                Err(e) => {
                    let msg = format!("Unable to open {full_path}: {e}");
                    self.logger.error(msg.clone());
                    ctx.load_errors.push(msg);
                    i += 1;
                    continue;
                }
            };
            match FileReader::new(full_path.clone(), source) {
                Ok(reader) => {
                    if let Err(e) = self.load_file_reader(
                        reader,
                        false,
                        0,
                        &mut ctx,
                        &mut work_queue,
                        &mut queued_canonical,
                        &mut noexist_files,
                    ) {
                        if matches!(e, AssetStudioError::Unsupported(_)) {
                            self.logger.error(format!("{e}"));
                            return Err(e);
                        }
                        let msg = format!("Error loading {full_path}: {e}");
                        self.logger.error(msg.clone());
                        ctx.load_errors.push(msg);
                    }
                }
                Err(e) => {
                    let msg = format!("Unable to open {full_path}: {e}");
                    self.logger.error(msg.clone());
                    ctx.load_errors.push(msg);
                }
            }
            i += 1;
        }

        if !ctx.load_errors.is_empty() {
            return Err(AssetStudioError::InvalidData(ctx.load_errors.join("; ")));
        }
        if self.assets_file_list.is_empty() && self.recognized_containers == 0 {
            return Err(AssetStudioError::InvalidData(
                "No readable Unity asset files or archives found in input".into(),
            ));
        }

        // 4. Parse all objects and resolve cross-references
        self.read_assets()?;
        self.process_assets();
        Ok(())
    }

    fn prepare_disk_sources(
        &self,
        explicit_files: Vec<PathBuf>,
        folder_files: Vec<PathBuf>,
        load_errors: &mut Vec<String>,
    ) -> Vec<PendingDiskSource> {
        let mut out = Vec::new();
        let mut seen_canonical = HashSet::new();

        // Explicit base files always load directly first (lazy file open)
        let mut explicit_bases: HashSet<String> = HashSet::new();
        let mut explicit_split_bases: Vec<(String, PathBuf)> = Vec::new();
        let mut explicit_split_seen: HashSet<String> = HashSet::new();

        for p in explicit_files {
            let p_str = p.to_string_lossy().into_owned();
            if let Some((base_str, _, _)) = parse_split_suffix(&p_str) {
                let norm = normalize_canonical_key(&base_str);
                if explicit_split_seen.insert(norm) {
                    explicit_split_bases.push((base_str, p));
                }
            } else {
                let canon = canonical_disk_key(&p);
                explicit_bases.insert(canon.clone());
                if seen_canonical.insert(canon.clone()) {
                    out.push(PendingDiskSource {
                        full_path: p_str,
                        canonical_key: canon,
                        spec: DiskSourceSpec::Path(p),
                    });
                }
            }
        }

        // Explicit `.splitN`: discover all sibling `.split*` parts in its parent directory and validate
        for (base_str, sample_part) in explicit_split_bases {
            let base_path = PathBuf::from(&base_str);
            let canon = canonical_disk_key(&base_path);
            if explicit_bases.contains(&canon) {
                self.logger.warn(format!(
                    "Both standalone file and split parts were provided for '{base_str}'; using standalone file."
                ));
                continue;
            }
            if !seen_canonical.insert(canon.clone()) {
                continue;
            }
            match self.discover_and_assemble_disk_splits(&base_str, &sample_part) {
                Ok(source) => out.push(PendingDiskSource {
                    full_path: base_str,
                    canonical_key: canon,
                    spec: DiskSourceSpec::Loaded(source),
                }),
                Err(e) => {
                    let msg = e.to_string();
                    self.logger.error(msg.clone());
                    load_errors.push(msg);
                }
            }
        }

        // Folder files: group standalone bases vs split sequences (lazy open for normal files!)
        let mut folder_normal = Vec::new();
        let mut folder_normal_keys: HashSet<String> = HashSet::new();
        let mut folder_splits: BTreeMap<String, Vec<(usize, bool, String, PathBuf)>> =
            BTreeMap::new();

        for p in folder_files {
            let p_str = p.to_string_lossy().into_owned();
            if let Some((base_str, idx, non_canonical)) = parse_split_suffix(&p_str) {
                folder_splits
                    .entry(base_str)
                    .or_default()
                    .push((idx, non_canonical, p_str, p));
            } else {
                let canon = canonical_disk_key(&p);
                folder_normal_keys.insert(canon.clone());
                folder_normal.push((p_str, canon, p));
            }
        }

        for (p_str, canon, p) in folder_normal {
            if seen_canonical.insert(canon.clone()) {
                out.push(PendingDiskSource {
                    full_path: p_str,
                    canonical_key: canon,
                    spec: DiskSourceSpec::Path(p),
                });
            }
        }

        for (base_str, parts) in folder_splits {
            let base_path = PathBuf::from(&base_str);
            let canon = canonical_disk_key(&base_path);
            if folder_normal_keys.contains(&canon) || explicit_bases.contains(&canon) {
                self.logger.warn(format!(
                    "Both standalone file '{base_str}' and split parts exist in input folder; preferring standalone file."
                ));
                continue;
            }
            if !seen_canonical.insert(canon.clone()) {
                continue;
            }
            let mut loaded_parts = Vec::with_capacity(parts.len());
            let mut io_failed = false;
            for (idx, non_canonical, raw_name, path) in parts {
                match ByteSource::from_file(&path) {
                    Ok(src) => loaded_parts.push((idx, non_canonical, raw_name, src)),
                    Err(e) => {
                        let msg = format!("Failed reading split part {}: {e}", path.display());
                        self.logger.error(msg.clone());
                        load_errors.push(msg);
                        io_failed = true;
                        break;
                    }
                }
            }
            if io_failed {
                continue;
            }
            match assemble_split_sources(&base_str, loaded_parts) {
                Ok(source) => out.push(PendingDiskSource {
                    full_path: base_str,
                    canonical_key: canon,
                    spec: DiskSourceSpec::Loaded(source),
                }),
                Err(e) => {
                    let msg = e.to_string();
                    self.logger.error(msg.clone());
                    load_errors.push(msg);
                }
            }
        }

        out
    }

    fn discover_and_assemble_disk_splits(
        &self,
        base_str: &str,
        sample_part: &Path,
    ) -> Result<ByteSource> {
        let base_path = Path::new(base_str);
        let parent = base_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .or_else(|| sample_part.parent().filter(|p| !p.as_os_str().is_empty()))
            .unwrap_or_else(|| Path::new("."));
        let base_file_name = base_path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| base_str.to_string());

        let mut parts = Vec::new();
        let entries = std::fs::read_dir(parent)?;
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let Some(fname) = path.file_name().map(|n| n.to_string_lossy().into_owned()) else {
                continue;
            };
            // Parse the `.split<N>` suffix FIRST (avoids Unicode slice panics and rejects unrelated prefixes
            // like `foo.splitOther.split1` when discovering `foo.split0`).
            if let Some((candidate_base, idx, non_canonical)) = parse_split_suffix(&fname) {
                if candidate_base.eq_ignore_ascii_case(&base_file_name) {
                    let path_str = path.to_string_lossy().into_owned();
                    let src = ByteSource::from_file(&path)?;
                    parts.push((idx, non_canonical, path_str, src));
                }
            }
        }

        assemble_split_sources(base_str, parts)
    }

    /// Loads directly from an in-memory buffer (very useful for tests & embedded data).
    pub fn load_from_memory(&mut self, name: String, data: Vec<u8>) -> Result<()> {
        self.load_from_memory_files(vec![(name, data)])
    }

    /// Loads multiple in-memory files (e.g. browser file/folder selection in WebAssembly),
    /// handling `.asmo` options, validated `.split0/.split1...` zero-copy assembly,
    /// `.resS`/`.resource` resolution, AssetBundles, WebFiles, Zip/APK archives, GZip/Brotli,
    /// and cross-file references.
    pub fn load_from_memory_files(&mut self, files: Vec<(String, Vec<u8>)>) -> Result<()> {
        let mut split_groups: BTreeMap<String, Vec<(usize, bool, String, ByteSource)>> =
            BTreeMap::new();
        let mut normal_files: Vec<(String, ByteSource)> = Vec::new();
        let mut normal_keys: HashSet<String> = HashSet::new();
        let mut ctx = LoadContext::new(self.options.max_decompressed_bytes);

        // 1. Load any `.asmo` GameSpecificOptions files first (matching desktop behavior)
        let mut had_non_asmo = false;
        let mut loaded_asmo_count = 0usize;
        for (name, data) in files {
            if name.to_ascii_lowercase().ends_with(".asmo") {
                match GameSpecificOptions::load_asmo_bytes(&data) {
                    Ok(opts) => {
                        self.logger.info(format!("Loaded game options from {name}"));
                        self.options.game_specific = opts;
                        loaded_asmo_count += 1;
                    }
                    Err(e) => {
                        let msg = format!("Failed to load .asmo {name}: {e}");
                        self.logger.error(msg.clone());
                        ctx.load_errors.push(msg);
                    }
                }
                continue;
            }
            had_non_asmo = true;
            let src = ByteSource::from_vec(data);
            if let Some((base, idx, non_canonical)) = parse_split_suffix(&name) {
                split_groups
                    .entry(base)
                    .or_default()
                    .push((idx, non_canonical, name, src));
            } else {
                normal_keys.insert(normalize_canonical_key(&name));
                normal_files.push((name, src));
            }
        }

        // 2. Validate & assemble `.split0/.split1...` sequences via zero-copy ByteSource::Concat
        for (base, parts) in split_groups {
            let base_key = normalize_canonical_key(&base);
            if normal_keys.contains(&base_key) {
                self.logger.warn(format!(
                    "Both standalone file '{base}' and split parts were provided; preferring standalone file."
                ));
                continue;
            }
            match assemble_split_sources(&base, parts) {
                Ok(merged) => normal_files.push((base, merged)),
                Err(e) => {
                    let msg = e.to_string();
                    self.logger.error(msg.clone());
                    ctx.load_errors.push(msg);
                }
            }
        }

        if normal_files.is_empty() {
            if !ctx.load_errors.is_empty() {
                return Err(AssetStudioError::InvalidData(ctx.load_errors.join("; ")));
            }
            if had_non_asmo || loaded_asmo_count == 0 {
                return Err(AssetStudioError::InvalidData(
                    "No readable Unity asset files or archives found in input".into(),
                ));
            }
            return Ok(());
        }

        // 3. Load all file readers (resources are registered before objects are read)
        let mut import_files = Vec::new();
        let mut import_hash = HashSet::new();
        let mut noexist = HashSet::new();
        let total = normal_files.len();
        for (i, (name, source)) in normal_files.into_iter().enumerate() {
            self.progress
                .report(i + 1, total, Some(&format!("Loading {name}")));
            match FileReader::new(name.clone(), source) {
                Ok(reader) => {
                    if let Err(e) = self.load_file_reader(
                        reader,
                        true,
                        0,
                        &mut ctx,
                        &mut import_files,
                        &mut import_hash,
                        &mut noexist,
                    ) {
                        if matches!(e, AssetStudioError::Unsupported(_)) {
                            self.logger.error(format!("{e}"));
                            return Err(e);
                        }
                        let msg = format!("Error loading {name}: {e}");
                        self.logger.error(msg.clone());
                        ctx.load_errors.push(msg);
                    }
                }
                Err(e) => {
                    let msg = format!("Unable to read {name}: {e}");
                    self.logger.error(msg.clone());
                    ctx.load_errors.push(msg);
                }
            }
        }

        if !ctx.load_errors.is_empty() {
            return Err(AssetStudioError::InvalidData(ctx.load_errors.join("; ")));
        }
        if had_non_asmo && self.assets_file_list.is_empty() && self.recognized_containers == 0 {
            return Err(AssetStudioError::InvalidData(
                "No readable Unity asset files or archives found in input".into(),
            ));
        }

        // 4. Parse all objects and resolve cross-references
        self.read_assets()?;
        self.process_assets();
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn load_file_reader(
        &mut self,
        mut file_reader: FileReader,
        from_memory_or_zip: bool,
        depth: usize,
        ctx: &mut LoadContext,
        work_queue: &mut Vec<PendingDiskSource>,
        queued_canonical: &mut HashSet<String>,
        noexist_files: &mut HashSet<String>,
    ) -> Result<()> {
        if depth > self.options.max_archive_depth {
            return Err(AssetStudioError::InvalidData(format!(
                "archive nesting depth exceeded limit ({}) while reading {}",
                self.options.max_archive_depth, file_reader.full_path
            )));
        }

        match file_reader.file_type {
            FileType::AssetsFile => {
                self.load_assets_file(
                    file_reader.full_path,
                    None,
                    file_reader.reader.source().clone(),
                    None,
                    from_memory_or_zip,
                    work_queue,
                    queued_canonical,
                    noexist_files,
                )?;
                self.recognized_containers += 1;
            }
            FileType::BundleFile => {
                self.load_bundle_file(
                    file_reader,
                    depth + 1,
                    ctx,
                    work_queue,
                    queued_canonical,
                    noexist_files,
                )?;
                self.recognized_containers += 1;
            }
            FileType::WebFile => {
                self.load_web_file(file_reader, depth + 1, ctx)?;
                self.recognized_containers += 1;
            }
            FileType::GZipFile => {
                let raw = file_reader.reader.source().read_all()?;
                match decompress_gzip_limited(&raw, ctx.remaining_budget) {
                    Ok(decomp) => {
                        ctx.remaining_budget =
                            ctx.remaining_budget.saturating_sub(decomp.len() as u64);
                        self.recognized_containers += 1;
                        let next =
                            FileReader::new(file_reader.full_path, ByteSource::from_vec(decomp))?;
                        self.load_file_reader(
                            next,
                            true,
                            depth + 1,
                            ctx,
                            work_queue,
                            queued_canonical,
                            noexist_files,
                        )?;
                    }
                    Err(e) => {
                        self.logger.error(format!(
                            "Failed to decompress GZip {}: {e}",
                            file_reader.full_path
                        ));
                        return Err(e);
                    }
                }
            }
            FileType::BrotliFile => {
                let raw = file_reader.reader.source().read_all()?;
                match decompress_brotli_limited(&raw, ctx.remaining_budget) {
                    Ok(decomp) => {
                        ctx.remaining_budget =
                            ctx.remaining_budget.saturating_sub(decomp.len() as u64);
                        self.recognized_containers += 1;
                        let next =
                            FileReader::new(file_reader.full_path, ByteSource::from_vec(decomp))?;
                        self.load_file_reader(
                            next,
                            true,
                            depth + 1,
                            ctx,
                            work_queue,
                            queued_canonical,
                            noexist_files,
                        )?;
                    }
                    Err(e) => {
                        self.logger.error(format!(
                            "Failed to decompress Brotli {}: {e}",
                            file_reader.full_path
                        ));
                        return Err(e);
                    }
                }
            }
            FileType::ZipFile => {
                self.load_zip_file(&mut file_reader, depth + 1, ctx)?;
                self.recognized_containers += 1;
            }
            FileType::ResourceFile => {
                let scope = derive_resource_scope(&file_reader.full_path);
                self.resource_registry.insert_scoped(
                    &scope,
                    file_reader.file_name,
                    file_reader.reader.source().clone(),
                );
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn load_assets_file(
        &mut self,
        full_name: String,
        original_path: Option<String>,
        source: ByteSource,
        bundle_version: Option<&UnityVersion>,
        from_memory_or_zip: bool,
        work_queue: &mut Vec<PendingDiskSource>,
        queued_canonical: &mut HashSet<String>,
        noexist_files: &mut HashSet<String>,
    ) -> Result<()> {
        let canonical_key = if !from_memory_or_zip {
            canonical_disk_key(Path::new(&full_name))
        } else {
            normalize_canonical_key(&full_name)
        };
        if self.canonical_file_map.contains_key(&canonical_key) {
            return Ok(());
        }

        let file_name = Path::new(&full_name)
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| full_name.clone());
        let key_lower = file_name.to_ascii_lowercase();

        let mut sf = SerializedFile::parse(
            full_name.clone(),
            original_path,
            source,
            &self.options,
            self.logger.as_ref(),
        )?;

        if let Some(bv) = bundle_version {
            if sf.header.version < SerializedFileFormatVersion::Unknown7 && !bv.is_stripped() {
                sf.set_version(bv.clone());
            }
        }
        if let Some(custom) = &self.options.game_specific.custom_unity_version {
            sf.set_version(custom.clone());
        } else if sf.version.is_stripped() {
            let hint = bundle_version
                .filter(|v| !v.is_stripped())
                .map(|v| format!(" (bundle header reports Unity {v})"))
                .unwrap_or_default();
            return Err(AssetStudioError::Unsupported(format!(
                "Unity version is stripped in {full_name}{hint}. Please specify a custom Unity version in Options."
            )));
        }

        if let Some(leg) = &sf.detected_legacy_version {
            if self.auto_legacy_version.is_none() {
                self.auto_legacy_version = Some(leg.clone());
            }
        }

        // Queue external dependencies when loading from disk (scoped by base_dir)
        if !from_memory_or_zip {
            let base_dir = sf.assets_dir.clone();
            let base_dir_key = canonical_disk_key(&base_dir);
            for ext in &sf.externals {
                let ext_lower = ext.file_name.to_ascii_lowercase();
                if ext_lower.is_empty() {
                    continue;
                }
                let miss_key = format!("{base_dir_key}::{ext_lower}");
                if noexist_files.contains(&miss_key) {
                    continue;
                }
                let direct = base_dir.join(&ext.file_name);
                let found = if direct.is_file() {
                    Some(direct)
                } else {
                    find_file_in_dir(&base_dir, &ext.file_name)
                };
                if let Some(dep_path) = found {
                    let dep_canon = canonical_disk_key(&dep_path);
                    if queued_canonical.insert(dep_canon.clone()) {
                        work_queue.push(PendingDiskSource {
                            full_path: dep_path.to_string_lossy().into_owned(),
                            canonical_key: dep_canon,
                            spec: DiskSourceSpec::Path(dep_path),
                        });
                    }
                } else {
                    noexist_files.insert(miss_key);
                }
            }
        }

        let idx = self.assets_file_list.len();
        self.canonical_file_map.insert(canonical_key, idx);
        self.assets_file_index_map
            .entry(key_lower.clone())
            .or_insert(idx);
        self.assets_file_candidates
            .entry(key_lower)
            .or_default()
            .push(idx);
        self.assets_file_list.push(sf);
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn load_bundle_file(
        &mut self,
        file_reader: FileReader,
        depth: usize,
        ctx: &mut LoadContext,
        work_queue: &mut Vec<PendingDiskSource>,
        queued_canonical: &mut HashSet<String>,
        noexist_files: &mut HashSet<String>,
    ) -> Result<()> {
        if depth > self.options.max_archive_depth {
            return Err(AssetStudioError::InvalidData(format!(
                "archive nesting depth exceeded limit ({}) in bundle {}",
                self.options.max_archive_depth, file_reader.full_path
            )));
        }

        let full_path = file_reader.full_path.clone();
        let root_source = file_reader.reader.source().clone();
        let mut current_offset = file_reader.reader.position();
        let mut is_multi_bundle = false;
        let mut bundle_idx = 0usize;

        loop {
            let sub_source = root_source.slice_from(current_offset)?;
            let mut br = EndianReader::new(sub_source, EndianType::BigEndian);
            let bundle = BundleFile::parse_with_budget(
                &mut br,
                &self.options,
                self.logger.as_ref(),
                is_multi_bundle,
                &mut ctx.remaining_budget,
            )?;
            let bundle_ver = bundle.header.unity_revision.clone();
            let scope_path = if bundle_idx == 0 {
                full_path.clone()
            } else {
                format!("{full_path}#bundle_{bundle_idx}")
            };

            self.load_stream_files(
                bundle.file_list,
                &full_path,
                &scope_path,
                Some(&bundle_ver),
                depth,
                ctx,
                work_queue,
                queued_canonical,
                noexist_files,
            )?;

            if !bundle.is_data_after_bundle {
                break;
            }
            let next_offset = current_offset + bundle.end_position;
            if next_offset >= root_source.len() {
                break;
            }
            let probe_src = root_source.slice_from(next_offset)?;
            let probe = FileReader::new(format!("{full_path}_0x{next_offset:X}"), probe_src)?;
            if probe.file_type != FileType::BundleFile {
                break;
            }
            current_offset = next_offset + probe.reader.position();
            is_multi_bundle = true;
            bundle_idx += 1;
        }
        Ok(())
    }

    fn load_web_file(
        &mut self,
        mut file_reader: FileReader,
        depth: usize,
        ctx: &mut LoadContext,
    ) -> Result<()> {
        if depth > self.options.max_archive_depth {
            return Err(AssetStudioError::InvalidData(format!(
                "archive nesting depth exceeded limit ({}) in WebFile {}",
                self.options.max_archive_depth, file_reader.full_path
            )));
        }
        let full_path = file_reader.full_path.clone();
        let web = WebFile::parse(&mut file_reader.reader)?;
        let mut dummy_files = Vec::new();
        let mut dummy_hash = HashSet::new();
        let mut dummy_noexist = HashSet::new();
        self.load_stream_files(
            web.file_list,
            &full_path,
            &full_path,
            None,
            depth,
            ctx,
            &mut dummy_files,
            &mut dummy_hash,
            &mut dummy_noexist,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn load_stream_files(
        &mut self,
        stream_files: Vec<StreamFile>,
        parent_path: &str,
        scope_path: &str,
        bundle_version: Option<&UnityVersion>,
        depth: usize,
        ctx: &mut LoadContext,
        work_queue: &mut Vec<PendingDiskSource>,
        queued_canonical: &mut HashSet<String>,
        noexist_files: &mut HashSet<String>,
    ) -> Result<()> {
        for sf in stream_files {
            let inner = if sf.path.is_empty() {
                sf.file_name.clone()
            } else {
                sf.path.replace('\\', "/")
            };
            let entry_full = format!("{scope_path}!/{inner}");
            let fr = FileReader::new(entry_full.clone(), sf.source.clone())?;
            match fr.file_type {
                FileType::AssetsFile => {
                    self.load_assets_file(
                        entry_full,
                        Some(parent_path.to_string()),
                        sf.source,
                        bundle_version,
                        true,
                        work_queue,
                        queued_canonical,
                        noexist_files,
                    )?;
                }
                FileType::BundleFile => {
                    self.load_bundle_file(
                        fr,
                        depth + 1,
                        ctx,
                        work_queue,
                        queued_canonical,
                        noexist_files,
                    )?;
                }
                FileType::WebFile => {
                    self.load_web_file(fr, depth + 1, ctx)?;
                }
                FileType::ZipFile | FileType::GZipFile | FileType::BrotliFile => {
                    self.load_file_reader(
                        fr,
                        true,
                        depth + 1,
                        ctx,
                        work_queue,
                        queued_canonical,
                        noexist_files,
                    )?;
                }
                FileType::ResourceFile => {
                    let entry_scope = derive_resource_scope(&entry_full);
                    self.resource_registry
                        .insert_scoped(&entry_scope, sf.file_name, sf.source);
                }
            }
        }
        Ok(())
    }

    fn load_zip_file(
        &mut self,
        file_reader: &mut FileReader,
        depth: usize,
        ctx: &mut LoadContext,
    ) -> Result<()> {
        if depth > self.options.max_archive_depth {
            return Err(AssetStudioError::InvalidData(format!(
                "archive nesting depth exceeded limit ({}) in ZIP {}",
                self.options.max_archive_depth, file_reader.full_path
            )));
        }

        // Check raw ZIP Central Directory for duplicate split filenames before `zip::ZipArchive`
        // deduplicates identical entry names in its internal lookup map.
        check_zip_duplicate_split_entries(
            file_reader.reader.source(),
            &file_reader.full_path,
        )?;

        let cursor = ByteSourceCursor::new(file_reader.reader.source().clone());
        let mut archive = zip::ZipArchive::new(cursor)
            .map_err(|e| AssetStudioError::InvalidData(format!("zip open error: {e}")))?;

        let mut split_groups: BTreeMap<String, Vec<(usize, bool, String, ByteSource)>> =
            BTreeMap::new();
        let mut normal_entries: Vec<(String, ByteSource)> = Vec::new();
        let mut normal_keys: HashSet<String> = HashSet::new();

        for i in 0..archive.len() {
            let mut entry = match archive.by_index(i) {
                Ok(e) => e,
                Err(e) => {
                    let msg = format!(
                        "ZIP entry #{i} open error in {}: {e}",
                        file_reader.full_path
                    );
                    self.logger.error(msg.clone());
                    ctx.load_errors.push(msg);
                    continue;
                }
            };
            if entry.is_dir() {
                continue;
            }
            let name = entry.name().to_string();
            let remaining_budget = ctx.remaining_budget;
            if entry.size() > remaining_budget {
                let msg = format!(
                    "ZIP entry '{}!/{}' declared size {} exceeds remaining decompression budget {}",
                    file_reader.full_path, name, entry.size(), remaining_budget
                );
                self.logger.error(msg.clone());
                return Err(AssetStudioError::InvalidData(msg));
            }
            let mut buf = Vec::with_capacity((entry.size() as usize).min(16 * 1024 * 1024));
            let read_res = (&mut entry)
                .take(remaining_budget.saturating_add(1))
                .read_to_end(&mut buf);
            if let Err(e) = read_res {
                let msg = format!(
                    "ZIP entry read error on '{}!/{}': {e}",
                    file_reader.full_path, name
                );
                self.logger.error(msg.clone());
                ctx.load_errors.push(msg);
                continue;
            }
            if (buf.len() as u64) > remaining_budget {
                let msg = format!(
                    "ZIP entry '{}!/{}' exceeded cumulative decompression limit ({} bytes)",
                    file_reader.full_path, name, self.options.max_decompressed_bytes
                );
                self.logger.error(msg.clone());
                return Err(AssetStudioError::InvalidData(msg));
            }
            ctx.remaining_budget = ctx.remaining_budget.saturating_sub(buf.len() as u64);
            // Parse split suffix BEFORE skipping empty buffers so empty middle split segments
            // behave identically across Disk, Memory, and ZIP!
            if let Some((base, idx, non_canonical)) = parse_split_suffix(&name) {
                let src = ByteSource::from_vec(buf);
                split_groups
                    .entry(base)
                    .or_default()
                    .push((idx, non_canonical, name, src));
            } else if !buf.is_empty() {
                let src = ByteSource::from_vec(buf);
                normal_keys.insert(normalize_canonical_key(&name));
                normal_entries.push((name, src));
            }
        }

        for (base, parts) in split_groups {
            let base_key = normalize_canonical_key(&base);
            if normal_keys.contains(&base_key) {
                self.logger.warn(format!(
                    "ZIP '{}' contains both standalone '{}' and split parts; preferring standalone file.",
                    file_reader.full_path, base
                ));
                continue;
            }
            match assemble_split_sources(&format!("{}!/{base}", file_reader.full_path), parts) {
                Ok(merged) => normal_entries.push((base, merged)),
                Err(e) => {
                    let msg = e.to_string();
                    self.logger.error(msg.clone());
                    ctx.load_errors.push(msg);
                }
            }
        }

        let mut dummy_files = Vec::new();
        let mut dummy_hash = HashSet::new();
        let mut dummy_noexist = HashSet::new();
        for (name, source) in normal_entries {
            let full = format!("{}!/{name}", file_reader.full_path);
            match FileReader::new(full.clone(), source) {
                Ok(fr) => {
                    if let Err(e) = self.load_file_reader(
                        fr,
                        true,
                        depth,
                        ctx,
                        &mut dummy_files,
                        &mut dummy_hash,
                        &mut dummy_noexist,
                    ) {
                        if matches!(e, AssetStudioError::Unsupported(_)) {
                            self.logger.error(format!("{e}"));
                            return Err(e);
                        }
                        let msg = format!("Error loading {full}: {e}");
                        self.logger.error(msg.clone());
                        ctx.load_errors.push(msg);
                    }
                }
                Err(e) => {
                    let msg = format!("Unable to read {full}: {e}");
                    self.logger.error(msg.clone());
                    ctx.load_errors.push(msg);
                }
            }
        }
        Ok(())
    }

    fn read_assets(&mut self) -> Result<()> {
        // Apply auto-detected legacy version (v5/v6) if no custom version was specified
        if self.options.game_specific.custom_unity_version.is_none() {
            if let Some(leg) = &self.auto_legacy_version {
                for sf in &mut self.assets_file_list {
                    if sf.header.version <= SerializedFileFormatVersion::Unknown6 {
                        sf.set_version(leg.clone());
                    }
                }
            }
        }

        // Resolve extracted TypeTrees & Shared SubTrees (Unity 6000.5+ / 6000.7+)
        for sf in &mut self.assets_file_list {
            sf.resolve_extracted_typetrees(&self.resource_registry, self.logger.as_ref());
        }

        // Incremental resource loads can complete previously missing trees.
        // Rebuild the derived indexes along with the re-parsed objects.
        self.objects.clear();
        self.object_order.clear();
        self.game_object_links.clear();
        self.sprite_to_atlas.clear();

        let total_objects: usize = self.assets_file_list.iter().map(|f| f.objects.len()).sum();
        let mut processed = 0usize;

        for file_index in 0..self.assets_file_list.len() {
            let sf = &self.assets_file_list[file_index];
            let full_name = sf.full_name.clone();
            let source_scope = sf.source_scope.clone();
            let assets_dir = sf.assets_dir.clone();
            let source = sf.source.clone();
            let endian = sf.file_endian;
            let format_version = sf.header.version;
            let version = sf.version.clone();
            let platform = sf.target_platform;

            for info in &sf.objects {
                processed += 1;
                if processed % 256 == 0 || processed == total_objects {
                    self.progress
                        .report(processed, total_objects, Some("Reading assets..."));
                }

                // O(1) Arc clone — zero TypeTree duplication across objects
                let serialized_type = info
                    .serialized_type_index
                    .and_then(|idx| sf.types.get(idx).cloned());

                let mut obj_reader = ObjectReader::new(
                    source.clone(),
                    endian,
                    file_index,
                    info,
                    format_version,
                    version.clone(),
                    platform,
                    serialized_type,
                );

                let parsed = ParsedObject::parse(
                    &mut obj_reader,
                    &full_name,
                    &source_scope,
                    &assets_dir,
                    &self.resource_registry,
                    &self.options,
                    self.logger.as_ref(),
                );

                let key = ObjectKey {
                    file_index,
                    path_id: info.path_id,
                };
                self.object_order.push(key);
                self.objects.insert(
                    key,
                    LoadedObject {
                        key,
                        info: info.clone(),
                        class_type: ClassIDType::from_i32(info.class_id),
                        parsed,
                    },
                );
            }
        }

        Ok(())
    }

    fn process_assets(&mut self) {
        let keys: Vec<ObjectKey> = self.object_order.clone();

        // 1. Link GameObject components
        for &key in &keys {
            let Some(obj) = self.objects.get(&key) else {
                continue;
            };
            if let ParsedObject::GameObject(go) = &obj.parsed {
                let mut links = GameObjectLinks::default();
                let comp_ptrs = go.components.clone();
                for ptr in comp_ptrs {
                    if let Some(comp_key) = self.resolve_pptr(key.file_index, ptr) {
                        if let Some(comp_obj) = self.objects.get(&comp_key) {
                            match comp_obj.class_type {
                                ClassIDType::Transform | ClassIDType::RectTransform => {
                                    links.transform = Some(comp_key);
                                }
                                ClassIDType::MeshRenderer => {
                                    links.mesh_renderer = Some(comp_key);
                                }
                                ClassIDType::MeshFilter => {
                                    links.mesh_filter = Some(comp_key);
                                }
                                ClassIDType::SkinnedMeshRenderer => {
                                    links.skinned_mesh_renderer = Some(comp_key);
                                }
                                ClassIDType::Animator => {
                                    links.animator = Some(comp_key);
                                }
                                ClassIDType::Animation => {
                                    links.animation = Some(comp_key);
                                }
                                ClassIDType::MonoBehaviour => {
                                    links.mono_behaviours.push(comp_key);
                                }
                                _ => {}
                            }
                        }
                    }
                }
                self.game_object_links.insert(key, links);
            }
        }

        // 2. Determine a single authoritative SpriteAtlas per Sprite (validating that the atlas
        //    actually contains a usable render-data key and resolvable Texture2D; master ALWAYS
        //    beats variant among usable atlases regardless of load order).
        //    Tuple stored: (atlas_key, is_variant, is_direct)
        let mut candidates: HashMap<ObjectKey, Vec<(ObjectKey, bool, bool)>> = HashMap::new();

        let atlas_has_usable_mapping = |atlas_key: ObjectKey,
                                        atlas: &crate::classes::SpriteAtlas,
                                        sp_rd_key: ([u8; 16], i64)|
         -> bool {
            atlas.render_data_map.iter().any(|(rk, data)| {
                *rk == sp_rd_key
                    && self
                        .resolve_pptr(atlas_key.file_index, data.texture)
                        .and_then(|tk| self.objects.get(&tk))
                        .is_some_and(|o| matches!(o.parsed, ParsedObject::Texture2D(_)))
            })
        };

        for &key in &keys {
            let Some(obj) = self.objects.get(&key) else {
                continue;
            };
            match &obj.parsed {
                ParsedObject::Sprite(sp) => {
                    if let Some(ak) = self.resolve_pptr(key.file_index, sp.sprite_atlas) {
                        if let Some(ParsedObject::SpriteAtlas(atlas)) =
                            self.objects.get(&ak).map(|o| &o.parsed)
                        {
                            if atlas_has_usable_mapping(ak, atlas, sp.render_data_key) {
                                candidates
                                    .entry(key)
                                    .or_default()
                                    .push((ak, atlas.is_variant, true));
                            }
                        }
                    }
                }
                ParsedObject::SpriteAtlas(atlas) => {
                    let is_variant = atlas.is_variant;
                    for &sp_ptr in &atlas.packed_sprites {
                        if let Some(sp_key) = self.resolve_pptr(key.file_index, sp_ptr) {
                            if let Some(ParsedObject::Sprite(sp)) =
                                self.objects.get(&sp_key).map(|o| &o.parsed)
                            {
                                if atlas_has_usable_mapping(key, atlas, sp.render_data_key) {
                                    candidates
                                        .entry(sp_key)
                                        .or_default()
                                        .push((key, is_variant, false));
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
        }

        self.sprite_to_atlas.clear();
        for (sp_key, mut list) in candidates {
            // Sort by:
            //   1. master (!is_variant) before variant (is_variant)
            //   2. direct pointer before reverse-bound within the same tier
            //   3. deterministic ObjectKey ordering
            list.sort_by_key(|&(ak, is_variant, is_direct)| {
                (is_variant, !is_direct, ak.file_index, ak.path_id)
            });
            if let Some(&(best_atlas, _, _)) = list.first() {
                self.sprite_to_atlas.insert(sp_key, best_atlas);
            }
        }
    }

    /// Returns the single authoritative usable `SpriteAtlas` for `sprite_key` (master preferred over variant).
    pub fn resolve_sprite_atlas(&self, sprite_key: ObjectKey) -> Option<ObjectKey> {
        if let Some(&ak) = self.sprite_to_atlas.get(&sprite_key) {
            return Some(ak);
        }
        if let Some(ParsedObject::Sprite(sp)) = self.objects.get(&sprite_key).map(|o| &o.parsed) {
            if let Some(ak) = self.resolve_pptr(sprite_key.file_index, sp.sprite_atlas) {
                if let Some(ParsedObject::SpriteAtlas(atlas)) =
                    self.objects.get(&ak).map(|o| &o.parsed)
                {
                    if atlas.render_data_map.iter().any(|(rk, data)| {
                        *rk == sp.render_data_key
                            && self
                                .resolve_pptr(ak.file_index, data.texture)
                                .and_then(|tk| self.objects.get(&tk))
                                .is_some_and(|o| matches!(o.parsed, ParsedObject::Texture2D(_)))
                    }) {
                        return Some(ak);
                    }
                }
            }
        }
        None
    }

    /// Resolves a `PPtr` relative to `source_file_index` to a loaded `ObjectKey`.
    /// When identically named files exist across directories or archives, prefers the
    /// same archive/directory scope and explicit path suffix before falling back to an
    /// unambiguous filename match.
    pub fn resolve_pptr(&self, source_file_index: usize, ptr: PPtr) -> Option<ObjectKey> {
        if ptr.is_null() {
            return None;
        }
        let target_file_index = if ptr.file_id == 0 {
            source_file_index
        } else {
            let sf = self.assets_file_list.get(source_file_index)?;
            let ext = sf.externals.get((ptr.file_id - 1) as usize)?;
            self.resolve_external_file_index(sf, &ext.path_name, &ext.file_name)?
        };
        let key = ObjectKey {
            file_index: target_file_index,
            path_id: ptr.path_id,
        };
        self.objects.contains_key(&key).then_some(key)
    }

    fn resolve_external_file_index(
        &self,
        source_sf: &SerializedFile,
        ext_path_name: &str,
        ext_file_name: &str,
    ) -> Option<usize> {
        let lower_name = ext_file_name.to_ascii_lowercase();
        let candidates = self.assets_file_candidates.get(&lower_name)?;
        if candidates.len() == 1 {
            return Some(candidates[0]);
        }

        // 1. Same archive / source scope
        let src_scope = normalize_canonical_key(&source_sf.source_scope);
        if !src_scope.is_empty() {
            let same_scope: Vec<usize> = candidates
                .iter()
                .copied()
                .filter(|&idx| {
                    normalize_canonical_key(&self.assets_file_list[idx].source_scope) == src_scope
                })
                .collect();
            if same_scope.len() == 1 {
                return Some(same_scope[0]);
            }
        }

        // 2. Explicit path suffix match (e.g. `archive:/cab-xxx/shared.assets` or `a/shared.assets`)
        let norm_ext_path = ext_path_name
            .replace('\\', "/")
            .trim_start_matches("archive:/")
            .trim_start_matches("library/")
            .trim_start_matches('/')
            .to_ascii_lowercase();
        if norm_ext_path.contains('/') {
            let suffix = format!("/{norm_ext_path}");
            let suffix_matches: Vec<usize> = candidates
                .iter()
                .copied()
                .filter(|&idx| {
                    let cand_full = normalize_canonical_key(&self.assets_file_list[idx].full_name);
                    cand_full == norm_ext_path || cand_full.ends_with(&suffix)
                })
                .collect();
            if suffix_matches.len() == 1 {
                return Some(suffix_matches[0]);
            }
        }

        // 3. Same disk directory
        if !source_sf.assets_dir.as_os_str().is_empty() {
            let src_dir = canonical_disk_key(&source_sf.assets_dir);
            let same_dir: Vec<usize> = candidates
                .iter()
                .copied()
                .filter(|&idx| {
                    !self.assets_file_list[idx].assets_dir.as_os_str().is_empty()
                        && canonical_disk_key(&self.assets_file_list[idx].assets_dir) == src_dir
                })
                .collect();
            if same_dir.len() == 1 {
                return Some(same_dir[0]);
            }
        }

        self.logger.warn(format!(
            "Ambiguous external reference '{ext_path_name}' from '{}': {} files named '{ext_file_name}' are loaded",
            source_sf.full_name,
            candidates.len()
        ));
        None
    }

    pub fn make_object_reader(&self, key: ObjectKey) -> Option<ObjectReader> {
        let obj = self.objects.get(&key)?;
        let sf = self.assets_file_list.get(key.file_index)?;
        let st = obj
            .info
            .serialized_type_index
            .and_then(|idx| sf.types.get(idx).cloned());
        Some(ObjectReader::new(
            sf.source.clone(),
            sf.file_endian,
            key.file_index,
            &obj.info,
            sf.header.version,
            sf.version.clone(),
            sf.target_platform,
            st,
        ))
    }

    pub fn dump_object_text(
        &self,
        key: ObjectKey,
        override_typetree: Option<&TypeTree>,
    ) -> Option<String> {
        let mut reader = self.make_object_reader(key)?;
        let st_holder = reader.serialized_type.clone();
        let tree = match override_typetree {
            Some(t) => t,
            None => st_holder.as_ref()?.type_tree.as_ref()?,
        };
        reader.reset();
        read_type_string(tree, &mut reader.reader, &reader.version).ok()
    }

    pub fn dump_object_json(
        &self,
        key: ObjectKey,
        override_typetree: Option<&TypeTree>,
    ) -> Option<serde_json::Value> {
        let mut reader = self.make_object_reader(key)?;
        let st_holder = reader.serialized_type.clone();
        let tree = match override_typetree {
            Some(t) => t,
            None => st_holder.as_ref()?.type_tree.as_ref()?,
        };
        reader.reset();
        read_type_value(tree, &mut reader.reader, &reader.version).ok()
    }

    /// Unified archive entry extractor for both BundleFile (including multi-bundles) and WebFile.
    /// Preserves sanitized relative internal directory structure (`sf.path`) and prevents traversal.
    pub fn extract_archive_entries(
        &self,
        name: &str,
        source: ByteSource,
    ) -> Result<Vec<ExtractedArchiveEntry>> {
        let mut fr = FileReader::new(name.to_string(), source)?;
        self.extract_archive_entries_from_reader(&mut fr)
    }

    fn extract_archive_entries_from_reader(
        &self,
        fr: &mut FileReader,
    ) -> Result<Vec<ExtractedArchiveEntry>> {
        let mut out = Vec::new();
        match fr.file_type {
            FileType::BundleFile => {
                let root_source = fr.reader.source().clone();
                let mut current_offset = fr.reader.position();
                let mut is_multi = false;
                let mut bundle_idx = 0usize;
                let mut remaining_budget = self.options.max_decompressed_bytes;

                loop {
                    let sub_src = root_source.slice_from(current_offset)?;
                    let mut br = EndianReader::new(sub_src, EndianType::BigEndian);
                    let bundle = BundleFile::parse_with_budget(
                        &mut br,
                        &self.options,
                        self.logger.as_ref(),
                        is_multi,
                        &mut remaining_budget,
                    )?;
                    for sf in bundle.file_list {
                        let raw_rel = if sf.path.is_empty() {
                            sf.file_name.as_str()
                        } else {
                            sf.path.as_str()
                        };
                        let sanitized = sanitize_archive_rel_path(raw_rel)?;
                        let rel = if bundle_idx == 0 {
                            sanitized
                        } else {
                            format!("bundle_{bundle_idx}/{sanitized}")
                        };
                        out.push(ExtractedArchiveEntry {
                            relative_path: rel,
                            source: sf.source,
                        });
                    }
                    if !bundle.is_data_after_bundle {
                        break;
                    }
                    let next_off = current_offset + bundle.end_position;
                    if next_off >= root_source.len() {
                        break;
                    }
                    let probe = FileReader::new(
                        format!("{}_0x{next_off:X}", fr.full_path),
                        root_source.slice_from(next_off)?,
                    )?;
                    if probe.file_type != FileType::BundleFile {
                        break;
                    }
                    current_offset = next_off + probe.reader.position();
                    is_multi = true;
                    bundle_idx += 1;
                }
            }
            FileType::WebFile => {
                let web = WebFile::parse(&mut fr.reader)?;
                for sf in web.file_list {
                    let raw_rel = if sf.path.is_empty() {
                        sf.file_name.as_str()
                    } else {
                        sf.path.as_str()
                    };
                    let sanitized = sanitize_archive_rel_path(raw_rel)?;
                    out.push(ExtractedArchiveEntry {
                        relative_path: sanitized,
                        source: sf.source,
                    });
                }
            }
            _ => {}
        }
        Ok(out)
    }

    /// Extracts/decompresses a bundle or web archive file to `output_dir`, preserving internal
    /// directories, enforcing output directory containment, and skipping existing files by default.
    pub fn extract_archive_file(&self, input_path: &Path, output_dir: &Path) -> Result<usize> {
        let summary = self.extract_archive_file_with_options(input_path, output_dir, false)?;
        Ok(summary.extracted)
    }

    /// Extracts/decompresses a bundle or web archive file to `output_dir` with explicit overwrite control
    /// and detailed `ExtractSummary` counts (`extracted`, `skipped`, `failed`).
    pub fn extract_archive_file_with_options(
        &self,
        input_path: &Path,
        output_dir: &Path,
        overwrite: bool,
    ) -> Result<ExtractSummary> {
        self.extract_archive_file_under_root(input_path, output_dir, Path::new(""), overwrite)
    }

    /// Extracts/decompresses a bundle or web archive file into `user_output_root / dest_subdir_rel`,
    /// validating BOTH the generated destination subdirectory AND every extracted entry strictly
    /// against `canonicalize(user_output_root)` so an existing symlink at `_unpacked` or an
    /// intermediate directory can never redirect extraction outside the user's selected output root.
    pub fn extract_archive_file_under_root(
        &self,
        input_path: &Path,
        user_output_root: &Path,
        dest_subdir_rel: &Path,
        overwrite: bool,
    ) -> Result<ExtractSummary> {
        let mut fr = FileReader::from_path(input_path)?;
        let entries = self.extract_archive_entries_from_reader(&mut fr)?;
        let mut summary = ExtractSummary::default();
        if entries.is_empty() {
            return Ok(summary);
        }

        std::fs::create_dir_all(user_output_root)?;
        let canonical_user_root = std::fs::canonicalize(user_output_root)?;

        // Validate generated destination subdir strictly against user_output_root BEFORE creating it!
        let dest_dir = if dest_subdir_rel.as_os_str().is_empty() {
            canonical_user_root.clone()
        } else {
            let sub_str = dest_subdir_rel.to_string_lossy().replace('\\', "/");
            let candidate = resolve_contained_fs_path(&canonical_user_root, &sub_str)?;
            // Refuse symlink at dest_dir or any existing intermediate component
            if let Ok(meta) = std::fs::symlink_metadata(&candidate) {
                if meta.file_type().is_symlink() {
                    return Err(AssetStudioError::InvalidData(format!(
                        "refusing to extract into symlinked directory '{}'",
                        candidate.display()
                    )));
                }
            }
            std::fs::create_dir_all(&candidate)?;
            let canon_dest = std::fs::canonicalize(&candidate)?;
            if !canon_dest.starts_with(&canonical_user_root) {
                return Err(AssetStudioError::InvalidData(format!(
                    "destination directory '{}' escapes output root '{}'",
                    dest_subdir_rel.display(),
                    user_output_root.display()
                )));
            }
            canon_dest
        };

        let mut written_in_batch: HashSet<String> = HashSet::new();

        for entry in entries {
            let norm_key = entry.relative_path.to_ascii_lowercase();
            let target = match resolve_contained_fs_path(&dest_dir, &entry.relative_path) {
                Ok(p) => p,
                Err(e) => {
                    summary.failed += 1;
                    summary
                        .errors
                        .push(format!("{}: {e}", entry.relative_path));
                    continue;
                }
            };

            if !overwrite && (written_in_batch.contains(&norm_key) || target.exists()) {
                summary.skipped += 1;
                continue;
            }
            if overwrite && written_in_batch.contains(&norm_key) {
                // Same-archive exact duplicate collision: do not inflate extracted count
                summary.skipped += 1;
                continue;
            }

            if let Some(parent) = target.parent() {
                if let Err(e) = std::fs::create_dir_all(parent) {
                    summary.failed += 1;
                    summary
                        .errors
                        .push(format!("{}: {e}", entry.relative_path));
                    continue;
                }
                // Re-verify parent stays inside BOTH dest_dir AND canonical_user_root
                match std::fs::canonicalize(parent) {
                    Ok(canon_parent)
                        if canon_parent.starts_with(&dest_dir)
                            && canon_parent.starts_with(&canonical_user_root) => {}
                    Ok(_) => {
                        summary.failed += 1;
                        summary.errors.push(format!(
                            "{}: resolved directory escapes output root via symlink",
                            entry.relative_path
                        ));
                        continue;
                    }
                    Err(e) => {
                        summary.failed += 1;
                        summary
                            .errors
                            .push(format!("{}: {e}", entry.relative_path));
                        continue;
                    }
                }
            }

            // Refuse to follow symlink at target path
            if let Ok(meta) = std::fs::symlink_metadata(&target) {
                if meta.file_type().is_symlink() {
                    summary.failed += 1;
                    summary.errors.push(format!(
                        "{}: refusing to write through symlink",
                        entry.relative_path
                    ));
                    continue;
                }
            }

            // Stream entry bytes directly to disk in bounded chunks without materializing large entries in RAM!
            let write_res: Result<()> = (|| {
                let mut out_file = if overwrite {
                    std::fs::OpenOptions::new()
                        .write(true)
                        .create(true)
                        .truncate(true)
                        .open(&target)?
                } else {
                    std::fs::OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .open(&target)?
                };
                entry.source.copy_to_writer(&mut out_file)?;
                Ok(())
            })();
            match write_res {
                Ok(()) => {
                    written_in_batch.insert(norm_key);
                    summary.extracted += 1;
                }
                Err(AssetStudioError::Io(ref e))
                    if !overwrite && e.kind() == std::io::ErrorKind::AlreadyExists =>
                {
                    summary.skipped += 1;
                }
                Err(e) => {
                    summary.failed += 1;
                    summary
                        .errors
                        .push(format!("{}: {e}", entry.relative_path));
                }
            }
        }

        Ok(summary)
    }

    /// Extracts/decompresses a bundle or web archive from raw bytes into `(relative_path, bytes)` pairs,
    /// preserving full sanitized internal directory paths (`sf.path`).
    pub fn extract_archive_bytes(&self, name: &str, data: Vec<u8>) -> Result<Vec<(String, Vec<u8>)>> {
        let entries = self.extract_archive_entries(name, ByteSource::from_vec(data))?;
        let mut out = Vec::with_capacity(entries.len());
        let mut seen = HashSet::new();
        for entry in entries {
            let key = entry.relative_path.to_ascii_lowercase();
            if !seen.insert(key) {
                continue;
            }
            let bytes = entry.source.read_all()?;
            out.push((entry.relative_path, bytes));
        }
        Ok(out)
    }
}

/// Validates and normalizes an archive entry relative path (`a/b/file.txt`).
/// Preserves directory hierarchy while rejecting empty paths, absolute roots,
/// Windows drive prefixes, and parent-directory (`..`) traversal components.
pub fn sanitize_archive_rel_path(raw: &str) -> Result<String> {
    let normalized = raw.replace('\\', "/");
    let mut parts = Vec::new();
    for seg in normalized.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            return Err(AssetStudioError::InvalidData(format!(
                "archive entry path contains parent traversal '..': {raw}"
            )));
        }
        if seg.contains('\0') || seg.contains(':') {
            return Err(AssetStudioError::InvalidData(format!(
                "archive entry path contains forbidden characters: {raw}"
            )));
        }
        parts.push(seg);
    }
    if parts.is_empty() {
        return Err(AssetStudioError::InvalidData(format!(
            "archive entry has empty path: {raw}"
        )));
    }
    Ok(parts.join("/"))
}

fn resolve_contained_fs_path(canonical_root: &Path, rel_path: &str) -> Result<PathBuf> {
    let mut cur = canonical_root.to_path_buf();
    for comp in Path::new(rel_path).components() {
        match comp {
            Component::Normal(part) => cur.push(part),
            Component::CurDir => {}
            _ => {
                return Err(AssetStudioError::InvalidData(format!(
                    "disallowed path component in '{rel_path}'"
                )));
            }
        }
    }
    // Check existing ancestor prefix does not escape via symlink
    let mut probe = cur.as_path();
    while !probe.exists() {
        let Some(p) = probe.parent() else { break };
        probe = p;
    }
    if probe.exists() {
        let canon = std::fs::canonicalize(probe)?;
        if !canon.starts_with(canonical_root) {
            return Err(AssetStudioError::InvalidData(format!(
                "target path '{rel_path}' escapes output directory via symlink"
            )));
        }
    }
    Ok(cur)
}

fn collect_files_recursive(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for p in paths {
        if p.is_dir() {
            collect_files_recursive(&p, out);
        } else if p.is_file() {
            out.push(p);
        }
    }
}

/// Parses `.split<N>` suffix. Returns `(base_name, index, is_non_canonical)` where
/// `is_non_canonical` is true for leading-zero forms like `.split01` (distinct from `.split1`).
fn parse_split_suffix(name: &str) -> Option<(String, usize, bool)> {
    let lower = name.to_ascii_lowercase();
    let idx = lower.rfind(".split")?;
    let num_str = &name[idx + 6..];
    if num_str.is_empty() || !num_str.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let num = num_str.parse::<usize>().ok()?;
    let non_canonical = num_str.len() > 1 && num_str.starts_with('0');
    Some((name[..idx].to_string(), num, non_canonical))
}

fn assemble_split_sources(
    base_name: &str,
    mut parts: Vec<(usize, bool, String, ByteSource)>,
) -> Result<ByteSource> {
    if parts.is_empty() {
        return Err(AssetStudioError::InvalidData(format!(
            "no split parts found for '{base_name}'"
        )));
    }
    parts.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.2.cmp(&b.2)));

    let mut seen_indices = HashSet::new();
    for &(idx, non_canonical, ref raw_name, _) in &parts {
        if non_canonical {
            return Err(AssetStudioError::InvalidData(format!(
                "invalid non-canonical split suffix in '{raw_name}' for '{base_name}'"
            )));
        }
        if !seen_indices.insert(idx) {
            return Err(AssetStudioError::InvalidData(format!(
                "duplicate split part .split{idx} for '{base_name}'"
            )));
        }
    }

    if parts[0].0 != 0 {
        return Err(AssetStudioError::InvalidData(format!(
            "split sequence for '{base_name}' is missing starting part .split0 (found .split{})",
            parts[0].0
        )));
    }

    for (expected, &(actual, _, _, _)) in parts.iter().enumerate() {
        if actual != expected {
            return Err(AssetStudioError::InvalidData(format!(
                "incomplete split sequence for '{base_name}': missing .split{expected} (next available is .split{actual})"
            )));
        }
    }

    let sources: Vec<ByteSource> = parts.into_iter().map(|(_, _, _, src)| src).collect();
    ByteSource::concat(sources)
}

fn normalize_canonical_key(raw: &str) -> String {
    raw.replace('\\', "/").to_ascii_lowercase()
}

fn canonical_disk_key(path: &Path) -> String {
    let resolved = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    normalize_canonical_key(&resolved.to_string_lossy())
}

fn derive_resource_scope(full_path: &str) -> String {
    let norm = full_path.replace('\\', "/");
    if let Some(idx) = norm.rfind("!/") {
        let archive = &norm[..idx];
        let inner = norm[idx + 2..].trim_start_matches('/');
        if let Some(slash) = inner.rfind('/') {
            return format!("{archive}!/{}", &inner[..slash]);
        }
        return archive.to_string();
    }
    Path::new(&norm)
        .parent()
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .unwrap_or_default()
}

/// Scans the raw ZIP Central Directory to catch duplicate `.split<N>` entry names even when
/// `zip::ZipArchive`'s internal `HashMap` collapses identical filenames.
fn check_zip_duplicate_split_entries(source: &ByteSource, archive_label: &str) -> Result<()> {
    let total_len = source.len();
    if total_len < 22 {
        return Ok(());
    }
    let tail_len = total_len.min(65557) as usize;
    let tail_start = total_len - tail_len as u64;
    let mut tail = vec![0u8; tail_len];
    source.read_exact_at(tail_start, &mut tail)?;

    // Locate End of Central Directory (PK\x05\x06) from the back
    let mut eocd_rel = None;
    for i in (0..=tail_len.saturating_sub(22)).rev() {
        if &tail[i..i + 4] == b"PK\x05\x06" {
            let comment_len = u16::from_le_bytes([tail[i + 20], tail[i + 21]]) as usize;
            if i + 22 + comment_len == tail_len {
                eocd_rel = Some(i);
                break;
            }
        }
    }
    let Some(eocd_i) = eocd_rel else {
        return Ok(());
    };
    let entries_16 = u16::from_le_bytes(tail[eocd_i + 10..eocd_i + 12].try_into().unwrap());
    let mut cd_size = u32::from_le_bytes(tail[eocd_i + 12..eocd_i + 16].try_into().unwrap()) as u64;
    let mut cd_offset = u32::from_le_bytes(tail[eocd_i + 16..eocd_i + 20].try_into().unwrap()) as u64;

    // Resolve ZIP64 End of Central Directory when any 32-bit/16-bit sentinel is set
    if cd_offset == u32::MAX as u64 || cd_size == u32::MAX as u64 || entries_16 == u16::MAX {
        let eocd_abs = tail_start + eocd_i as u64;
        if eocd_abs >= 20 {
            let mut loc = [0u8; 20];
            if source.read_exact_at(eocd_abs - 20, &mut loc).is_ok() && &loc[0..4] == b"PK\x06\x07" {
                let z64_off = u64::from_le_bytes(loc[8..16].try_into().unwrap());
                let mut z64 = [0u8; 56];
                if z64_off.saturating_add(56) <= total_len
                    && source.read_exact_at(z64_off, &mut z64).is_ok()
                    && &z64[0..4] == b"PK\x06\x06"
                {
                    cd_size = u64::from_le_bytes(z64[40..48].try_into().unwrap());
                    cd_offset = u64::from_le_bytes(z64[48..56].try_into().unwrap());
                }
            }
        }
    }

    if cd_offset.saturating_add(cd_size) > total_len {
        return Ok(());
    }

    // Stream Central Directory entries directly from `source` so even >64 MiB ZIP64
    // central directories are validated without unbounded RAM allocation.
    let cd_end = cd_offset + cd_size;
    let mut pos = cd_offset;
    let mut seen_splits: HashSet<(String, usize)> = HashSet::new();
    let mut hdr = [0u8; 46];
    let mut name_buf = Vec::new();
    while pos + 46 <= cd_end {
        if source.read_exact_at(pos, &mut hdr).is_err() || &hdr[0..4] != b"PK\x01\x02" {
            break;
        }
        let name_len = u16::from_le_bytes([hdr[28], hdr[29]]) as u64;
        let extra_len = u16::from_le_bytes([hdr[30], hdr[31]]) as u64;
        let comment_len = u16::from_le_bytes([hdr[32], hdr[33]]) as u64;
        let name_end = pos + 46 + name_len;
        let next_pos = name_end + extra_len + comment_len;
        if next_pos > cd_end {
            break;
        }
        name_buf.resize(name_len as usize, 0);
        if source.read_exact_at(pos + 46, &mut name_buf).is_err() {
            break;
        }
        let name = String::from_utf8_lossy(&name_buf);
        if let Some((base, idx, _)) = parse_split_suffix(&name) {
            let key = (normalize_canonical_key(&base), idx);
            if !seen_splits.insert(key) {
                return Err(AssetStudioError::InvalidData(format!(
                    "duplicate split part .split{idx} for '{base}' in ZIP '{archive_label}'"
                )));
            }
        }
        pos = next_pos;
    }
    Ok(())
}

fn find_file_in_dir(dir: &Path, target_name: &str) -> Option<PathBuf> {
    if !dir.is_dir() {
        return None;
    }
    let lower = target_name.to_ascii_lowercase();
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
            } else if let Some(n) = path.file_name() {
                if n.to_string_lossy().to_ascii_lowercase() == lower {
                    return Some(path);
                }
            }
        }
    }
    None
}
