use assetstudio_core::options::GameSpecificOptions;
use assetstudio_core::{CompressionType, TuanjieMeshParsingMode, UnityVersion};
use assetstudio_export::shader::SpirvDecompileTarget;
use assetstudio_export::sink::sanitize_relative_dir;
use assetstudio_export::{
    AssetListQuery, ExportMode, ExportOptions, SpriteMaskMode, StudioSession, pack_files_to_zip,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use wasm_bindgen::prelude::*;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StudioOptionsDto {
    pub display_all: bool,
    pub build_tree_structure: bool,
    pub parse_by_typetree: bool,
    pub mesh_pre_processing: bool,
    pub decompress_to_disk: bool,
    pub custom_cache_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct GameOptionsDto {
    pub custom_unity_version: Option<String>,
    pub custom_block_info_compression: String,
    pub custom_block_compression: String,
    pub tuanjie_mesh_parsing_mode: String,
}

#[derive(Debug, Clone, Deserialize)]
struct PreviewRequestOpts {
    #[serde(default = "default_channels")]
    pub channels: [bool; 4],
    #[serde(default = "default_true")]
    pub sprite_keep_orig_size: bool,
    #[serde(default)]
    pub sprite_show_border: bool,
    #[serde(default = "default_mask_mode")]
    pub sprite_mask_mode: String,
    #[serde(default)]
    pub shader_target: Option<String>,
}

fn default_channels() -> [bool; 4] {
    [true, true, true, true]
}
fn default_true() -> bool {
    true
}
fn default_mask_mode() -> String {
    "Preview".to_string()
}

fn to_js_err(e: impl std::fmt::Display) -> JsValue {
    JsValue::from_str(&e.to_string())
}

fn parse_comp(s: &str) -> CompressionType {
    match s.to_ascii_lowercase().as_str() {
        "none" => CompressionType::None,
        "lzma" => CompressionType::Lzma,
        "lz4" => CompressionType::Lz4,
        "lz4hc" => CompressionType::Lz4HC,
        "lzham" => CompressionType::Lzham,
        "zstd" => CompressionType::Zstd,
        "oodle" => CompressionType::Oodle,
        _ => CompressionType::Auto,
    }
}

fn comp_to_str(c: CompressionType) -> String {
    match c {
        CompressionType::Auto => "Auto",
        CompressionType::None => "None",
        CompressionType::Lzma => "Lzma",
        CompressionType::Lz4 => "Lz4",
        CompressionType::Lz4HC => "Lz4HC",
        CompressionType::Lzham => "Lzham",
        CompressionType::Zstd => "Zstd",
        CompressionType::Oodle => "Oodle",
    }
    .to_string()
}

fn guess_mime_type(filename: &str) -> &'static str {
    let lower = filename.to_ascii_lowercase();
    match Path::new(&lower).extension().and_then(|e| e.to_str()) {
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        Some("bmp") => "image/bmp",
        Some("tga") => "image/x-tga",
        Some("wav") => "audio/wav",
        Some("ogg") => "audio/ogg",
        Some("mp3") => "audio/mpeg",
        Some("m4a") => "audio/mp4",
        Some("flac") => "audio/flac",
        Some("mp4") => "video/mp4",
        Some("ogv") => "video/ogg",
        Some("json") => "application/json",
        Some("xml") => "application/xml",
        Some("txt" | "shader" | "obj") => "text/plain;charset=utf-8",
        Some("glb") => "model/gltf-binary",
        Some("zip") => "application/zip",
        Some("ttf") => "font/ttf",
        Some("otf") => "font/otf",
        _ => "application/octet-stream",
    }
}

/// Binary export package returned across the WASM boundary (either a single file or a `.zip` archive).
#[wasm_bindgen]
pub struct WasmExportBundle {
    filename: String,
    mime_type: String,
    summary_json: String,
    file_count: u32,
    bytes: Vec<u8>,
}

#[wasm_bindgen]
impl WasmExportBundle {
    #[wasm_bindgen(getter)]
    pub fn filename(&self) -> String {
        self.filename.clone()
    }

    #[wasm_bindgen(getter)]
    pub fn mime_type(&self) -> String {
        self.mime_type.clone()
    }

    #[wasm_bindgen(getter)]
    pub fn summary_json(&self) -> String {
        self.summary_json.clone()
    }

    #[wasm_bindgen(getter)]
    pub fn file_count(&self) -> u32 {
        self.file_count
    }

    pub fn take_bytes(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.bytes)
    }
}

