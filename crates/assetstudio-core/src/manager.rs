use crate::archive::{BundleFile, StreamFile, WebFile};
use crate::class_id::ClassIDType;
use crate::classes::{ObjectKey, PPtr, ParsedObject};
use crate::error::{AssetStudioError, Result};
use crate::io::byte_source::ByteSourceCursor;
use crate::io::compression::{decompress_brotli, decompress_gzip};
use crate::io::file_reader::{FileReader, FileType};
use crate::io::resource_reader::ResourceRegistry;
use crate::io::{ByteSource, EndianReader, EndianType};
use crate::logger::{NullLogger, NullProgress, SharedLogger, SharedProgress};
use crate::options::{AssetsManagerOptions, GameSpecificOptions};
use crate::serialized::{ObjectInfo, ObjectReader, SerializedFile, SerializedFileFormatVersion};
use crate::typetree::TypeTree;
use crate::typetree::helper::{read_type_string, read_type_value};
use crate::unity_version::UnityVersion;
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};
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

pub struct AssetsManager {
    pub options: AssetsManagerOptions,
    pub assets_file_list: Vec<SerializedFile>,
    pub assets_file_index_map: HashMap<String, usize>,
    pub objects: HashMap<ObjectKey, LoadedObject>,
    pub object_order: Vec<ObjectKey>,
    pub game_object_links: HashMap<ObjectKey, GameObjectLinks>,
    pub sprite_to_atlas: HashMap<ObjectKey, ObjectKey>,
    pub resource_registry: Arc<ResourceRegistry>,
    pub auto_legacy_version: Option<UnityVersion>,
    pub logger: SharedLogger,
    pub progress: SharedProgress,
}

impl Default for AssetsManager {
    fn default() -> Self {
        Self::new()
    }
}

impl AssetsManager {
    pub fn new() -> Self {
        Self {
            options: AssetsManagerOptions::default(),
            assets_file_list: Vec::new(),
            assets_file_index_map: HashMap::new(),
            objects: HashMap::new(),
            object_order: Vec::new(),
            game_object_links: HashMap::new(),
            sprite_to_atlas: HashMap::new(),
            resource_registry: Arc::new(ResourceRegistry::new()),
            auto_legacy_version: None,
            logger: Arc::new(NullLogger),
            progress: Arc::new(NullProgress),
        }
    }

    pub fn clear(&mut self) {
        self.assets_file_list.clear();
        self.assets_file_index_map.clear();
        self.objects.clear();
        self.object_order.clear();
        self.game_object_links.clear();
        self.sprite_to_atlas.clear();
        self.resource_registry.clear();
        self.auto_legacy_version = None;
    }

    /// Loads files, folders, `.split0` sequences, `.asmo` game option files, zip/apk archives,
    /// Unity bundles (including multi-bundles & fake headers), web files, and serialized assets.
    pub fn load_files_and_folders(&mut self, paths: &[PathBuf]) -> Result<()> {
        let mut collected = Vec::new();
        for p in paths {
            if p.is_dir() {
                collect_files_recursive(p, &mut collected);
            } else if p.is_file() {
                collected.push(p.clone());
            }
        }

        // 1. Load any `.asmo` GameSpecificOptions files first (matching AssetStudioMod)
        let mut remaining = Vec::with_capacity(collected.len());
        for p in collected {
            if p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("asmo"))
            {
                match GameSpecificOptions::load_asmo(&p) {
                    Ok(opts) => {
                        self.logger
                            .info(format!("Loaded game options from {}", p.display()));
                        self.options.game_specific = opts;
                    }
                    Err(e) => {
                        self.logger
                            .warn(format!("Failed to load .asmo {}: {e}", p.display()));
                    }
                }
            } else {
                remaining.push(p);
            }
        }

        if remaining.is_empty() {
            return Ok(());
        }

        // 2. Merge `.split0/.split1...` files on disk/in-memory
        let deduped = merge_and_dedup_split_paths(remaining);

