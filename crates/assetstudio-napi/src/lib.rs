use assetstudio_core::options::GameSpecificOptions;
use assetstudio_core::{AssetsManagerOptions, CompressionType, TuanjieMeshParsingMode, UnityVersion};
use assetstudio_export::shader::SpirvDecompileTarget;
use assetstudio_export::{
    AssetListQuery, ExportMode, ExportOptions, SpriteMaskMode, StudioSession,
};
use napi::bindgen_prelude::*;
use napi_derive::napi;
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Arc;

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

fn to_napi_err(e: impl std::fmt::Display) -> Error {
    Error::from_reason(e.to_string())
}

fn parse_comp(s: &str) -> CompressionType {
    match s.to_ascii_lowercase().as_str() {
        "none" => CompressionType::None,
        "lzma" => CompressionType::Lzma,
        "lz4" => CompressionType::Lz4,
        "lz4hc" => CompressionType::Lz4HC,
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

#[napi]
pub struct AssetStudioEngine {
    session: Arc<RwLock<StudioSession>>,
}

#[napi]
impl AssetStudioEngine {
    #[napi(constructor)]
    pub fn new() -> Self {
        Self {
            session: Arc::new(RwLock::new(StudioSession::new())),
        }
    }

    #[napi]
    pub fn load_paths(&self, paths: Vec<String>) -> Result<String> {
        let pbufs: Vec<PathBuf> = paths.into_iter().map(PathBuf::from).collect();
        let mut session = self.session.write();
        let overview = session.load_paths(&pbufs).map_err(to_napi_err)?;
        serde_json::to_string(&overview).map_err(to_napi_err)
    }

    #[napi]
    pub fn clear(&self) {
        self.session.write().clear();
    }

    #[napi]
    pub fn get_overview(&self) -> Result<String> {
        let session = self.session.read();
        serde_json::to_string(&session.overview).map_err(to_napi_err)
    }

    #[napi]
    pub fn query_assets(&self, query_json: String) -> Result<Vec<u32>> {
        let query: AssetListQuery = serde_json::from_str(&query_json).map_err(to_napi_err)?;
        let session = self.session.read();
        let ids = session.query_assets(&query).map_err(to_napi_err)?;
        Ok(ids.into_iter().map(|i| i as u32).collect())
    }

    #[napi]
    pub fn get_assets_by_ids(&self, ids: Vec<u32>) -> Result<String> {
        let session = self.session.read();
        let list: Vec<_> = ids
            .into_iter()
            .filter_map(|id| session.assets.get(id as usize))
            .collect();
        serde_json::to_string(&list).map_err(to_napi_err)
    }

    #[napi]
    pub fn get_scene_hierarchy(&self) -> Result<String> {
        let session = self.session.read();
        let payload = serde_json::json!({
            "roots": session.scene_roots,
            "nodes": session.scene_nodes,
        });
        serde_json::to_string(&payload).map_err(to_napi_err)
    }

    #[napi]
    pub fn get_class_structures(&self) -> Result<String> {
        let session = self.session.read();
        serde_json::to_string(&session.class_structures).map_err(to_napi_err)
    }

    #[napi]
    pub fn get_asset_preview(&self, asset_id: u32, opts_json: String) -> Result<String> {
        let opts: PreviewRequestOpts = if opts_json.trim().is_empty() {
            PreviewRequestOpts {
                channels: default_channels(),
                sprite_keep_orig_size: true,
                sprite_show_border: false,
                sprite_mask_mode: default_mask_mode(),
                shader_target: None,
            }
        } else {
            serde_json::from_str(&opts_json).map_err(to_napi_err)?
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
        let session = self.session.read();
        let payload = session
            .get_asset_preview_with_shader_target(
                asset_id as usize,
                opts.channels,
                opts.sprite_keep_orig_size,
                opts.sprite_show_border,
                mask_mode,
                shader_target,
            )
            .map_err(to_napi_err)?;
        serde_json::to_string(&payload).map_err(to_napi_err)
    }

    #[napi]
    pub fn get_asset_dump_text(&self, asset_id: u32) -> Result<String> {
        let session = self.session.read();
        session
            .get_asset_dump_text(asset_id as usize)
            .map_err(to_napi_err)
    }

    #[napi]
    pub fn get_asset_dump_json(&self, asset_id: u32) -> Result<String> {
        let session = self.session.read();
        let val = session
            .get_asset_dump_json(asset_id as usize)
            .map_err(to_napi_err)?;
        serde_json::to_string(&val).map_err(to_napi_err)
    }

    #[napi]
    pub fn get_studio_options(&self) -> Result<String> {
        let s = self.session.read();
        let dto = StudioOptionsDto {
            display_all: s.display_all,
            build_tree_structure: s.build_tree_structure,
            parse_by_typetree: s.manager.options.parse_by_typetree,
            mesh_pre_processing: s.manager.options.mesh_pre_processing,
            decompress_to_disk: s.manager.options.decompress_to_disk,
            custom_cache_path: s
                .manager
                .options
                .custom_cache_path
                .as_ref()
                .map(|p| p.to_string_lossy().into_owned()),
        };
        serde_json::to_string(&dto).map_err(to_napi_err)
    }

    #[napi]
    pub fn set_studio_options(&self, json: String) -> Result<()> {
        let dto: StudioOptionsDto = serde_json::from_str(&json).map_err(to_napi_err)?;
        let mut s = self.session.write();
        s.display_all = dto.display_all;
        s.build_tree_structure = dto.build_tree_structure;
        let game = s.manager.options.game_specific.clone();
        s.set_manager_options(AssetsManagerOptions {
            game_specific: game,
            parse_by_typetree: dto.parse_by_typetree,
            mesh_pre_processing: dto.mesh_pre_processing,
            decompress_to_disk: dto.decompress_to_disk,
            custom_cache_path: dto
                .custom_cache_path
                .filter(|p| !p.trim().is_empty())
                .map(PathBuf::from),
        });
        Ok(())
    }

    #[napi]
    pub fn get_export_options(&self) -> Result<String> {
        let s = self.session.read();
        serde_json::to_string(&s.export_options).map_err(to_napi_err)
    }

    #[napi]
    pub fn set_export_options(&self, json: String) -> Result<()> {
        let opts: ExportOptions = serde_json::from_str(&json).map_err(to_napi_err)?;
        self.session.write().export_options = opts;
        Ok(())
    }

    #[napi]
    pub fn get_game_options(&self) -> Result<String> {
        let s = self.session.read();
        let g = &s.manager.options.game_specific;
        let dto = GameOptionsDto {
            custom_unity_version: g
                .custom_unity_version
                .as_ref()
                .map(|v| v.full_version.clone()),
            custom_block_info_compression: comp_to_str(g.bundles.custom_block_info_compression),
            custom_block_compression: comp_to_str(g.bundles.custom_block_compression),
            tuanjie_mesh_parsing_mode: format!("{:?}", g.meshes.tuanjie_mesh_parsing_mode),
        };
        serde_json::to_string(&dto).map_err(to_napi_err)
    }

    #[napi]
    pub fn set_game_options(&self, json: String) -> Result<()> {
        let dto: GameOptionsDto = serde_json::from_str(&json).map_err(to_napi_err)?;
        let mut s = self.session.write();
        let g = &mut s.manager.options.game_specific;
        g.custom_unity_version = match dto.custom_unity_version.as_deref().map(str::trim) {
            Some(v) if !v.is_empty() => Some(UnityVersion::parse(v).map_err(to_napi_err)?),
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

    #[napi]
    pub fn load_asmo_file(&self, path: String) -> Result<String> {
        let opts = GameSpecificOptions::load_asmo(&path).map_err(to_napi_err)?;
        self.session.write().manager.options.game_specific = opts;
        self.get_game_options()
    }

    #[napi]
    pub fn save_asmo_file(&self, path: String) -> Result<()> {
        let s = self.session.read();
        s.manager
            .options
            .game_specific
            .save_asmo(&path)
            .map_err(to_napi_err)
    }

    #[napi]
    pub fn set_assembly_folder(&self, dir: Option<String>) {
        self.session
            .read()
            .assembly_loader
            .set_assembly_dir(dir.filter(|d| !d.trim().is_empty()).map(PathBuf::from));
    }

    #[napi]
    pub fn get_assembly_folder(&self) -> Option<String> {
        self.session
            .read()
            .assembly_loader
            .assembly_dir()
            .map(|p| p.to_string_lossy().into_owned())
    }

    #[napi]
    pub fn export_assets(
        &self,
        ids: Vec<u32>,
        output_dir: String,
        mode: String,
    ) -> Result<String> {
        let m = match mode.to_ascii_lowercase().as_str() {
            "raw" => ExportMode::Raw,
            "dump" => ExportMode::Dump,
            "jsondump" => ExportMode::JsonDump,
            _ => ExportMode::Convert,
        };
        let ids_usize: Vec<usize> = ids.into_iter().map(|i| i as usize).collect();
        let s = self.session.read();
        let summary = s
            .export_by_ids(&ids_usize, Path::new(&output_dir), m)
            .map_err(to_napi_err)?;
        serde_json::to_string(&summary).map_err(to_napi_err)
    }

    #[napi]
    pub fn export_assets_xml(&self, ids: Vec<u32>, xml_path: String) -> Result<()> {
        let ids_usize: Vec<usize> = ids.into_iter().map(|i| i as usize).collect();
        self.session
            .read()
            .export_xml_by_ids(&ids_usize, Path::new(&xml_path))
            .map_err(to_napi_err)
    }

    #[napi]
    pub fn export_animator(
        &self,
        animator_id: u32,
        clip_ids: Vec<u32>,
        output_dir: String,
        as_glb: bool,
    ) -> Result<String> {
        let clips: Vec<usize> = clip_ids.into_iter().map(|i| i as usize).collect();
        let out = self
            .session
            .read()
            .export_animator_with_clips(
                animator_id as usize,
                &clips,
                Path::new(&output_dir),
                as_glb,
            )
            .map_err(to_napi_err)?;
        Ok(out.to_string_lossy().into_owned())
    }

    #[napi]
    pub fn export_scene_split(
        &self,
        node_ids: Vec<u32>,
        clip_ids: Vec<u32>,
        output_dir: String,
        as_glb: bool,
    ) -> Result<String> {
        let nids: Vec<usize> = node_ids.into_iter().map(|i| i as usize).collect();
        let cids: Vec<usize> = clip_ids.into_iter().map(|i| i as usize).collect();
        let summary = self
            .session
            .read()
            .export_scene_objects_split(&nids, &cids, Path::new(&output_dir), as_glb)
            .map_err(to_napi_err)?;
        serde_json::to_string(&summary).map_err(to_napi_err)
    }

    #[napi]
    pub fn export_scene_all_split(&self, output_dir: String, as_glb: bool) -> Result<String> {
        let summary = self
            .session
            .read()
            .export_all_scene_objects_split(Path::new(&output_dir), as_glb)
            .map_err(to_napi_err)?;
        serde_json::to_string(&summary).map_err(to_napi_err)
    }

    #[napi]
    pub fn export_scene_merge(
        &self,
        node_ids: Vec<u32>,
        clip_ids: Vec<u32>,
        output_file: String,
        as_glb: bool,
    ) -> Result<()> {
        let nids: Vec<usize> = node_ids.into_iter().map(|i| i as usize).collect();
        let cids: Vec<usize> = clip_ids.into_iter().map(|i| i as usize).collect();
        self.session
            .read()
            .export_scene_objects_merge(&nids, &cids, Path::new(&output_file), as_glb)
            .map_err(to_napi_err)
    }

    #[napi]
    pub fn export_live2d(
        &self,
        moc_ids: Option<Vec<u32>>,
        clip_ids: Option<Vec<u32>>,
        output_dir: String,
    ) -> Result<String> {
        let m_vec = moc_ids.map(|v| v.into_iter().map(|i| i as usize).collect::<Vec<_>>());
        let c_vec = clip_ids.map(|v| v.into_iter().map(|i| i as usize).collect::<Vec<_>>());
        let summary = self
            .session
            .read()
            .export_live2d(m_vec.as_deref(), c_vec.as_deref(), Path::new(&output_dir))
            .map_err(to_napi_err)?;
        serde_json::to_string(&summary).map_err(to_napi_err)
    }

    #[napi]
    pub fn export_class_structures(&self, output_dir: String) -> Result<u32> {
        let count = self
            .session
            .read()
            .export_class_structures(Path::new(&output_dir))
            .map_err(to_napi_err)?;
        Ok(count as u32)
    }

    #[napi]
    pub fn extract_archives(
        &self,
        input_paths: Vec<String>,
        output_dir: String,
        is_folder: bool,
    ) -> Result<u32> {
        let session = self.session.read();
        let out_root = Path::new(&output_dir);
        let mut total = 0usize;
        if is_folder {
            for root_str in input_paths {
                let root = Path::new(&root_str);
                let mut files = Vec::new();
                collect_recursive(root, &mut files);
                for f in files {
                    let rel = f.strip_prefix(root).unwrap_or(&f);
                    let dest = out_root.join(format!(
                        "{}_unpacked",
                        rel.to_string_lossy()
                    ));
                    if let Ok(n) = session.manager.extract_archive_file(&f, &dest) {
                        total += n;
                    }
                }
            }
        } else {
            for p_str in input_paths {
                let p = Path::new(&p_str);
                let fname = p
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "bundle".into());
                let dest = out_root.join(format!("{fname}_unpacked"));
                total += session
                    .manager
                    .extract_archive_file(p, &dest)
                    .map_err(to_napi_err)?;
            }
        }
        Ok(total as u32)
    }

    #[napi]
    pub fn get_logs(&self) -> Result<String> {
        let logs = self.session.read().take_logs();
        serde_json::to_string(&logs).map_err(to_napi_err)
    }

    #[napi]
    pub fn clear_logs(&self) {
        self.session.read().clear_logs();
    }
}

fn collect_recursive(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            collect_recursive(&p, out);
        } else if p.is_file() {
            out.push(p);
        }
    }
}