fn package_files(
    files: BTreeMap<String, Vec<u8>>,
    default_zip_name: &str,
    summary_json: String,
) -> Result<WasmExportBundle, JsValue> {
    package_files_with_opts(files, default_zip_name, summary_json, false)
}

fn package_files_with_opts(
    files: BTreeMap<String, Vec<u8>>,
    default_zip_name: &str,
    summary_json: String,
    preserve_paths: bool,
) -> Result<WasmExportBundle, JsValue> {
    let file_count = files.len() as u32;
    if files.is_empty() {
        return Ok(WasmExportBundle {
            filename: String::new(),
            mime_type: "application/octet-stream".to_string(),
            summary_json,
            file_count: 0,
            bytes: Vec::new(),
        });
    }
    if files.len() == 1 && !preserve_paths {
        let (rel_path, bytes) = files.into_iter().next().unwrap();
        let filename = Path::new(&rel_path)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .filter(|n| !n.is_empty())
            .unwrap_or(rel_path);
        let mime_type = guess_mime_type(&filename).to_string();
        return Ok(WasmExportBundle {
            filename,
            mime_type,
            summary_json,
            file_count: 1,
            bytes,
        });
    }
    let bytes = pack_files_to_zip(&files).map_err(to_js_err)?;
    Ok(WasmExportBundle {
        filename: default_zip_name.to_string(),
        mime_type: "application/zip".to_string(),
        summary_json,
        file_count,
        bytes,
    })
}

#[wasm_bindgen]
pub struct WasmAssetStudioEngine {
    session: StudioSession,
    pending_load_files: Vec<(String, Vec<u8>)>,
    pending_assemblies: Vec<(String, Vec<u8>)>,
    pending_extract_files: Vec<(String, Vec<u8>)>,
}

impl Default for WasmAssetStudioEngine {
    fn default() -> Self {
        Self::new()
    }
}

#[wasm_bindgen]
impl WasmAssetStudioEngine {
    #[wasm_bindgen(constructor)]
    pub fn new() -> Self {
        Self {
            session: StudioSession::new(),
            pending_load_files: Vec::new(),
            pending_assemblies: Vec::new(),
            pending_extract_files: Vec::new(),
        }
    }

    pub fn begin_load(&mut self) {
        self.pending_load_files.clear();
    }

    pub fn push_load_file(&mut self, name: String, data: Vec<u8>) {
        self.pending_load_files.push((name, data));
    }

    pub fn finish_load(&mut self) -> Result<String, JsValue> {
        let files = std::mem::take(&mut self.pending_load_files);
        let overview = self.session.load_from_memory_files(files).map_err(to_js_err)?;
        serde_json::to_string(&overview).map_err(to_js_err)
    }

    pub fn clear(&mut self) {
        self.pending_load_files.clear();
        self.session.clear();
    }

    pub fn get_overview(&self) -> Result<String, JsValue> {
        serde_json::to_string(&self.session.overview).map_err(to_js_err)
    }

    pub fn query_assets(&self, query_json: String) -> Result<Vec<u32>, JsValue> {
        let query: AssetListQuery = serde_json::from_str(&query_json).map_err(to_js_err)?;
        let ids = self.session.query_assets(&query).map_err(to_js_err)?;
        Ok(ids.into_iter().map(|i| i as u32).collect())
    }