        // 3. Dynamic work queue (m_Externals appends discovered dependencies!)
        let mut import_files: Vec<PathBuf> = deduped;
        let mut import_files_hash: HashSet<String> = import_files
            .iter()
            .filter_map(|p| {
                p.file_name()
                    .map(|n| n.to_string_lossy().to_ascii_lowercase())
            })
            .collect();
        let mut noexist_files: HashSet<String> = HashSet::new();

        let mut i = 0;
        while i < import_files.len() {
            let path = import_files[i].clone();
            self.progress.report(
                i + 1,
                import_files.len(),
                Some(&format!("Loading {}", path.display())),
            );
            match FileReader::from_path(&path) {
                Ok(reader) => {
                    if let Err(e) = self.load_file_reader(
                        reader,
                        false,
                        &mut import_files,
                        &mut import_files_hash,
                        &mut noexist_files,
                    ) {
                        if matches!(e, AssetStudioError::Unsupported(_)) {
                            self.logger.error(format!("{e}"));
                            return Err(e);
                        }
                        self.logger
                            .error(format!("Error loading {}: {e}", path.display()));
                    }
                }
                Err(e) => {
                    self.logger
                        .error(format!("Unable to open {}: {e}", path.display()));
                }
            }
            i += 1;
        }

        // 4. Parse all objects and resolve cross-references
        self.read_assets()?;
        self.process_assets();
        Ok(())
    }

    /// Loads directly from an in-memory buffer (very useful for tests & embedded data).
    pub fn load_from_memory(&mut self, name: String, data: Vec<u8>) -> Result<()> {
        let reader = FileReader::new(name, ByteSource::from_vec(data))?;
        let mut import_files = Vec::new();
        let mut import_hash = HashSet::new();
        let mut noexist = HashSet::new();
        self.load_file_reader(
            reader,
            true,
            &mut import_files,
            &mut import_hash,
            &mut noexist,
        )?;
        self.read_assets()?;
        self.process_assets();
        Ok(())
    }

    /// Loads multiple in-memory files (e.g. browser file/folder selection in WebAssembly),
    /// handling `.asmo` options, `.split0/.split1...` merging, `.resS`/`.resource` resolution,
    /// AssetBundles, WebFiles, Zip/APK archives, GZip/Brotli, and cross-file references.
    pub fn load_from_memory_files(&mut self, files: Vec<(String, Vec<u8>)>) -> Result<()> {
        let mut split_groups: HashMap<String, Vec<(usize, Vec<u8>)>> = HashMap::new();
        let mut normal_files: Vec<(String, Vec<u8>)> = Vec::new();

        // 1. Load any `.asmo` GameSpecificOptions files first (matching desktop behavior)
        for (name, data) in files {
            if name.to_ascii_lowercase().ends_with(".asmo") {
                match GameSpecificOptions::load_asmo_bytes(&data) {
                    Ok(opts) => {
                        self.logger.info(format!("Loaded game options from {name}"));
                        self.options.game_specific = opts;
                    }
                    Err(e) => {
                        self.logger
                            .warn(format!("Failed to load .asmo {name}: {e}"));
                    }
                }
                continue;
            }
            if let Some((base, idx)) = parse_split_suffix(&name) {
                split_groups.entry(base).or_default().push((idx, data));
            } else {
                normal_files.push((name, data));
            }
        }

        // 2. Merge `.split0/.split1...` sequences in memory
        for (base, mut parts) in split_groups {
            parts.sort_by_key(|(idx, _)| *idx);
            let total_len: usize = parts.iter().map(|(_, b)| b.len()).sum();
            let mut merged = Vec::with_capacity(total_len);
            for (_, data) in parts {
                merged.extend_from_slice(&data);
            }
            normal_files.push((base, merged));
        }

        if normal_files.is_empty() {
            return Ok(());
        }

        // 3. Load all file readers (resources are registered before objects are read)
        let mut import_files = Vec::new();
        let mut import_hash = HashSet::new();
        let mut noexist = HashSet::new();
        let total = normal_files.len();
        for (i, (name, data)) in normal_files.into_iter().enumerate() {
            self.progress
                .report(i + 1, total, Some(&format!("Loading {name}")));
            match FileReader::new(name.clone(), ByteSource::from_vec(data)) {
                Ok(reader) => {
                    if let Err(e) = self.load_file_reader(
                        reader,
                        true,
                        &mut import_files,
                        &mut import_hash,
                        &mut noexist,
                    ) {
                        if matches!(e, AssetStudioError::Unsupported(_)) {
                            self.logger.error(format!("{e}"));
                            return Err(e);
                        }
                        self.logger.error(format!("Error loading {name}: {e}"));
                    }
                }
                Err(e) => {
                    self.logger.error(format!("Unable to read {name}: {e}"));
                }
            }
        }

        // 4. Parse all objects and resolve cross-references
        self.read_assets()?;
        self.process_assets();
        Ok(())
    }

    fn load_file_reader(
        &mut self,
        mut file_reader: FileReader,
        from_memory_or_zip: bool,
        import_files: &mut Vec<PathBuf>,
        import_files_hash: &mut HashSet<String>,
        noexist_files: &mut HashSet<String>,
    ) -> Result<()> {
        match file_reader.file_type {
            FileType::AssetsFile => {
                self.load_assets_file(
                    file_reader.full_path,
                    None,
                    file_reader.reader.source().clone(),
                    None,
                    from_memory_or_zip,
                    import_files,
                    import_files_hash,
                    noexist_files,
                )?;
            }
            FileType::BundleFile => {
                self.load_bundle_file(file_reader, import_files, import_files_hash, noexist_files)?;
            }
            FileType::WebFile => {
                self.load_web_file(file_reader)?;
            }
            FileType::GZipFile => {
                let raw = file_reader.reader.source().read_all()?;
                match decompress_gzip(&raw) {
                    Ok(decomp) => {
                        let next =
                            FileReader::new(file_reader.full_path, ByteSource::from_vec(decomp))?;
                        self.load_file_reader(
                            next,
                            true,
                            import_files,
                            import_files_hash,
                            noexist_files,
                        )?;
                    }
                    Err(e) => {
                        self.logger.warn(format!(
                            "Failed to decompress GZip {}: {e}",
                            file_reader.file_name
                        ));
                    }
                }
            }
            FileType::BrotliFile => {
                let raw = file_reader.reader.source().read_all()?;
                match decompress_brotli(&raw) {
                    Ok(decomp) => {
                        let next =
                            FileReader::new(file_reader.full_path, ByteSource::from_vec(decomp))?;
                        self.load_file_reader(
                            next,
                            true,
                            import_files,
                            import_files_hash,
                            noexist_files,
                        )?;
                    }
                    Err(e) => {
                        self.logger.warn(format!(
                            "Failed to decompress Brotli {}: {e}",
                            file_reader.file_name
                        ));
                    }
                }
            }
            FileType::ZipFile => {
                self.load_zip_file(&mut file_reader)?;
            }
            FileType::ResourceFile => {
                self.resource_registry
                    .insert(file_reader.file_name, file_reader.reader.source().clone());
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
        import_files: &mut Vec<PathBuf>,
        import_files_hash: &mut HashSet<String>,
        noexist_files: &mut HashSet<String>,
    ) -> Result<()> {
        let file_name = Path::new(&full_name)
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| full_name.clone());
        let key_lower = file_name.to_ascii_lowercase();
        if self.assets_file_index_map.contains_key(&key_lower) {
            return Ok(());
        }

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
                "Unity version is stripped in {file_name}{hint}. Please specify a custom Unity version in Options."
            )));
        }

        if let Some(leg) = &sf.detected_legacy_version {
            if self.auto_legacy_version.is_none() {
                self.auto_legacy_version = Some(leg.clone());
            }
        }

        // Queue external dependencies when loading from disk
        if !from_memory_or_zip {
            let base_dir = sf.assets_dir.clone();
            for ext in &sf.externals {
                let ext_lower = ext.file_name.to_ascii_lowercase();
                if ext_lower.is_empty()
                    || import_files_hash.contains(&ext_lower)
                    || noexist_files.contains(&ext_lower)
                {
                    continue;
                }
                let direct = base_dir.join(&ext.file_name);
                if direct.is_file() {
                    import_files_hash.insert(ext_lower);
                    import_files.push(direct);
                } else if let Some(found) = find_file_in_dir(&base_dir, &ext.file_name) {
                    import_files_hash.insert(ext_lower);
                    import_files.push(found);
                } else {
                    noexist_files.insert(ext_lower);
                }
            }
        }

        let idx = self.assets_file_list.len();
        self.assets_file_index_map.insert(key_lower, idx);
        self.assets_file_list.push(sf);
        Ok(())
    }

    fn load_bundle_file(
        &mut self,
        file_reader: FileReader,
        import_files: &mut Vec<PathBuf>,
        import_files_hash: &mut HashSet<String>,
        noexist_files: &mut HashSet<String>,
    ) -> Result<()> {
        let full_path = file_reader.full_path.clone();
        let root_source = file_reader.reader.source().clone();
        let mut current_offset = file_reader.reader.position();
        let mut is_multi_bundle = false;

        loop {
            let sub_source = root_source.slice_from(current_offset)?;
            let mut br = EndianReader::new(sub_source, EndianType::BigEndian);
            let bundle = BundleFile::parse(
                &mut br,
                &self.options,
                self.logger.as_ref(),
                is_multi_bundle,
            )?;
            let bundle_ver = bundle.header.unity_revision.clone();

            self.load_stream_files(
                bundle.file_list,
                &full_path,
                Some(&bundle_ver),
                import_files,
                import_files_hash,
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
        }
        Ok(())
    }

    fn load_web_file(&mut self, mut file_reader: FileReader) -> Result<()> {
        let full_path = file_reader.full_path.clone();
        let web = WebFile::parse(&mut file_reader.reader)?;
        let mut dummy_files = Vec::new();
        let mut dummy_hash = HashSet::new();
        let mut dummy_noexist = HashSet::new();
        self.load_stream_files(
            web.file_list,
            &full_path,
            None,
            &mut dummy_files,
            &mut dummy_hash,
            &mut dummy_noexist,
        )
    }

    fn load_stream_files(
        &mut self,
        stream_files: Vec<StreamFile>,
        parent_path: &str,
        bundle_version: Option<&UnityVersion>,
        import_files: &mut Vec<PathBuf>,
        import_files_hash: &mut HashSet<String>,
        noexist_files: &mut HashSet<String>,
    ) -> Result<()> {
        let parent_dir = Path::new(parent_path)
            .parent()
            .unwrap_or_else(|| Path::new(""));
        for sf in stream_files {
            let entry_full = parent_dir
                .join(&sf.file_name)
                .to_string_lossy()
                .into_owned();
            let fr = FileReader::new(entry_full.clone(), sf.source.clone())?;
            match fr.file_type {
                FileType::AssetsFile => {
                    self.load_assets_file(
                        entry_full,
                        Some(parent_path.to_string()),
                        sf.source,
                        bundle_version,
                        true,
                        import_files,
                        import_files_hash,
                        noexist_files,
                    )?;
                }
                FileType::BundleFile => {
                    self.load_bundle_file(fr, import_files, import_files_hash, noexist_files)?;
                }
                FileType::WebFile => {
                    self.load_web_file(fr)?;
                }
                _ => {
                    self.resource_registry.insert(sf.file_name, sf.source);
                }
            }
        }
        Ok(())
    }

    fn load_zip_file(&mut self, file_reader: &mut FileReader) -> Result<()> {
        let cursor = ByteSourceCursor::new(file_reader.reader.source().clone());
        let mut archive = zip::ZipArchive::new(cursor)
            .map_err(|e| AssetStudioError::InvalidData(format!("zip open error: {e}")))?;

        let mut split_groups: HashMap<String, Vec<(usize, Vec<u8>)>> = HashMap::new();
        let mut normal_entries: Vec<(String, Vec<u8>)> = Vec::new();

        for i in 0..archive.len() {
            let Ok(mut entry) = archive.by_index(i) else {
                continue;
            };
            if entry.is_dir() || entry.size() == 0 {
                continue;
            }
            let name = entry.name().to_string();
            let mut buf = Vec::with_capacity(entry.size() as usize);
            if entry.read_to_end(&mut buf).is_err() {
                continue;
            }
            if let Some((base, idx)) = parse_split_suffix(&name) {
                split_groups.entry(base).or_default().push((idx, buf));
            } else {
                normal_entries.push((name, buf));
            }
        }

        for (base, mut parts) in split_groups {
            parts.sort_by_key(|(idx, _)| *idx);
            let mut merged = Vec::new();
            for (_, data) in parts {
                merged.extend_from_slice(&data);
            }
            normal_entries.push((base, merged));
        }

        let mut dummy_files = Vec::new();
        let mut dummy_hash = HashSet::new();
        let mut dummy_noexist = HashSet::new();
        for (name, data) in normal_entries {
            let full = format!("{}!/{name}", file_reader.full_path);
            if let Ok(fr) = FileReader::new(full, ByteSource::from_vec(data)) {
                let _ = self.load_file_reader(
                    fr,
                    true,
                    &mut dummy_files,
                    &mut dummy_hash,
                    &mut dummy_noexist,
                );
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

        // 2. Reverse-bind SpriteAtlas -> Sprite (matching AssetStudioMod)
        let mut atlas_bindings: Vec<(ObjectKey, ObjectKey, bool)> = Vec::new();
        for &key in &keys {
            let Some(obj) = self.objects.get(&key) else {
                continue;
            };
            if let ParsedObject::SpriteAtlas(atlas) = &obj.parsed {
                for &sp_ptr in &atlas.packed_sprites {
                    if let Some(sp_key) = self.resolve_pptr(key.file_index, sp_ptr) {
                        atlas_bindings.push((sp_key, key, atlas.is_variant));
                    }
                }
            }
        }

        for (sp_key, atlas_key, _is_variant) in atlas_bindings {
            let should_bind = if let Some(sp_obj) = self.objects.get(&sp_key) {
                if let ParsedObject::Sprite(sp) = &sp_obj.parsed {
                    if sp.sprite_atlas.is_null() {
                        true
                    } else if let Some(existing_key) =
                        self.resolve_pptr(sp_key.file_index, sp.sprite_atlas)
                    {
                        match self.objects.get(&existing_key).map(|o| &o.parsed) {
                            Some(ParsedObject::SpriteAtlas(existing)) => existing.is_variant,
                            _ => true,
                        }
                    } else {
                        true
                    }
                } else {
                    false
                }
            } else {
                false
            };

            if should_bind {
                self.sprite_to_atlas.insert(sp_key, atlas_key);
            }
        }
    }

    /// Resolves a `PPtr` relative to `source_file_index` to a loaded `ObjectKey`.
    pub fn resolve_pptr(&self, source_file_index: usize, ptr: PPtr) -> Option<ObjectKey> {
        if ptr.is_null() {
            return None;
        }
        let target_file_index = if ptr.file_id == 0 {
            source_file_index
        } else {
            let sf = self.assets_file_list.get(source_file_index)?;
            let ext = sf.externals.get((ptr.file_id - 1) as usize)?;
            *self
                .assets_file_index_map
                .get(&ext.file_name.to_ascii_lowercase())?
        };
        let key = ObjectKey {
            file_index: target_file_index,
            path_id: ptr.path_id,
        };
        self.objects.contains_key(&key).then_some(key)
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
        let owned_tree;
        let tree = match override_typetree {
            Some(t) => t,
            None => {
                owned_tree = reader.serialized_type.as_ref()?.type_tree.clone()?;
                &owned_tree
            }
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
        let owned_tree;
        let tree = match override_typetree {
            Some(t) => t,
            None => {
                owned_tree = reader.serialized_type.as_ref()?.type_tree.clone()?;
                &owned_tree
            }
        };
        reader.reset();
        read_type_value(tree, &mut reader.reader, &reader.version).ok()
    }

    /// Extracts/decompresses bundle or web archive files to `output_dir` (File -> Extract file/folder).
    pub fn extract_archive_file(&self, input_path: &Path, output_dir: &Path) -> Result<usize> {
        let mut fr = FileReader::from_path(input_path)?;
        let mut count = 0usize;

        match fr.file_type {
            FileType::BundleFile => {
                let root_source = fr.reader.source().clone();
                let mut current_offset = fr.reader.position();
                let mut is_multi = false;
                let mut bundle_idx = 0usize;

                loop {
                    let sub_src = root_source.slice_from(current_offset)?;
                    let mut br = EndianReader::new(sub_src, EndianType::BigEndian);
                    let bundle =
                        BundleFile::parse(&mut br, &self.options, self.logger.as_ref(), is_multi)?;
                    let base_out = if bundle_idx == 0 {
                        output_dir.to_path_buf()
                    } else {
                        output_dir.join(format!("bundle_{bundle_idx}"))
                    };
                    std::fs::create_dir_all(&base_out)?;
                    for sf in bundle.file_list {
                        let out_file = base_out.join(&sf.file_name);
                        let bytes = sf.source.read_all()?;
                        std::fs::write(out_file, bytes)?;
                        count += 1;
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
                std::fs::create_dir_all(output_dir)?;
                for sf in web.file_list {
                    let out_file = output_dir.join(&sf.file_name);
                    let bytes = sf.source.read_all()?;
                    std::fs::write(out_file, bytes)?;
                    count += 1;
                }
            }
            _ => {}
        }

        Ok(count)
    }

    /// Extracts/decompresses a bundle or web archive from raw bytes into `(relative_path, bytes)` pairs.
    pub fn extract_archive_bytes(&self, name: &str, data: Vec<u8>) -> Result<Vec<(String, Vec<u8>)>> {
        let mut fr = FileReader::new(name.to_string(), ByteSource::from_vec(data))?;
        let mut out = Vec::new();

        match fr.file_type {
            FileType::BundleFile => {
                let root_source = fr.reader.source().clone();
                let mut current_offset = fr.reader.position();
                let mut is_multi = false;
                let mut bundle_idx = 0usize;

                loop {
                    let sub_src = root_source.slice_from(current_offset)?;
                    let mut br = EndianReader::new(sub_src, EndianType::BigEndian);
                    let bundle =
                        BundleFile::parse(&mut br, &self.options, self.logger.as_ref(), is_multi)?;
                    for sf in bundle.file_list {
                        let rel = if bundle_idx == 0 {
                            sf.file_name
                        } else {
                            format!("bundle_{bundle_idx}/{}", sf.file_name)
                        };
                        let bytes = sf.source.read_all()?;
                        out.push((rel, bytes));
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
                    let bytes = sf.source.read_all()?;
                    out.push((sf.file_name, bytes));
                }
            }
            _ => {}
        }

        Ok(out)
    }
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

fn parse_split_suffix(name: &str) -> Option<(String, usize)> {
    let idx = name.rfind(".split")?;
    let num_str = &name[idx + 6..];
    let num = num_str.parse::<usize>().ok()?;
    Some((name[..idx].to_string(), num))
}

fn merge_and_dedup_split_paths(paths: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();

    for p in paths {
        let p_str = p.to_string_lossy().to_string();
        if let Some((base_str, _)) = parse_split_suffix(&p_str) {
            let base_path = PathBuf::from(&base_str);
            if !base_path.exists() {
                // Merge .split0, .split1, ...
                let mut merged = Vec::new();
                let mut i = 0usize;
                loop {
                    let part = PathBuf::from(format!("{base_str}.split{i}"));
                    if !part.is_file() {
                        break;
                    }
                    if let Ok(bytes) = std::fs::read(&part) {
                        merged.extend_from_slice(&bytes);
                    }
                    i += 1;
                }
                if !merged.is_empty() {
                    let _ = std::fs::write(&base_path, merged);
                }
            }
            if base_path.exists() && seen.insert(base_str) {
                out.push(base_path);
            }
        } else if seen.insert(p_str) {
            out.push(p);
        }
    }

    out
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
        for e in entries.flatten() {
            let path = e.path();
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
