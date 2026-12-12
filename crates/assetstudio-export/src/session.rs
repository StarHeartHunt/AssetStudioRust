use crate::assembly::AssemblyLoader;
use crate::audio::{AudioInfo, extract_audio_clip, probe_audio_clip};
use crate::exporter::{
    ExportItemRef, ExportMode, ExportOptions, ExportSummary, build_assets_xml, export_assets,
    export_assets_with_sink, export_assets_xml, export_game_objects_merge,
    export_game_objects_merge_with_sink, export_game_objects_split,
    export_game_objects_split_with_sink, resolve_monobehaviour_typetree,
};
use crate::live2d::{
    CubismMocInfo, export_live2d_model, export_live2d_model_with_sink, try_parse_cubism_moc,
};
use crate::mesh_obj::{MeshPreviewData, build_mesh_preview};
use crate::model::ModelConverter;
use crate::shader::{SpirvDecompileTarget, convert_shader_with_target};
use crate::sink::{ExportSink, FsSink, MemorySink};
use crate::sprite::{
    SpriteMaskMode, add_preview_border, get_sprite_info, render_sprite,
};
use crate::texture::{
    ImageFormat, TextureInfo, apply_channel_mask, decode_texture2d, encode_image,
};
use assetstudio_core::class_id::ClassIDType;
use assetstudio_core::classes::{ObjectKey, ParsedObject};
use assetstudio_core::logger::{LogEntry, LogLevel, Logger, ProgressReporter};
use assetstudio_core::options::AssetsManagerOptions;
use assetstudio_core::{AssetStudioError, AssetsManager, Result};
use parking_lot::Mutex;
use regex::RegexBuilder;
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FilterMode {
    Include = 0,
    Exclude = 1,
    RegexName = 2,
    RegexContainer = 3,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SortColumn {
    Name = 0,
    Container = 1,
    Type = 2,
    PathId = 3,
    Size = 4,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AssetListQuery {
    pub search_text: String,
    pub filter_mode: FilterMode,
    pub selected_types: Vec<String>,
    pub sort_column: Option<SortColumn>,
    pub reverse_sort: bool,
}

impl Default for AssetListQuery {
    fn default() -> Self {
        Self {
            search_text: String::new(),
            filter_mode: FilterMode::Include,
            selected_types: Vec::new(),
            sort_column: None,
            reverse_sort: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AssetItemDto {
    pub id: usize,
    pub file_index: usize,
    pub path_id: i64,
    pub name: String,
    pub container: String,
    pub type_string: String,
    pub class_id: i32,
    pub full_size: u64,
    pub source_file: String,
    pub original_path: Option<String>,
    pub tree_node_id: Option<usize>,
    pub tree_node_path: String,
    pub is_live2d_model: bool,
    pub array_layer: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SceneTreeNodeDto {
    pub id: usize,
    pub parent_id: Option<usize>,
    pub name: String,
    pub full_path: String,
    pub file_index: usize,
    pub game_object_path_id: Option<i64>,
    pub has_mesh: bool,
    pub children: Vec<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClassStructureDto {
    pub id: usize,
    pub unity_version: String,
    pub type_id: i32,
    pub type_name: String,
    pub structure: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionOverview {
    pub product_name: String,
    pub unity_version: String,
    pub target_platform: String,
    pub is_tuanjie: bool,
    pub file_count: usize,
    pub asset_count: usize,
    pub available_types: Vec<String>,
    pub has_live2d_models: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum PreviewPayload {
    None {
        message: String,
        info_lines: Vec<String>,
    },
    Image {
        png_base64: String,
        width: u32,
        height: u32,
        info_lines: Vec<String>,
        status_hint: String,
        is_sprite: bool,
        has_alpha_mask: bool,
        parent_texture_asset_id: Option<usize>,
    },
    Mesh {
        mesh: MeshPreviewData,
        info_lines: Vec<String>,
    },
    Audio {
        audio_base64: String,
        mime_type: String,
        info: AudioInfo,
        info_lines: Vec<String>,
    },
    Text {
        content: String,
        language: String,
        info_lines: Vec<String>,
    },
    Font {
        font_base64: String,
        format: String,
        name: String,
    },
    Live2D {
        info: CubismMocInfo,
        info_lines: Vec<String>,
    },
}

struct CollectingLogger {
    entries: Mutex<Vec<LogEntry>>,
    on_log: Mutex<Option<Box<dyn Fn(&LogEntry) + Send + Sync>>>,
}

impl CollectingLogger {
    fn new() -> Self {
        Self {
            entries: Mutex::new(Vec::new()),
            on_log: Mutex::new(None),
        }
    }
}

impl Logger for CollectingLogger {
    fn log(&self, level: LogLevel, message: String) {
        let entry = LogEntry { level, message };
        if let Some(cb) = self.on_log.lock().as_ref() {
            cb(&entry);
        }
        let mut logs = self.entries.lock();
        if logs.len() >= 10_000 {
            logs.drain(0..2_000);
        }
        logs.push(entry);
    }
}

struct CallbackProgress {
    on_progress: Mutex<Option<Box<dyn Fn(usize, usize, Option<&str>) + Send + Sync>>>,
}

impl CallbackProgress {
    fn new() -> Self {
        Self {
            on_progress: Mutex::new(None),
        }
    }
}

impl ProgressReporter for CallbackProgress {
    fn report(&self, current: usize, total: usize, message: Option<&str>) {
        if let Some(cb) = self.on_progress.lock().as_ref() {
            cb(current, total, message);
        }
    }
}

/// High-level studio session powering both Electron N-API and CLI.
pub struct StudioSession {
    pub manager: AssetsManager,
    pub assembly_loader: AssemblyLoader,
    pub display_all: bool,
    pub build_tree_structure: bool,
    pub export_options: ExportOptions,
    pub assets: Vec<AssetItemDto>,
    pub export_refs: Vec<ExportItemRef>,
    pub scene_nodes: Vec<SceneTreeNodeDto>,
    pub scene_roots: Vec<usize>,
    pub class_structures: Vec<ClassStructureDto>,
    pub container_map: HashMap<ObjectKey, String>,
    pub live2d_models: HashMap<ObjectKey, CubismMocInfo>,
    pub overview: SessionOverview,
    logger: Arc<CollectingLogger>,
    progress: Arc<CallbackProgress>,
}

impl Default for StudioSession {
    fn default() -> Self {
        Self::new()
    }
}

impl StudioSession {
    pub fn new() -> Self {
        let logger = Arc::new(CollectingLogger::new());
        let progress = Arc::new(CallbackProgress::new());
        let mut manager = AssetsManager::new();
        manager.logger = logger.clone();
        manager.progress = progress.clone();
        Self {
            manager,
            assembly_loader: AssemblyLoader::new(),
            display_all: false,
            build_tree_structure: true,
            export_options: ExportOptions::default(),
            assets: Vec::new(),
            export_refs: Vec::new(),
            scene_nodes: Vec::new(),
            scene_roots: Vec::new(),
            class_structures: Vec::new(),
            container_map: HashMap::new(),
            live2d_models: HashMap::new(),
            overview: SessionOverview {
                product_name: String::new(),
                unity_version: String::new(),
                target_platform: String::new(),
                is_tuanjie: false,
                file_count: 0,
                asset_count: 0,
                available_types: Vec::new(),
                has_live2d_models: false,
            },
            logger,
            progress,
        }
    }

    pub fn set_log_callback(&self, cb: Option<Box<dyn Fn(&LogEntry) + Send + Sync>>) {
        *self.logger.on_log.lock() = cb;
    }

    pub fn set_progress_callback(
        &self,
        cb: Option<Box<dyn Fn(usize, usize, Option<&str>) + Send + Sync>>,
    ) {
        *self.progress.on_progress.lock() = cb;
    }

    pub fn take_logs(&self) -> Vec<LogEntry> {
        self.logger.entries.lock().clone()
    }

    pub fn clear_logs(&self) {
        self.logger.entries.lock().clear();
    }

    pub fn set_manager_options(&mut self, opts: AssetsManagerOptions) {
        self.manager.options = opts;
    }

    pub fn clear(&mut self) {
        self.manager.clear();
        self.assets.clear();
        self.export_refs.clear();
        self.scene_nodes.clear();
        self.scene_roots.clear();
        self.class_structures.clear();
        self.container_map.clear();
        self.live2d_models.clear();
        self.overview = SessionOverview {
            product_name: String::new(),
            unity_version: String::new(),
            target_platform: String::new(),
            is_tuanjie: false,
            file_count: 0,
            asset_count: 0,
            available_types: Vec::new(),
            has_live2d_models: false,
        };
    }

    pub fn load_paths(&mut self, paths: &[PathBuf]) -> Result<SessionOverview> {
        self.clear();
        self.manager.load_files_and_folders(paths)?;
        self.build_asset_data();
        Ok(self.overview.clone())
    }

    pub fn load_from_memory(&mut self, name: String, data: Vec<u8>) -> Result<SessionOverview> {
        self.clear();
        self.manager.load_from_memory(name, data)?;
        self.build_asset_data();
        Ok(self.overview.clone())
    }

    pub fn load_from_memory_files(
        &mut self,
        files: Vec<(String, Vec<u8>)>,
    ) -> Result<SessionOverview> {
        self.clear();
        self.manager.load_from_memory_files(files)?;
        self.build_asset_data();
        Ok(self.overview.clone())
    }

    pub fn build_asset_data(&mut self) {
        self.assets.clear();
        self.export_refs.clear();
        self.scene_nodes.clear();
        self.scene_roots.clear();
        self.class_structures.clear();
        self.container_map.clear();
        self.live2d_models.clear();

        // 1. Collect Container mappings from AssetBundle & ResourceManager + ProductName
        let mut product_name = String::new();
        for &key in &self.manager.object_order {
            let Some(obj) = self.manager.objects.get(&key) else {
                continue;
            };
            match &obj.parsed {
                ParsedObject::AssetBundle(ab) => {
                    for (cpath, info) in &ab.container {
                        if let Some(target_key) = self.manager.resolve_pptr(key.file_index, info.asset)
                        {
                            self.container_map
                                .entry(target_key)
                                .or_insert_with(|| cpath.clone());
                        }
                    }
                }
                ParsedObject::ResourceManager(rm) => {
                    for (cpath, ptr) in &rm.container {
                        if let Some(target_key) = self.manager.resolve_pptr(key.file_index, *ptr) {
                            self.container_map
                                .entry(target_key)
                                .or_insert_with(|| cpath.clone());
                        }
                    }
                }
                ParsedObject::PlayerSettings(ps) if product_name.is_empty() => {
                    product_name = ps.product_name.clone();
                }
                _ => {}
            }
        }

        // 2. Build Scene Hierarchy tree (if enabled)
        let mut go_to_node: HashMap<ObjectKey, (usize, String)> = HashMap::new();
        if self.build_tree_structure {
            self.build_scene_hierarchy(&mut go_to_node);
        }

        // 3. Build AssetItem list & detect Live2D models
        let mut unique_counter = 0usize;
        let mut type_set: HashSet<String> = HashSet::new();

        for &key in &self.manager.object_order {
            let Some(obj) = self.manager.objects.get(&key) else {
                continue;
            };
            let include = self.display_all || obj.class_type.is_default_exportable();
            if !include {
                continue;
            }

            let sf = &self.manager.assets_file_list[key.file_index];
            let container = self.container_map.get(&key).cloned().unwrap_or_default();

            let mut is_l2d = false;
            if obj.class_type == ClassIDType::MonoBehaviour {
                if let Some(parsed_moc) = try_parse_cubism_moc(&self.manager, key, &container) {
                    is_l2d = true;
                    self.live2d_models.insert(key, parsed_moc.info);
                }
            }

            // Resolve display name matching AssetStudioMod `BuildAssetData`
            let mut display_name = match &obj.parsed {
                ParsedObject::Animator(anim) => self
                    .manager
                    .resolve_pptr(key.file_index, anim.game_object)
                    .and_then(|gk| self.manager.objects.get(&gk))
                    .and_then(|o| o.parsed.name())
                    .unwrap_or("")
                    .to_string(),
                ParsedObject::MonoBehaviour(mb) => {
                    if !mb.name.is_empty() {
                        mb.name.clone()
                    } else {
                        self.manager
                            .resolve_pptr(key.file_index, mb.script)
                            .and_then(|sk| match self.manager.objects.get(&sk).map(|o| &o.parsed) {
                                Some(ParsedObject::MonoScript(ms)) => Some(ms.class_name.clone()),
                                _ => None,
                            })
                            .unwrap_or_default()
                    }
                }
                other => other.name().unwrap_or("").to_string(),
            };

            let type_str = obj.class_type.as_str().to_string();
            unique_counter += 1;
            if display_name.is_empty() {
                display_name = format!("{type_str} #{unique_counter}");
            }

            // Find associated Scene TreeNode (for GameObjects, Components, Animators, MonoBehaviours)
            let associated_go = match &obj.parsed {
                ParsedObject::GameObject(_) => Some(key),
                ParsedObject::Animator(a) => self.manager.resolve_pptr(key.file_index, a.game_object),
                ParsedObject::MonoBehaviour(mb) => {
                    self.manager.resolve_pptr(key.file_index, mb.game_object)
                }
                ParsedObject::Transform(t) | ParsedObject::RectTransform(t) => {
                    self.manager.resolve_pptr(key.file_index, t.game_object)
                }
                ParsedObject::MeshFilter(mf) => {
                    self.manager.resolve_pptr(key.file_index, mf.game_object)
                }
                ParsedObject::MeshRenderer(mr) => {
                    self.manager.resolve_pptr(key.file_index, mr.renderer.game_object)
                }
                ParsedObject::SkinnedMeshRenderer(smr) => {
                    self.manager.resolve_pptr(key.file_index, smr.renderer.game_object)
                }
                _ => None,
            };
            let (tree_node_id, tree_node_path) = associated_go
                .and_then(|gk| go_to_node.get(&gk))
                .map(|(nid, path)| (Some(*nid), path.clone()))
                .unwrap_or((None, String::new()));

            let full_size = obj.info.byte_size as u64 + obj.parsed.streamed_size();
            let id = self.assets.len();
            type_set.insert(type_str.clone());

            self.assets.push(AssetItemDto {
                id,
                file_index: key.file_index,
                path_id: key.path_id,
                name: display_name.clone(),
                container: container.clone(),
                type_string: type_str.clone(),
                class_id: obj.class_type as i32,
                full_size,
                source_file: sf.file_name.clone(),
                original_path: sf.original_path.clone().or_else(|| Some(sf.full_name.clone())),
                tree_node_id,
                tree_node_path: tree_node_path.clone(),
                is_live2d_model: is_l2d,
                array_layer: None,
            });
            self.export_refs.push(ExportItemRef {
                id,
                key,
                array_layer: None,
                name: display_name,
                container: container.clone(),
                type_string: type_str,
                class_type: obj.class_type,
                source_file_name: sf.file_name.clone(),
                tree_node_path: tree_node_path.clone(),
                full_size,
            });

            // Synthesize Texture2DArrayImage entries for each layer (AssetStudioMod feature!)
            if let ParsedObject::Texture2DArray(arr) = &obj.parsed {
                let slice_sz = if arr.depth > 0 {
                    (arr.data_size as u64) / (arr.depth as u64)
                } else {
                    0
                };
                for layer in 0..arr.depth.max(0) as usize {
                    let lid = self.assets.len();
                    let lname = format!("{}_{}", arr.name, layer + 1);
                    let ltype = ClassIDType::Texture2DArrayImage.as_str().to_string();
                    type_set.insert(ltype.clone());
                    self.assets.push(AssetItemDto {
                        id: lid,
                        file_index: key.file_index,
                        path_id: key.path_id,
                        name: lname.clone(),
                        container: container.clone(),
                        type_string: ltype.clone(),
                        class_id: ClassIDType::Texture2DArrayImage as i32,
                        full_size: slice_sz,
                        source_file: sf.file_name.clone(),
                        original_path: sf
                            .original_path
                            .clone()
                            .or_else(|| Some(sf.full_name.clone())),
                        tree_node_id: None,
                        tree_node_path: String::new(),
                        is_live2d_model: false,
                        array_layer: Some(layer),
                    });
                    self.export_refs.push(ExportItemRef {
                        id: lid,
                        key,
                        array_layer: Some(layer),
                        name: lname,
                        container: container.clone(),
                        type_string: ltype,
                        class_type: ClassIDType::Texture2DArrayImage,
                        source_file_name: sf.file_name.clone(),
                        tree_node_path: String::new(),
                        full_size: slice_sz,
                    });
                }
            }
        }

        // 4. Build Asset Classes / TypeTree list grouped by Unity version
        let mut class_map: BTreeMap<(String, i32), (String, String)> = BTreeMap::new();
        for sf in &self.manager.assets_file_list {
            let ver = sf.version.full_version.clone();
            for st in &sf.types {
                let Some(tt) = &st.type_tree else { continue };
                let Some(root) = tt.nodes.first() else {
                    continue;
                };
                let type_id = if st.script_type_index >= 0 {
                    -1 - st.script_type_index as i32
                } else {
                    st.class_id
                };
                let label = format!("{} {}", root.type_name, root.name);
                class_map
                    .entry((ver.clone(), type_id))
                    .or_insert_with(|| (label, tt.format_structure()));
            }
        }
        for ((ver, type_id), (type_name, structure)) in class_map {
            let cid = self.class_structures.len();
            self.class_structures.push(ClassStructureDto {
                id: cid,
                unity_version: ver,
                type_id,
                type_name,
                structure,
            });
        }

        // 5. Build overview metadata
        let mut available_types: Vec<String> = type_set.into_iter().collect();
        available_types.sort();
        if !self.live2d_models.is_empty() {
            available_types.push("MonoBehaviour (Live2D Model)".to_string());
        }

        let first_sf = self.manager.assets_file_list.first();
        self.overview = SessionOverview {
            product_name: if product_name.is_empty() {
                "no productName".to_string()
            } else {
                product_name
            },
            unity_version: first_sf
                .map(|f| f.version.full_version.clone())
                .unwrap_or_default(),
            target_platform: first_sf
                .map(|f| f.target_platform_name.clone())
                .unwrap_or_default(),
            is_tuanjie: first_sf.is_some_and(|f| f.version.is_tuanjie()),
            file_count: self.manager.assets_file_list.len(),
            asset_count: self.assets.len(),
            available_types,
            has_live2d_models: !self.live2d_models.is_empty(),
        };
    }

    fn build_scene_hierarchy(&mut self, go_to_node: &mut HashMap<ObjectKey, (usize, String)>) {
        // Create one root node per SerializedFile
        let mut file_root_ids = Vec::with_capacity(self.manager.assets_file_list.len());
        for (fi, sf) in self.manager.assets_file_list.iter().enumerate() {
            let nid = self.scene_nodes.len();
            self.scene_nodes.push(SceneTreeNodeDto {
                id: nid,
                parent_id: None,
                name: sf.file_name.clone(),
                full_path: sf.file_name.clone(),
                file_index: fi,
                game_object_path_id: None,
                has_mesh: false,
                children: Vec::new(),
            });
            self.scene_roots.push(nid);
            file_root_ids.push(nid);
        }

        // Map every GameObject -> its node id first
        let mut go_node_ids: HashMap<ObjectKey, usize> = HashMap::new();
        for &key in &self.manager.object_order {
            if let Some(ParsedObject::GameObject(go)) =
                self.manager.objects.get(&key).map(|o| &o.parsed)
            {
                let has_mesh = self.manager.game_object_links.get(&key).is_some_and(|l| {
                    l.mesh_filter.is_some() || l.skinned_mesh_renderer.is_some()
                });
                let nid = self.scene_nodes.len();
                self.scene_nodes.push(SceneTreeNodeDto {
                    id: nid,
                    parent_id: None,
                    name: go.name.clone(),
                    full_path: go.name.clone(),
                    file_index: key.file_index,
                    game_object_path_id: Some(key.path_id),
                    has_mesh,
                    children: Vec::new(),
                });
                go_node_ids.insert(key, nid);
            }
        }

        // Parent each GameObject via its Transform.m_Father
        for (&go_key, &nid) in &go_node_ids {
            let father_go_key = self
                .manager
                .game_object_links
                .get(&go_key)
                .and_then(|l| l.transform)
                .and_then(|tk| match self.manager.objects.get(&tk).map(|o| &o.parsed) {
                    Some(ParsedObject::Transform(t) | ParsedObject::RectTransform(t)) => {
                        self.manager.resolve_pptr(tk.file_index, t.father)
                    }
                    _ => None,
                })
                .and_then(|ftk| match self.manager.objects.get(&ftk).map(|o| &o.parsed) {
                    Some(ParsedObject::Transform(t) | ParsedObject::RectTransform(t)) => {
                        self.manager.resolve_pptr(ftk.file_index, t.game_object)
                    }
                    _ => None,
                });

            let parent_nid = father_go_key
                .and_then(|fk| go_node_ids.get(&fk).copied())
                .filter(|&pid| pid != nid)
                .unwrap_or(file_root_ids[go_key.file_index]);

            self.scene_nodes[nid].parent_id = Some(parent_nid);
            self.scene_nodes[parent_nid].children.push(nid);
        }

        // Compute full paths & propagate has_mesh upward
        let roots = self.scene_roots.clone();
        for r in roots {
            self.finalize_scene_node(r, "", go_to_node);
        }
    }

    fn finalize_scene_node(
        &mut self,
        nid: usize,
        parent_path: &str,
        go_to_node: &mut HashMap<ObjectKey, (usize, String)>,
    ) -> bool {
        let name = self.scene_nodes[nid].name.clone();
        let full_path = if parent_path.is_empty() {
            name
        } else {
            format!("{parent_path}/{name}")
        };
        self.scene_nodes[nid].full_path = full_path.clone();

        if let Some(pid) = self.scene_nodes[nid].game_object_path_id {
            go_to_node.insert(
                ObjectKey {
                    file_index: self.scene_nodes[nid].file_index,
                    path_id: pid,
                },
                (nid, full_path.clone()),
            );
        }

        let children = self.scene_nodes[nid].children.clone();
        let mut any_mesh = self.scene_nodes[nid].has_mesh;
        for ch in children {
            if self.finalize_scene_node(ch, &full_path, go_to_node) {
                any_mesh = true;
            }
        }
        self.scene_nodes[nid].has_mesh = any_mesh;
        any_mesh
    }

    /// Queries, filters, and sorts the asset list with AssetStudioMod semantics (Alphanum sort, regex/exclude modes).
    pub fn query_assets(&self, query: &AssetListQuery) -> Result<Vec<usize>> {
        let type_filter_active = !query.selected_types.is_empty()
            && !query.selected_types.iter().any(|t| t == "All");
        let type_set: HashSet<&str> = query.selected_types.iter().map(String::as_str).collect();
        let filter_l2d = type_set.contains("MonoBehaviour (Live2D Model)");

        let search = query.search_text.trim();
        let search_lower = search.to_ascii_lowercase();
        let compiled_regex = if !search.is_empty()
            && matches!(
                query.filter_mode,
                FilterMode::RegexName | FilterMode::RegexContainer
            ) {
            Some(
                RegexBuilder::new(search)
                    .case_insensitive(true)
                    .dot_matches_new_line(true)
                    .build()
                    .map_err(|e| AssetStudioError::InvalidData(format!("Invalid regex: {e}")))?,
            )
        } else {
            None
        };

        let mut indices: Vec<usize> = self
            .assets
            .iter()
            .enumerate()
            .filter(|(_, a)| {
                if type_filter_active {
                    let type_ok = type_set.contains(a.type_string.as_str())
                        || (filter_l2d && a.is_live2d_model);
                    if !type_ok {
                        return false;
                    }
                }
                if search.is_empty() {
                    return true;
                }
                match query.filter_mode {
                    FilterMode::Include => {
                        a.name.to_ascii_lowercase().contains(&search_lower)
                            || a.container.to_ascii_lowercase().contains(&search_lower)
                            || a.path_id.to_string().contains(&search_lower)
                    }
                    FilterMode::Exclude => {
                        !a.name.to_ascii_lowercase().contains(&search_lower)
                            && !a.container.to_ascii_lowercase().contains(&search_lower)
                            && !a.path_id.to_string().contains(&search_lower)
                    }
                    FilterMode::RegexName => compiled_regex
                        .as_ref()
                        .is_some_and(|re| re.is_match(&a.name)),
                    FilterMode::RegexContainer => compiled_regex
                        .as_ref()
                        .is_some_and(|re| re.is_match(&a.container)),
                }
            })
            .map(|(i, _)| i)
            .collect();

        if let Some(col) = query.sort_column {
            indices.sort_by(|&ia, &ib| {
                let a = &self.assets[ia];
                let b = &self.assets[ib];
                let ord = match col {
                    SortColumn::Name => alphanum_cmp(&a.name, &b.name),
                    SortColumn::Container => a
                        .container
                        .to_ascii_lowercase()
                        .cmp(&b.container.to_ascii_lowercase()),
                    SortColumn::Type => a
                        .type_string
                        .to_ascii_lowercase()
                        .cmp(&b.type_string.to_ascii_lowercase()),
                    SortColumn::PathId => a.path_id.cmp(&b.path_id),
                    SortColumn::Size => a.full_size.cmp(&b.full_size),
                };
                if query.reverse_sort {
                    ord.reverse()
                } else {
                    ord
                }
            });
        }

        Ok(indices)
    }

    /// Generates rich preview data for any asset ID (Texture/Sprite/Mesh/Audio/Text/Shader/Font/MonoBehaviour/Live2D).
    #[allow(clippy::too_many_arguments)]
    pub fn get_asset_preview(
        &self,
        asset_id: usize,
        channels: [bool; 4],
        sprite_keep_orig_size: bool,
        sprite_show_border: bool,
        sprite_mask_mode: SpriteMaskMode,
    ) -> Result<PreviewPayload> {
        self.get_asset_preview_with_shader_target(
            asset_id,
            channels,
            sprite_keep_orig_size,
            sprite_show_border,
            sprite_mask_mode,
            SpirvDecompileTarget::Glsl,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn get_asset_preview_with_shader_target(
        &self,
        asset_id: usize,
        channels: [bool; 4],
        sprite_keep_orig_size: bool,
        sprite_show_border: bool,
        sprite_mask_mode: SpriteMaskMode,
        shader_target: SpirvDecompileTarget,
    ) -> Result<PreviewPayload> {
        let item = self
            .export_refs
            .get(asset_id)
            .ok_or_else(|| AssetStudioError::InvalidData("invalid asset id".into()))?;
        let obj = self
            .manager
            .objects
            .get(&item.key)
            .ok_or_else(|| AssetStudioError::InvalidData("asset object missing".into()))?;

        // Texture2DArrayImage layer
        if let Some(layer) = item.array_layer {
            if let ParsedObject::Texture2DArray(arr) = &obj.parsed {
                if let Some(slice_tex) = arr.slice_layer(layer) {
                    return self.build_texture_preview(&slice_tex, channels);
                }
            }
        }

        match &obj.parsed {
            ParsedObject::Texture2D(tex) => self.build_texture_preview(tex, channels),
            ParsedObject::Texture2DArray(arr) => {
                let tf = arr
                    .graphics_format
                    .to_texture_format()
                    .map(|f| format!("{f:?}"))
                    .unwrap_or_else(|| "Unsupported".to_string());
                Ok(PreviewPayload::None {
                    message: "Texture2DArray container (select individual Texture2DArrayImage layers to preview)".into(),
                    info_lines: vec![
                        format!("Width: {}", arr.width),
                        format!("Height: {}", arr.height),
                        format!("Graphics format: {:?}", arr.graphics_format),
                        format!("Texture format: {tf}"),
                        format!("Texture count: {}", arr.depth),
                    ],
                })
            }
            ParsedObject::Sprite(sp) => {
                let info = get_sprite_info(&self.manager, item.key, sp, sprite_keep_orig_size);
                let mut img = render_sprite(
                    &self.manager,
                    item.key,
                    sp,
                    sprite_keep_orig_size,
                    sprite_mask_mode,
                )?;
                if sprite_show_border {
                    img = add_preview_border(&img);
                }
                let png = encode_image(&img, ImageFormat::Png)?;
                use base64::Engine;
                let b64 = base64::engine::general_purpose::STANDARD.encode(png);
                let has_alpha = info.as_ref().is_some_and(|i| i.has_alpha_texture);
                let parent_tex_id = info.as_ref().and_then(|i| i.parent_texture_key).and_then(|tk| {
                    self.export_refs
                        .iter()
                        .position(|r| r.key == tk && r.array_layer.is_none())
                });

                let mut info_lines = vec![
                    format!("Width: {}", img.width() - if sprite_show_border { 2 } else { 0 }),
                    format!("Height: {}", img.height() - if sprite_show_border { 2 } else { 0 }),
                    format!("Keep original size: {sprite_keep_orig_size}"),
                    format!("Show border: {sprite_show_border}"),
                ];
                if has_alpha {
                    info_lines.push(format!("Alpha Mask: {sprite_mask_mode:?}"));
                }
                let mut hint =
                    "'Ctrl'+'R' - Switch cropping method | 'Ctrl'+'B' - Show sprite border"
                        .to_string();
                if has_alpha {
                    hint.push_str(
                        " | 'Ctrl'+'A' - Toggle alpha mask | 'Ctrl'+'M' - Show alpha mask only",
                    );
                }
                Ok(PreviewPayload::Image {
                    png_base64: b64,
                    width: img.width(),
                    height: img.height(),
                    info_lines,
                    status_hint: hint,
                    is_sprite: true,
                    has_alpha_mask: has_alpha,
                    parent_texture_asset_id: parent_tex_id,
                })
            }
            ParsedObject::Mesh(mesh) => {
                let mut m = mesh.clone();
                let preview = build_mesh_preview(&mut m)?;
                let info_lines = vec![
                    format!("Vertices: {}", preview.vertex_count),
                    format!("Triangles: {}", preview.triangle_count),
                    format!("SubMeshes: {}", preview.submeshes.len()),
                ];
                Ok(PreviewPayload::Mesh {
                    mesh: preview,
                    info_lines,
                })
            }
            ParsedObject::AudioClip(clip) => {
                let info = probe_audio_clip(clip);
                let mut info_lines = vec![
                    format!("Compression format: {}", info.compression_format),
                    format!("Sound type: {}", info.sound_type),
                    format!("Sample rate: {} Hz", info.sample_rate),
                    format!(
                        "Channels: {}",
                        match info.channels {
                            1 => "Mono".to_string(),
                            2 => "Stereo".to_string(),
                            n => format!("{n}-Channel"),
                        }
                    ),
                    format!("Length: {:.2}s", info.length_sec),
                ];
                if let (Some(ls), Some(le)) = (info.loop_start_ms, info.loop_end_ms) {
                    info_lines.push(format!("Loop Start: {}", format_ms(ls)));
                    info_lines.push(format!("Loop End: {}", format_ms(le)));
                }
                match extract_audio_clip(clip, true) {
                    Ok(decoded) => {
                        use base64::Engine;
                        let b64 = base64::engine::general_purpose::STANDARD.encode(decoded.bytes);
                        Ok(PreviewPayload::Audio {
                            audio_base64: b64,
                            mime_type: decoded.mime_type,
                            info,
                            info_lines,
                        })
                    }
                    Err(e) => Ok(PreviewPayload::None {
                        message: format!("Audio preview unavailable ({e}); raw export still supported."),
                        info_lines,
                    }),
                }
            }
            ParsedObject::TextAsset(ta) => {
                let text = String::from_utf8_lossy(&ta.script).replace('\0', "");
                Ok(PreviewPayload::Text {
                    content: text,
                    language: "plaintext".into(),
                    info_lines: vec![format!("Size: {} bytes", ta.script.len())],
                })
            }
            ParsedObject::Shader(sh) => Ok(PreviewPayload::Text {
                content: convert_shader_with_target(sh, shader_target),
                language: "shaderlab".into(),
                info_lines: vec![format!("Name: {}", sh.display_name())],
            }),
            ParsedObject::Font(f) => {
                if f.font_data.is_empty() {
                    return Ok(PreviewPayload::None {
                        message: "Font asset contains no embedded font binary data.".into(),
                        info_lines: Vec::new(),
                    });
                }
                let fmt = if f.font_data.len() >= 4 && &f.font_data[0..4] == b"OTTO" {
                    "opentype"
                } else {
                    "truetype"
                };
                use base64::Engine;
                let b64 = base64::engine::general_purpose::STANDARD.encode(&f.font_data);
                Ok(PreviewPayload::Font {
                    font_base64: b64,
                    format: fmt.to_string(),
                    name: f.name.clone(),
                })
            }
            ParsedObject::MonoBehaviour(_) => {
                if let Some(l2d) = self.live2d_models.get(&item.key) {
                    let info_lines = vec![
                        format!("Model Name: {}", l2d.model_name),
                        format!("SDK Version: Cubism {}", l2d.sdk_version),
                        format!("Canvas: {} x {}", l2d.canvas_width, l2d.canvas_height),
                        format!("Center: ({}, {})", l2d.central_pos_x, l2d.central_pos_y),
                        format!("Pixel Per Unit: {}", l2d.pixel_per_unit),
                        format!("Parameters: {}", l2d.param_count),
                        format!("Parts: {}", l2d.part_count),
                    ];
                    return Ok(PreviewPayload::Live2D {
                        info: l2d.clone(),
                        info_lines,
                    });
                }
                let gen_tt = resolve_monobehaviour_typetree(&self.manager, &self.assembly_loader, item.key);
                if let Some(val) = self.manager.dump_object_json(item.key, gen_tt.as_ref()) {
                    return Ok(PreviewPayload::Text {
                        content: serde_json::to_string_pretty(&val)?,
                        language: "json".into(),
                        info_lines: Vec::new(),
                    });
                }
                Ok(PreviewPayload::None {
                    message: "No embedded TypeTree. Select Assembly Folder (Managed/DummyDll) in Options to parse MonoBehaviour.".into(),
                    info_lines: Vec::new(),
                })
            }
            ParsedObject::VideoClip(vc) => Ok(PreviewPayload::None {
                message: "Only supported export.".into(),
                info_lines: vec![
                    format!("Width: {}", vc.width),
                    format!("Height: {}", vc.height),
                    format!("Frame rate: {:.2}", vc.frame_rate),
                    format!("Split alpha: {}", vc.has_split_alpha),
                ],
            }),
            ParsedObject::MovieTexture(_) => Ok(PreviewPayload::None {
                message: "Only supported export.".into(),
                info_lines: Vec::new(),
            }),
            ParsedObject::Animator(_) => Ok(PreviewPayload::None {
                message: "Can be exported to FBX / GLB file.".into(),
                info_lines: Vec::new(),
            }),
            ParsedObject::AnimationClip(ac) => Ok(PreviewPayload::None {
                message: "Can be exported with Animator or Objects.".into(),
                info_lines: vec![
                    format!("Sample rate: {}", ac.sample_rate),
                    format!("Legacy: {}", ac.legacy),
                ],
            }),
            _ => {
                if let Some(txt) = self.manager.dump_object_text(item.key, None) {
                    Ok(PreviewPayload::Text {
                        content: txt,
                        language: "plaintext".into(),
                        info_lines: Vec::new(),
                    })
                } else {
                    Ok(PreviewPayload::None {
                        message: "No preview available.".into(),
                        info_lines: Vec::new(),
                    })
                }
            }
        }
    }

    fn build_texture_preview(
        &self,
        tex: &assetstudio_core::classes::Texture2D,
        channels: [bool; 4],
    ) -> Result<PreviewPayload> {
        let info = TextureInfo::from_texture(tex);
        let mut img = decode_texture2d(tex, true)?;
        apply_channel_mask(&mut img, channels[0], channels[1], channels[2], channels[3]);
        let png = encode_image(&img, ImageFormat::Png)?;
        use base64::Engine;
        let b64 = base64::engine::general_purpose::STANDARD.encode(png);

        let mut ch_str = String::new();
        if channels[0] {
            ch_str.push('R');
        }
        if channels[1] {
            ch_str.push('G');
        }
        if channels[2] {
            ch_str.push('B');
        }
        if channels[3] {
            ch_str.push('A');
        }
        if ch_str.is_empty() {
            ch_str.push_str("None");
        }

        let mut info_lines = vec![
            format!("Width: {}", info.width),
            format!("Height: {}", info.height),
            format!("Format: {}", info.format),
            format!("Filter mode: {}", info.filter_mode),
            format!("Anisotropic level: {}", info.aniso),
            format!("Mip map bias: {}", info.mip_bias),
            format!("Wrap mode: {}", info.wrap_mode),
            format!("Channels: {ch_str}"),
        ];
        if info.switch_swizzled {
            info_lines.push("Uses texture swizzling: true".to_string());
        }

        Ok(PreviewPayload::Image {
            png_base64: b64,
            width: img.width(),
            height: img.height(),
            info_lines,
            status_hint: "'Ctrl'+'R'/'G'/'B'/'A' for Channel Toggle".to_string(),
            is_sprite: false,
            has_alpha_mask: false,
            parent_texture_asset_id: None,
        })
    }

    pub fn get_asset_dump_text(&self, asset_id: usize) -> Result<String> {
        let item = self
            .export_refs
            .get(asset_id)
            .ok_or_else(|| AssetStudioError::InvalidData("invalid asset id".into()))?;
        let gen_tt = resolve_monobehaviour_typetree(&self.manager, &self.assembly_loader, item.key);
        if let Some(t) = self.manager.dump_object_text(item.key, gen_tt.as_ref()) {
            return Ok(t);
        }
        if let Some(j) = self.manager.dump_object_json(item.key, gen_tt.as_ref()) {
            return Ok(serde_json::to_string_pretty(&j)?);
        }
        Ok(format!(
            "// No TypeTree available for {} ({}, PathID: {})",
            item.name, item.type_string, item.key.path_id
        ))
    }

    pub fn get_asset_dump_json(&self, asset_id: usize) -> Result<serde_json::Value> {
        let item = self
            .export_refs
            .get(asset_id)
            .ok_or_else(|| AssetStudioError::InvalidData("invalid asset id".into()))?;
        let gen_tt = resolve_monobehaviour_typetree(&self.manager, &self.assembly_loader, item.key);
        if let Some(j) = self.manager.dump_object_json(item.key, gen_tt.as_ref()) {
            return Ok(j);
        }
        Ok(serde_json::json!({
            "Name": item.name,
            "Type": item.type_string,
            "PathID": item.key.path_id,
            "Size": item.full_size,
            "Note": "No embedded TypeTree available"
        }))
    }

    pub fn export_by_ids(
        &self,
        ids: &[usize],
        output_dir: &Path,
        mode: ExportMode,
    ) -> Result<ExportSummary> {
        let items: Vec<ExportItemRef> = ids
            .iter()
            .filter_map(|&id| self.export_refs.get(id).cloned())
            .collect();
        export_assets(
            &self.manager,
            &self.assembly_loader,
            &items,
            output_dir,
            mode,
            &self.export_options,
        )
    }

    pub fn export_by_ids_to_memory(
        &self,
        ids: &[usize],
        mode: ExportMode,
    ) -> Result<(ExportSummary, BTreeMap<String, Vec<u8>>)> {
        let items: Vec<ExportItemRef> = ids
            .iter()
            .filter_map(|&id| self.export_refs.get(id).cloned())
            .collect();
        let sink = MemorySink::new();
        let summary = export_assets_with_sink(
            &self.manager,
            &self.assembly_loader,
            &items,
            Path::new(""),
            mode,
            &self.export_options,
            &sink,
        )?;
        Ok((summary, sink.into_files()))
    }

    pub fn export_xml_by_ids(&self, ids: &[usize], xml_path: &Path) -> Result<()> {
        let items: Vec<ExportItemRef> = ids
            .iter()
            .filter_map(|&id| self.export_refs.get(id).cloned())
            .collect();
        export_assets_xml(&items, xml_path)
    }

    pub fn export_xml_by_ids_to_string(&self, ids: &[usize], filename: &str) -> String {
        let items: Vec<ExportItemRef> = ids
            .iter()
            .filter_map(|&id| self.export_refs.get(id).cloned())
            .collect();
        build_assets_xml(&items, filename)
    }

    pub fn export_animator_with_clips(
        &self,
        animator_asset_id: usize,
        clip_asset_ids: &[usize],
        output_dir: &Path,
        as_glb: bool,
    ) -> Result<PathBuf> {
        self.export_animator_with_clips_sink(
            animator_asset_id,
            clip_asset_ids,
            output_dir,
            as_glb,
            &FsSink,
        )
    }

    pub fn export_animator_with_clips_to_memory(
        &self,
        animator_asset_id: usize,
        clip_asset_ids: &[usize],
        as_glb: bool,
    ) -> Result<(String, BTreeMap<String, Vec<u8>>)> {
        let sink = MemorySink::new();
        let out_file = self.export_animator_with_clips_sink(
            animator_asset_id,
            clip_asset_ids,
            Path::new(""),
            as_glb,
            &sink,
        )?;
        Ok((out_file.to_string_lossy().into_owned(), sink.into_files()))
    }

    fn export_animator_with_clips_sink(
        &self,
        animator_asset_id: usize,
        clip_asset_ids: &[usize],
        output_dir: &Path,
        as_glb: bool,
        sink: &dyn ExportSink,
    ) -> Result<PathBuf> {
        let anim_item = self
            .export_refs
            .get(animator_asset_id)
            .ok_or_else(|| AssetStudioError::InvalidData("invalid animator id".into()))?;
        let clip_keys: Vec<ObjectKey> = clip_asset_ids
            .iter()
            .filter_map(|&id| self.export_refs.get(id).map(|r| r.key))
            .collect();
        let explicit = if clip_keys.is_empty() {
            None
        } else {
            Some(clip_keys.as_slice())
        };
        let model = ModelConverter::convert_animator(
            &self.manager,
            anim_item.key,
            self.export_options.image_format,
            explicit,
        )?;
        let clean = crate::live2d::sanitize_filename(&anim_item.name);
        let sub_dir = output_dir.join("Animator").join(&clean);
        sink.create_dir_all(&sub_dir)?;
        let ext = if as_glb { "glb" } else { "fbx" };
        let out_file = sub_dir.join(format!("{clean}.{ext}"));
        if as_glb {
            crate::fbx::export_glb_with_sink(&model, &out_file, sink)?;
        } else {
            crate::fbx::export_fbx_with_sink(
                &model,
                &out_file,
                &self.export_options.fbx_settings,
                sink,
            )?;
            if self.export_options.fbx_settings.dump_materials {
                crate::exporter::dump_model_materials_with_sink(&self.manager, &model, &sub_dir, sink)?;
            }
        }
        Ok(out_file)
    }

    pub fn export_scene_objects_split(
        &self,
        node_ids: &[usize],
        clip_asset_ids: &[usize],
        output_dir: &Path,
        as_glb: bool,
    ) -> Result<ExportSummary> {
        let go_keys = self.resolve_highest_checked_go_keys(node_ids);
        let clip_keys: Vec<ObjectKey> = clip_asset_ids
            .iter()
            .filter_map(|&id| self.export_refs.get(id).map(|r| r.key))
            .collect();
        let explicit = if clip_keys.is_empty() {
            None
        } else {
            Some(clip_keys.as_slice())
        };
        export_game_objects_split(
            &self.manager,
            &go_keys,
            output_dir,
            &self.export_options,
            explicit,
            as_glb,
        )
    }

    pub fn export_scene_objects_split_to_memory(
        &self,
        node_ids: &[usize],
        clip_asset_ids: &[usize],
        as_glb: bool,
    ) -> Result<(ExportSummary, BTreeMap<String, Vec<u8>>)> {
        let go_keys = self.resolve_highest_checked_go_keys(node_ids);
        let clip_keys: Vec<ObjectKey> = clip_asset_ids
            .iter()
            .filter_map(|&id| self.export_refs.get(id).map(|r| r.key))
            .collect();
        let explicit = if clip_keys.is_empty() {
            None
        } else {
            Some(clip_keys.as_slice())
        };
        let sink = MemorySink::new();
        let summary = export_game_objects_split_with_sink(
            &self.manager,
            &go_keys,
            Path::new(""),
            &self.export_options,
            explicit,
            as_glb,
            &sink,
        )?;
        Ok((summary, sink.into_files()))
    }

    pub fn export_scene_objects_merge(
        &self,
        node_ids: &[usize],
        clip_asset_ids: &[usize],
        output_file: &Path,
        as_glb: bool,
    ) -> Result<()> {
        let go_keys = self.resolve_highest_checked_go_keys(node_ids);
        let clip_keys: Vec<ObjectKey> = clip_asset_ids
            .iter()
            .filter_map(|&id| self.export_refs.get(id).map(|r| r.key))
            .collect();
        let explicit = if clip_keys.is_empty() {
            None
        } else {
            Some(clip_keys.as_slice())
        };
        export_game_objects_merge(
            &self.manager,
            &go_keys,
            output_file,
            &self.export_options,
            explicit,
            as_glb,
        )
    }

    pub fn export_scene_objects_merge_to_memory(
        &self,
        node_ids: &[usize],
        clip_asset_ids: &[usize],
        output_filename: &str,
        as_glb: bool,
    ) -> Result<BTreeMap<String, Vec<u8>>> {
        let go_keys = self.resolve_highest_checked_go_keys(node_ids);
        let clip_keys: Vec<ObjectKey> = clip_asset_ids
            .iter()
            .filter_map(|&id| self.export_refs.get(id).map(|r| r.key))
            .collect();
        let explicit = if clip_keys.is_empty() {
            None
        } else {
            Some(clip_keys.as_slice())
        };
        let sink = MemorySink::new();
        export_game_objects_merge_with_sink(
            &self.manager,
            &go_keys,
            Path::new(output_filename),
            &self.export_options,
            explicit,
            as_glb,
            &sink,
        )?;
        Ok(sink.into_files())
    }

    pub fn export_all_scene_objects_split(
        &self,
        output_dir: &Path,
        as_glb: bool,
    ) -> Result<ExportSummary> {
        let top_gos = self.collect_top_mesh_go_keys();
        export_game_objects_split(
            &self.manager,
            &top_gos,
            output_dir,
            &self.export_options,
            None,
            as_glb,
        )
    }

    pub fn export_all_scene_objects_split_to_memory(
        &self,
        as_glb: bool,
    ) -> Result<(ExportSummary, BTreeMap<String, Vec<u8>>)> {
        let top_gos = self.collect_top_mesh_go_keys();
        let sink = MemorySink::new();
        let summary = export_game_objects_split_with_sink(
            &self.manager,
            &top_gos,
            Path::new(""),
            &self.export_options,
            None,
            as_glb,
            &sink,
        )?;
        Ok((summary, sink.into_files()))
    }

    fn collect_top_mesh_go_keys(&self) -> Vec<ObjectKey> {
        let mut top_gos = Vec::new();
        for &root_id in &self.scene_roots {
            for &ch_id in &self.scene_nodes[root_id].children {
                let n = &self.scene_nodes[ch_id];
                if n.has_mesh {
                    if let Some(pid) = n.game_object_path_id {
                        top_gos.push(ObjectKey {
                            file_index: n.file_index,
                            path_id: pid,
                        });
                    }
                }
            }
        }
        top_gos
    }

    pub fn export_live2d(
        &self,
        moc_asset_ids: Option<&[usize]>,
        clip_asset_ids: Option<&[usize]>,
        output_dir: &Path,
    ) -> Result<ExportSummary> {
        let target_mocs: Vec<ObjectKey> = match moc_asset_ids {
            Some(ids) => ids
                .iter()
                .filter_map(|&id| self.export_refs.get(id).map(|r| r.key))
                .filter(|k| self.live2d_models.contains_key(k))
                .collect(),
            None => self.live2d_models.keys().copied().collect(),
        };
        let clips: Option<Vec<ObjectKey>> = clip_asset_ids.map(|ids| {
            ids.iter()
                .filter_map(|&id| self.export_refs.get(id).map(|r| r.key))
                .collect()
        });

        let mut summary = ExportSummary::default();
        for mk in target_mocs {
            match export_live2d_model(
                &self.manager,
                &self.assembly_loader,
                mk,
                &self.container_map,
                output_dir,
                &self.export_options.live2d_options,
                clips.as_deref(),
            ) {
                Ok(_) => summary.exported += 1,
                Err(e) => {
                    summary.failed += 1;
                    summary.errors.push(format!("{e}"));
                }
            }
        }
        Ok(summary)
    }

    pub fn export_live2d_to_memory(
        &self,
        moc_asset_ids: Option<&[usize]>,
        clip_asset_ids: Option<&[usize]>,
    ) -> Result<(ExportSummary, BTreeMap<String, Vec<u8>>)> {
        let target_mocs: Vec<ObjectKey> = match moc_asset_ids {
            Some(ids) => ids
                .iter()
                .filter_map(|&id| self.export_refs.get(id).map(|r| r.key))
                .filter(|k| self.live2d_models.contains_key(k))
                .collect(),
            None => self.live2d_models.keys().copied().collect(),
        };
        let clips: Option<Vec<ObjectKey>> = clip_asset_ids.map(|ids| {
            ids.iter()
                .filter_map(|&id| self.export_refs.get(id).map(|r| r.key))
                .collect()
        });

        let sink = MemorySink::new();
        let mut summary = ExportSummary::default();
        for mk in target_mocs {
            match export_live2d_model_with_sink(
                &self.manager,
                &self.assembly_loader,
                mk,
                &self.container_map,
                Path::new(""),
                &self.export_options.live2d_options,
                clips.as_deref(),
                &sink,
            ) {
                Ok(_) => summary.exported += 1,
                Err(e) => {
                    summary.failed += 1;
                    summary.errors.push(format!("{e}"));
                }
            }
        }
        Ok((summary, sink.into_files()))
    }

    pub fn export_class_structures(&self, output_dir: &Path) -> Result<usize> {
        self.export_class_structures_with_sink(output_dir, &FsSink)
    }

    pub fn export_class_structures_to_memory(&self) -> Result<(usize, BTreeMap<String, Vec<u8>>)> {
        let sink = MemorySink::new();
        let count = self.export_class_structures_with_sink(Path::new(""), &sink)?;
        Ok((count, sink.into_files()))
    }

    fn export_class_structures_with_sink(
        &self,
        output_dir: &Path,
        sink: &dyn ExportSink,
    ) -> Result<usize> {
        let mut count = 0usize;
        for cs in &self.class_structures {
            let dir = output_dir.join(crate::live2d::sanitize_filename(&cs.unity_version));
            sink.create_dir_all(&dir)?;
            let fname = format!(
                "{} {}.txt",
                cs.type_id,
                crate::live2d::sanitize_filename(&cs.type_name)
            );
            sink.write_file(&dir.join(fname), cs.structure.as_bytes())?;
            count += 1;
        }
        Ok(count)
    }

    fn resolve_highest_checked_go_keys(&self, node_ids: &[usize]) -> Vec<ObjectKey> {
        let checked: HashSet<usize> = node_ids.iter().copied().collect();
        let mut out = Vec::new();
        for &nid in node_ids {
            let Some(node) = self.scene_nodes.get(nid) else {
                continue;
            };
            let Some(pid) = node.game_object_path_id else {
                continue;
            };
            // Skip if an ancestor GameObject node is also checked (matches `GetSelectedParentNode`)
            let mut ancestor = node.parent_id;
            let mut has_checked_go_ancestor = false;
            while let Some(aid) = ancestor {
                if let Some(an) = self.scene_nodes.get(aid) {
                    if an.game_object_path_id.is_some() && checked.contains(&aid) {
                        has_checked_go_ancestor = true;
                        break;
                    }
                    ancestor = an.parent_id;
                } else {
                    break;
                }
            }
            if !has_checked_go_ancestor {
                out.push(ObjectKey {
                    file_index: node.file_index,
                    path_id: pid,
                });
            }
        }
        out
    }
}

fn format_ms(ms: u32) -> String {
    let mins = ms / 60_000;
    let secs = (ms % 60_000) / 1000;
    let rem = ms % 1000;
    format!("{mins:02}:{secs:02}.{rem:03}")
}

/// Natural alphanumeric comparator matching AssetStudioMod's `AlphanumComparatorFast`.
pub fn alphanum_cmp(a: &str, b: &str) -> Ordering {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    let (mut ia, mut ib) = (0usize, 0usize);

    while ia < ab.len() && ib < bb.len() {
        let da = ab[ia].is_ascii_digit();
        let db = bb[ib].is_ascii_digit();
        if da && db {
            let sa = ia;
            while ia < ab.len() && ab[ia].is_ascii_digit() {
                ia += 1;
            }
            let sb = ib;
            while ib < bb.len() && bb[ib].is_ascii_digit() {
                ib += 1;
            }
            let na = &a[sa..ia];
            let nb = &b[sb..ib];
            let ord = match (na.parse::<u128>(), nb.parse::<u128>()) {
                (Ok(va), Ok(vb)) => va.cmp(&vb),
                _ => na.cmp(nb),
            };
            if ord != Ordering::Equal {
                return ord;
            }
        } else {
            let sa = ia;
            while ia < ab.len() && !ab[ia].is_ascii_digit() {
                ia += 1;
            }
            let sb = ib;
            while ib < bb.len() && !bb[ib].is_ascii_digit() {
                ib += 1;
            }
            let ord = a[sa..ia]
                .to_ascii_lowercase()
                .cmp(&b[sb..ib].to_ascii_lowercase());
            if ord != Ordering::Equal {
                return ord;
            }
        }
    }
    ab.len().cmp(&bb.len())
}