    pub fn get_assets_by_ids(&self, ids: Vec<u32>) -> Result<String, JsValue> {
        let list: Vec<_> = ids
            .into_iter()
            .filter_map(|id| self.session.assets.get(id as usize))
            .collect();
        serde_json::to_string(&list).map_err(to_js_err)
    }

    pub fn get_scene_hierarchy(&self) -> Result<String, JsValue> {
        let payload = serde_json::json!({
            "roots": self.session.scene_roots,
            "nodes": self.session.scene_nodes,
        });
        serde_json::to_string(&payload).map_err(to_js_err)
    }

    pub fn get_class_structures(&self) -> Result<String, JsValue> {
        serde_json::to_string(&self.session.class_structures).map_err(to_js_err)
    }

    pub fn get_asset_preview(&self, asset_id: u32, opts_json: String) -> Result<String, JsValue> {
        let opts: PreviewRequestOpts = if opts_json.trim().is_empty() {
            PreviewRequestOpts {
                channels: default_channels(),
                sprite_keep_orig_size: true,
                sprite_show_border: false,
                sprite_mask_mode: default_mask_mode(),
                shader_target: None,
            }
        } else {
            serde_json::from_str(&opts_json).map_err(to_js_err)?
        };
        let mask_mode = match opts.sprite_mask_mode.as_str() {
            "Off" => SpriteMaskMode::Off,
            "On" => SpriteMaskMode::On,
            "MaskOnly" => SpriteMaskMode::MaskOnly,
            _ => SpriteMaskMode::Preview,
        };
        let shader_target = match opts
            .shader_target
            .as_deref()
            .unwrap_or("glsl")
            .to_ascii_lowercase()
            .as_str()
        {
            "hlsl" => SpirvDecompileTarget::Hlsl,
            "wgsl" => SpirvDecompileTarget::Wgsl,
            "spirv" | "asm" => SpirvDecompileTarget::SpirvAsm,
            _ => SpirvDecompileTarget::Glsl,
        };
        let payload = self
            .session
            .get_asset_preview_with_shader_target(
                asset_id as usize,
                opts.channels,
                opts.sprite_keep_orig_size,
                opts.sprite_show_border,
                mask_mode,
                shader_target,
            )
            .map_err(to_js_err)?;
        serde_json::to_string(&payload).map_err(to_js_err)
    }

    pub fn get_asset_dump_text(&self, asset_id: u32) -> Result<String, JsValue> {
        self.session
            .get_asset_dump_text(asset_id as usize)
            .map_err(to_js_err)
    }

    pub fn get_asset_dump_json(&self, asset_id: u32) -> Result<String, JsValue> {
        let val = self
            .session
            .get_asset_dump_json(asset_id as usize)
            .map_err(to_js_err)?;
        serde_json::to_string(&val).map_err(to_js_err)
    }

    pub fn get_studio_options(&self) -> Result<String, JsValue> {
        let s = &self.session;
        let dto = StudioOptionsDto {
            display_all: s.display_all,
            build_tree_structure: s.build_tree_structure,
            parse_by_typetree: s.manager.options.parse_by_typetree,
            mesh_pre_processing: s.manager.options.mesh_pre_processing,
            decompress_to_disk: false,
            custom_cache_path: None,
        };
        serde_json::to_string(&dto).map_err(to_js_err)
    }

    pub fn set_studio_options(&mut self, json: String) -> Result<(), JsValue> {
        let dto: StudioOptionsDto = serde_json::from_str(&json).map_err(to_js_err)?;
        self.session.display_all = dto.display_all;
        self.session.build_tree_structure = dto.build_tree_structure;
        let mut opts = self.session.manager.options.clone();
        opts.parse_by_typetree = dto.parse_by_typetree;
        opts.mesh_pre_processing = dto.mesh_pre_processing;
        opts.decompress_to_disk = false;
        opts.custom_cache_path = dto
            .custom_cache_path
            .filter(|p| !p.trim().is_empty())
            .map(PathBuf::from);
        self.session.set_manager_options(opts);
        Ok(())
    }

    pub fn get_export_options(&self) -> Result<String, JsValue> {
        serde_json::to_string(&self.session.export_options).map_err(to_js_err)
    }

    pub fn set_export_options(&mut self, json: String) -> Result<(), JsValue> {
        let opts: ExportOptions = serde_json::from_str(&json).map_err(to_js_err)?;
        self.session.export_options = opts;
        Ok(())
    }

    pub fn get_game_options(&self) -> Result<String, JsValue> {
        let g = &self.session.manager.options.game_specific;
        let dto = GameOptionsDto {
            custom_unity_version: g
                .custom_unity_version
                .as_ref()
                .map(|v| v.full_version.clone()),
            custom_block_info_compression: comp_to_str(g.bundles.custom_block_info_compression),
            custom_block_compression: comp_to_str(g.bundles.custom_block_compression),
            tuanjie_mesh_parsing_mode: format!("{:?}", g.meshes.tuanjie_mesh_parsing_mode),
        };
        serde_json::to_string(&dto).map_err(to_js_err)
    }

    pub fn set_game_options(&mut self, json: String) -> Result<(), JsValue> {
        let dto: GameOptionsDto = serde_json::from_str(&json).map_err(to_js_err)?;
        let g = &mut self.session.manager.options.game_specific;
        g.custom_unity_version = match dto.custom_unity_version.as_deref().map(str::trim) {
            Some(v) if !v.is_empty() => Some(UnityVersion::parse(v).map_err(to_js_err)?),
            _ => None,
        };
        g.bundles.custom_block_info_compression = parse_comp(&dto.custom_block_info_compression);
        g.bundles.custom_block_compression = parse_comp(&dto.custom_block_compression);
        g.meshes.tuanjie_mesh_parsing_mode = match dto.tuanjie_mesh_parsing_mode.as_str() {
            "Tuanjie" => TuanjieMeshParsingMode::Tuanjie,
            "Unity" => TuanjieMeshParsingMode::Unity,
            _ => TuanjieMeshParsingMode::Auto,
        };
        Ok(())
    }

    pub fn load_asmo_bytes(&mut self, data: Vec<u8>) -> Result<String, JsValue> {
        let opts = GameSpecificOptions::load_asmo_bytes(&data).map_err(to_js_err)?;
        self.session.manager.options.game_specific = opts;
        self.get_game_options()
    }

    pub fn save_asmo_bytes(&self) -> Result<Vec<u8>, JsValue> {
        self.session
            .manager
            .options
            .game_specific
            .to_asmo_bytes()
            .map_err(to_js_err)
    }

    pub fn begin_assemblies(&mut self) {
        self.pending_assemblies.clear();
    }

    pub fn push_assembly_file(&mut self, name: String, data: Vec<u8>) {
        self.pending_assemblies.push((name, data));
    }

    pub fn finish_assemblies(&mut self, label: Option<String>) {
        let files = std::mem::take(&mut self.pending_assemblies);
        self.session
            .assembly_loader
            .set_memory_assemblies(label, files);
    }

    pub fn clear_assemblies(&mut self) {
        self.pending_assemblies.clear();
        self.session.assembly_loader.set_assembly_dir(None);
    }

    pub fn get_assembly_folder(&self) -> Option<String> {
        self.session
            .assembly_loader
            .assembly_dir()
            .map(|p| p.to_string_lossy().into_owned())
    }

    pub fn export_assets(
        &self,
        ids: Vec<u32>,
        mode: String,
    ) -> Result<WasmExportBundle, JsValue> {
        let m = match mode.to_ascii_lowercase().as_str() {
            "raw" => ExportMode::Raw,
            "dump" => ExportMode::Dump,
            "jsondump" => ExportMode::JsonDump,
            _ => ExportMode::Convert,
        };
        let ids_usize: Vec<usize> = ids.into_iter().map(|i| i as usize).collect();
        let (summary, files) = self
            .session
            .export_by_ids_to_memory(&ids_usize, m)
            .map_err(to_js_err)?;
        let summary_json = serde_json::to_string(&summary).map_err(to_js_err)?;
        let zip_name = format!("AssetStudioRust_export_{mode}.zip");
        package_files(files, &zip_name, summary_json)
    }

    pub fn export_assets_xml(
        &self,
        ids: Vec<u32>,
        filename: String,
    ) -> Result<WasmExportBundle, JsValue> {
        let ids_usize: Vec<usize> = ids.into_iter().map(|i| i as usize).collect();
        let out_name = if filename.trim().is_empty() {
            "assets.xml".to_string()
        } else {
            filename
        };
        let xml = self
            .session
            .export_xml_by_ids_to_string(&ids_usize, &out_name);
        Ok(WasmExportBundle {
            filename: out_name,
            mime_type: "application/xml".to_string(),
            summary_json: "{}".to_string(),
            file_count: 1,
            bytes: xml.into_bytes(),
        })
    }

    pub fn export_animator(
        &self,
        animator_id: u32,
        clip_ids: Vec<u32>,
        as_glb: bool,
    ) -> Result<WasmExportBundle, JsValue> {
        let clips: Vec<usize> = clip_ids.into_iter().map(|i| i as usize).collect();
        let (out_name, files) = self
            .session
            .export_animator_with_clips_to_memory(animator_id as usize, &clips, as_glb)
            .map_err(to_js_err)?;
        let stem = Path::new(&out_name)
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Animator".to_string());
        let zip_name = format!("{stem}.zip");
        let summary_json = serde_json::to_string(&out_name).map_err(to_js_err)?;
        package_files(files, &zip_name, summary_json)
    }

    pub fn export_scene_split(
        &self,
        node_ids: Vec<u32>,
        clip_ids: Vec<u32>,
        as_glb: bool,
    ) -> Result<WasmExportBundle, JsValue> {
        let nids: Vec<usize> = node_ids.into_iter().map(|i| i as usize).collect();
        let cids: Vec<usize> = clip_ids.into_iter().map(|i| i as usize).collect();
        let (summary, files) = self
            .session
            .export_scene_objects_split_to_memory(&nids, &cids, as_glb)
            .map_err(to_js_err)?;
        let summary_json = serde_json::to_string(&summary).map_err(to_js_err)?;
        let ext = if as_glb { "glb" } else { "fbx" };
        package_files(files, &format!("AssetStudioRust_models_{ext}.zip"), summary_json)
    }

    pub fn export_scene_all_split(&self, as_glb: bool) -> Result<WasmExportBundle, JsValue> {
        let (summary, files) = self
            .session
            .export_all_scene_objects_split_to_memory(as_glb)
            .map_err(to_js_err)?;
        let summary_json = serde_json::to_string(&summary).map_err(to_js_err)?;
        let ext = if as_glb { "glb" } else { "fbx" };
        package_files(files, &format!("AssetStudioRust_all_models_{ext}.zip"), summary_json)
    }

    pub fn export_scene_merge(
        &self,
        node_ids: Vec<u32>,
        clip_ids: Vec<u32>,
        filename: String,
        as_glb: bool,
    ) -> Result<WasmExportBundle, JsValue> {
        let nids: Vec<usize> = node_ids.into_iter().map(|i| i as usize).collect();
        let cids: Vec<usize> = clip_ids.into_iter().map(|i| i as usize).collect();
        let ext = if as_glb { "glb" } else { "fbx" };
        let out_name = if filename.trim().is_empty() {
            format!("Model (merge).{ext}")
        } else {
            filename
        };
        let files = self
            .session
            .export_scene_objects_merge_to_memory(&nids, &cids, &out_name, as_glb)
            .map_err(to_js_err)?;
        let stem = Path::new(&out_name)
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Model_merge".to_string());
        package_files(files, &format!("{stem}.zip"), "{}".to_string())
    }

    pub fn export_live2d(
        &self,
        moc_ids: Option<Vec<u32>>,
        clip_ids: Option<Vec<u32>>,
    ) -> Result<WasmExportBundle, JsValue> {
        let m_vec = moc_ids.map(|v| v.into_iter().map(|i| i as usize).collect::<Vec<_>>());
        let c_vec = clip_ids.map(|v| v.into_iter().map(|i| i as usize).collect::<Vec<_>>());
        let (summary, files) = self
            .session
            .export_live2d_to_memory(m_vec.as_deref(), c_vec.as_deref())
            .map_err(to_js_err)?;
        let summary_json = serde_json::to_string(&summary).map_err(to_js_err)?;
        package_files(files, "AssetStudioRust_Live2D.zip", summary_json)
    }

    pub fn export_class_structures(&self) -> Result<WasmExportBundle, JsValue> {
        let (count, files) = self
            .session
            .export_class_structures_to_memory()
            .map_err(to_js_err)?;
        package_files(
            files,
            "AssetStudioRust_ClassStructures.zip",
            count.to_string(),
        )
    }

    pub fn begin_extract(&mut self) {
        self.pending_extract_files.clear();
    }

    pub fn push_extract_file(&mut self, name: String, data: Vec<u8>) {
        self.pending_extract_files.push((name, data));
    }

    pub fn finish_extract(&mut self, is_folder: Option<bool>) -> Result<WasmExportBundle, JsValue> {
        let is_folder = is_folder.unwrap_or(false);
        let inputs = std::mem::take(&mut self.pending_extract_files);
        let mut all_files: BTreeMap<String, Vec<u8>> = BTreeMap::new();
        let mut seen_keys: HashSet<String> = HashSet::new();
        let mut errors: Vec<String> = Vec::new();
        let input_count = inputs.len();
        for (name, data) in inputs {
            let safe_rel = sanitize_relative_dir(&name);
            let safe_prefix = safe_rel
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/");
            let prefix = if safe_prefix.is_empty() {
                "archive_unpacked".to_string()
            } else {
                format!("{safe_prefix}_unpacked")
            };
            match self.session.manager.extract_archive_bytes(&name, data) {
                Ok(entries) => {
                    if entries.is_empty() && !is_folder {
                        let msg = format!(
                            "{name}: unsupported or empty archive (expected Unity Bundle or WebFile)"
                        );
                        self.session.shared_logger().warn(msg.clone());
                        errors.push(msg);
                    }
                    for (rel, bytes) in entries {
                        let full_key = format!("{prefix}/{rel}");
                        let norm = full_key.to_ascii_lowercase();
                        if seen_keys.insert(norm) {
                            all_files.insert(full_key, bytes);
                        }
                    }
                }
                Err(e) => {
                    let msg = format!("{name}: {e}");
                    self.session.shared_logger().warn(format!("Extract error on {msg}"));
                    errors.push(msg);
                }
            }
        }
        if all_files.is_empty() && !errors.is_empty() {
            return Err(to_js_err(errors.join("; ")));
        }
        if all_files.is_empty() && input_count > 0 {
            return Err(to_js_err(
                "No supported Unity Bundle or WebFile archives found in input",
            ));
        }
        let total = all_files.len();
        let summary_json = serde_json::json!({
            "extracted": total,
            "failed": errors.len(),
            "errors": errors,
        })
        .to_string();
        package_files_with_opts(
            all_files,
            "AssetStudioRust_extracted.zip",
            summary_json,
            true,
        )
    }

    pub fn get_logs(&self) -> Result<String, JsValue> {
        let logs = self.session.take_logs();
        serde_json::to_string(&logs).map_err(to_js_err)
    }

    pub fn clear_logs(&self) {
        self.session.clear_logs();
    }
}
