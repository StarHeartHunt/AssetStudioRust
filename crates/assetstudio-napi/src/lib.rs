use assetstudio_core::options::GameSpecificOptions;
use assetstudio_core::{CompressionType, TuanjieMeshParsingMode, UnityVersion};
use assetstudio_export::shader::SpirvDecompileTarget;
use assetstudio_export::sink::{sanitize_filename_component, sanitize_relative_dir};
use assetstudio_export::{
    AssetListQuery, ExportMode, ExportOptions, SpriteMaskMode, StudioSession,
};
use napi::bindgen_prelude::*;
use napi_derive::napi;
use parking_lot::{Mutex, RwLock};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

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

// =========================================================================
// Background AsyncTask definitions (keeps Electron main thread responsive!)
// Lock order (strict): load_mutex -> export_mutex -> session (RwLock)
// =========================================================================

fn check_session_rev(session_rev: &AtomicU64, expected_rev: u64) -> Result<()> {
    if session_rev.load(Ordering::SeqCst) != expected_rev {
        return Err(Error::from_reason(
            "Session changed while operation was queued",
        ));
    }
    Ok(())
}

pub struct LoadPathsTask {
    session: Arc<RwLock<StudioSession>>,
    load_epoch: Arc<AtomicU64>,
    session_rev: Arc<AtomicU64>,
    options_epoch: Arc<AtomicU64>,
    load_mutex: Arc<Mutex<()>>,
    expected_epoch: u64,
    paths: Vec<PathBuf>,
}

impl Task for LoadPathsTask {
    type Output = String;
    type JsValue = String;

    fn compute(&mut self) -> Result<Self::Output> {
        // Serialize heavy loads to avoid doubling peak RAM while NEVER holding
        // `session.write()` across disk I/O, decompression, or parsing.
        let _guard = self.load_mutex.lock();
        if self.load_epoch.load(Ordering::SeqCst) != self.expected_epoch {
            return Err(Error::from_reason(
                "Load superseded by a newer session operation",
            ));
        }

        let (
            options,
            display_all,
            build_tree_structure,
            explicit_types,
            logger,
            progress,
            start_opts_epoch,
        ) = {
            let s = self.session.read();
            (
                s.manager.options.clone(),
                s.display_all,
                s.build_tree_structure,
                s.explicit_include_types.clone(),
                s.shared_logger(),
                s.shared_progress(),
                self.options_epoch.load(Ordering::SeqCst),
            )
        };

        let staged = StudioSession::stage_load_paths(
            options,
            display_all,
            build_tree_structure,
            &explicit_types,
            logger,
            progress,
            &self.paths,
        )
        .map_err(to_napi_err)?;

        let mut s = self.session.write();
        if self.load_epoch.load(Ordering::SeqCst) != self.expected_epoch {
            return Err(Error::from_reason(
                "Load superseded by a newer session operation",
            ));
        }
        // Preserve any studio/game options edited by the user while staging was in progress
        let newer_options = if self.options_epoch.load(Ordering::SeqCst) != start_opts_epoch {
            Some(s.manager.options.clone())
        } else {
            None
        };
        let overview = s.apply_staged(staged);
        if let Some(opts) = newer_options {
            s.set_manager_options(opts);
        }
        self.session_rev.fetch_add(1, Ordering::SeqCst);
        serde_json::to_string(&overview).map_err(to_napi_err)
    }

    fn resolve(&mut self, _env: Env, output: Self::Output) -> Result<Self::JsValue> {
        Ok(output)
    }
}

pub struct ClearTask {
    session: Arc<RwLock<StudioSession>>,
    load_epoch: Arc<AtomicU64>,
    session_rev: Arc<AtomicU64>,
    load_mutex: Arc<Mutex<()>>,
    export_mutex: Arc<Mutex<()>>,
    expected_epoch: u64,
}

impl Task for ClearTask {
    type Output = ();
    type JsValue = ();

    fn compute(&mut self) -> Result<Self::Output> {
        let _load_guard = self.load_mutex.lock();
        if self.load_epoch.load(Ordering::SeqCst) != self.expected_epoch {
            return Ok(());
        }
        // Wait for any active export via `export_mutex` BEFORE acquiring `session.write()`
        // so writer-preferring RwLock never stalls main-thread reads behind an export!
        let _export_guard = self.export_mutex.lock();
        if self.load_epoch.load(Ordering::SeqCst) != self.expected_epoch {
            return Ok(());
        }
        let mut s = self.session.write();
        if self.load_epoch.load(Ordering::SeqCst) != self.expected_epoch {
            return Ok(());
        }
        s.clear();
        self.session_rev.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    fn resolve(&mut self, _env: Env, _: Self::Output) -> Result<Self::JsValue> {
        Ok(())
    }
}

pub struct SetStudioOptionsTask {
    session: Arc<RwLock<StudioSession>>,
    options_epoch: Arc<AtomicU64>,
    dto: StudioOptionsDto,
}

impl Task for SetStudioOptionsTask {
    type Output = ();
    type JsValue = ();

    fn compute(&mut self) -> Result<Self::Output> {
        let mut s = self.session.write();
        s.display_all = self.dto.display_all;
        s.build_tree_structure = self.dto.build_tree_structure;
        let mut opts = s.manager.options.clone();
        opts.parse_by_typetree = self.dto.parse_by_typetree;
        opts.mesh_pre_processing = self.dto.mesh_pre_processing;
        opts.decompress_to_disk = self.dto.decompress_to_disk;
        opts.custom_cache_path = self
            .dto
            .custom_cache_path
            .clone()
            .filter(|p| !p.trim().is_empty())
            .map(PathBuf::from);
        s.set_manager_options(opts);
        self.options_epoch.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    fn resolve(&mut self, _env: Env, _: Self::Output) -> Result<Self::JsValue> {
        Ok(())
    }
}

pub struct SetExportOptionsTask {
    session: Arc<RwLock<StudioSession>>,
    opts: ExportOptions,
}

impl Task for SetExportOptionsTask {
    type Output = ();
    type JsValue = ();

    fn compute(&mut self) -> Result<Self::Output> {
        self.session.write().export_options = self.opts.clone();
        Ok(())
    }

    fn resolve(&mut self, _env: Env, _: Self::Output) -> Result<Self::JsValue> {
        Ok(())
    }
}

pub struct SetGameOptionsTask {
    session: Arc<RwLock<StudioSession>>,
    options_epoch: Arc<AtomicU64>,
    dto: GameOptionsDto,
    parsed_version: Option<UnityVersion>,
}

impl Task for SetGameOptionsTask {
    type Output = ();
    type JsValue = ();

    fn compute(&mut self) -> Result<Self::Output> {
        let mut s = self.session.write();
        let g = &mut s.manager.options.game_specific;
        g.custom_unity_version = self.parsed_version.clone();
        g.bundles.custom_block_info_compression =
            parse_comp(&self.dto.custom_block_info_compression);
        g.bundles.custom_block_compression = parse_comp(&self.dto.custom_block_compression);
        g.meshes.tuanjie_mesh_parsing_mode = match self.dto.tuanjie_mesh_parsing_mode.as_str() {
            "Tuanjie" => TuanjieMeshParsingMode::Tuanjie,
            "Unity" => TuanjieMeshParsingMode::Unity,
            _ => TuanjieMeshParsingMode::Auto,
        };
        self.options_epoch.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    fn resolve(&mut self, _env: Env, _: Self::Output) -> Result<Self::JsValue> {
        Ok(())
    }
}

pub struct LoadAsmoTask {
    session: Arc<RwLock<StudioSession>>,
    options_epoch: Arc<AtomicU64>,
    path: PathBuf,
}

impl Task for LoadAsmoTask {
    type Output = String;
    type JsValue = String;

    fn compute(&mut self) -> Result<Self::Output> {
        let opts = GameSpecificOptions::load_asmo(&self.path).map_err(to_napi_err)?;
        let dto = GameOptionsDto {
            custom_unity_version: opts
                .custom_unity_version
                .as_ref()
                .map(|v| v.full_version.clone()),
            custom_block_info_compression: comp_to_str(opts.bundles.custom_block_info_compression),
            custom_block_compression: comp_to_str(opts.bundles.custom_block_compression),
            tuanjie_mesh_parsing_mode: format!("{:?}", opts.meshes.tuanjie_mesh_parsing_mode),
        };
        {
            let mut s = self.session.write();
            s.manager.options.game_specific = opts;
            self.options_epoch.fetch_add(1, Ordering::SeqCst);
        }
        serde_json::to_string(&dto).map_err(to_napi_err)
    }

    fn resolve(&mut self, _env: Env, output: Self::Output) -> Result<Self::JsValue> {
        Ok(output)
    }
}

pub struct SaveAsmoTask {
    session: Arc<RwLock<StudioSession>>,
    path: PathBuf,
}

impl Task for SaveAsmoTask {
    type Output = ();
    type JsValue = ();

    fn compute(&mut self) -> Result<Self::Output> {
        let opts = self.session.read().manager.options.game_specific.clone();
        opts.save_asmo(&self.path).map_err(to_napi_err)
    }

    fn resolve(&mut self, _env: Env, _: Self::Output) -> Result<Self::JsValue> {
        Ok(())
    }
}

pub struct QueryAssetsTask {
    session: Arc<RwLock<StudioSession>>,
    session_rev: Arc<AtomicU64>,
    expected_rev: u64,
    query: AssetListQuery,
}

impl Task for QueryAssetsTask {
    type Output = Vec<u32>;
    type JsValue = Vec<u32>;

    fn compute(&mut self) -> Result<Self::Output> {
        let session = self.session.read();
        check_session_rev(&self.session_rev, self.expected_rev)?;
        let ids = session.query_assets(&self.query).map_err(to_napi_err)?;
        Ok(ids.into_iter().map(|i| i as u32).collect())
    }

    fn resolve(&mut self, _env: Env, output: Self::Output) -> Result<Self::JsValue> {
        Ok(output)
    }
}

pub struct AssetPreviewTask {
    session: Arc<RwLock<StudioSession>>,
    session_rev: Arc<AtomicU64>,
    expected_rev: u64,
    asset_id: usize,
    channels: [bool; 4],
    sprite_keep_orig_size: bool,
    sprite_show_border: bool,
    mask_mode: SpriteMaskMode,
    shader_target: SpirvDecompileTarget,
}

impl Task for AssetPreviewTask {
    type Output = String;
    type JsValue = String;

    fn compute(&mut self) -> Result<Self::Output> {
        let session = self.session.read();
        check_session_rev(&self.session_rev, self.expected_rev)?;
        let payload = session
            .get_asset_preview_with_shader_target(
                self.asset_id,
                self.channels,
                self.sprite_keep_orig_size,
                self.sprite_show_border,
                self.mask_mode,
                self.shader_target,
            )
            .map_err(to_napi_err)?;
        serde_json::to_string(&payload).map_err(to_napi_err)
    }

    fn resolve(&mut self, _env: Env, output: Self::Output) -> Result<Self::JsValue> {
        Ok(output)
    }
}

pub struct AssetDumpTextTask {
    session: Arc<RwLock<StudioSession>>,
    session_rev: Arc<AtomicU64>,
    expected_rev: u64,
    asset_id: usize,
}

impl Task for AssetDumpTextTask {
    type Output = String;
    type JsValue = String;

    fn compute(&mut self) -> Result<Self::Output> {
        let session = self.session.read();
        check_session_rev(&self.session_rev, self.expected_rev)?;
        session
            .get_asset_dump_text(self.asset_id)
            .map_err(to_napi_err)
    }

    fn resolve(&mut self, _env: Env, output: Self::Output) -> Result<Self::JsValue> {
        Ok(output)
    }
}

pub struct AssetDumpJsonTask {
    session: Arc<RwLock<StudioSession>>,
    session_rev: Arc<AtomicU64>,
    expected_rev: u64,
    asset_id: usize,
}

impl Task for AssetDumpJsonTask {
    type Output = String;
    type JsValue = String;

    fn compute(&mut self) -> Result<Self::Output> {
        let session = self.session.read();
        check_session_rev(&self.session_rev, self.expected_rev)?;
        let val = session
            .get_asset_dump_json(self.asset_id)
            .map_err(to_napi_err)?;
        serde_json::to_string(&val).map_err(to_napi_err)
    }

    fn resolve(&mut self, _env: Env, output: Self::Output) -> Result<Self::JsValue> {
        Ok(output)
    }
}

pub struct ExportAssetsTask {
    session: Arc<RwLock<StudioSession>>,
    session_rev: Arc<AtomicU64>,
    export_mutex: Arc<Mutex<()>>,
    expected_rev: u64,
    ids: Vec<usize>,
    output_dir: PathBuf,
    mode: ExportMode,
}

impl Task for ExportAssetsTask {
    type Output = String;
    type JsValue = String;

    fn compute(&mut self) -> Result<Self::Output> {
        let _export_guard = self.export_mutex.lock();
        let s = self.session.read();
        check_session_rev(&self.session_rev, self.expected_rev)?;
        let summary = s
            .export_by_ids(&self.ids, &self.output_dir, self.mode)
            .map_err(to_napi_err)?;
        serde_json::to_string(&summary).map_err(to_napi_err)
    }

    fn resolve(&mut self, _env: Env, output: Self::Output) -> Result<Self::JsValue> {
        Ok(output)
    }
}

pub struct ExportXmlTask {
    session: Arc<RwLock<StudioSession>>,
    session_rev: Arc<AtomicU64>,
    export_mutex: Arc<Mutex<()>>,
    expected_rev: u64,
    ids: Vec<usize>,
    xml_path: PathBuf,
    overwrite: Option<bool>,
}

impl Task for ExportXmlTask {
    type Output = ();
    type JsValue = ();

    fn compute(&mut self) -> Result<Self::Output> {
        let _export_guard = self.export_mutex.lock();
        let s = self.session.read();
        check_session_rev(&self.session_rev, self.expected_rev)?;
        let overwrite = self
            .overwrite
            .unwrap_or(s.export_options.overwrite_existing_files);
        s.export_xml_by_ids_with_overwrite(&self.ids, &self.xml_path, overwrite)
            .map_err(to_napi_err)
    }

    fn resolve(&mut self, _env: Env, _: Self::Output) -> Result<Self::JsValue> {
        Ok(())
    }
}

pub struct ExportAnimatorTask {
    session: Arc<RwLock<StudioSession>>,
    session_rev: Arc<AtomicU64>,
    export_mutex: Arc<Mutex<()>>,
    expected_rev: u64,
    animator_id: usize,
    clip_ids: Vec<usize>,
    output_dir: PathBuf,
    as_glb: bool,
}

impl Task for ExportAnimatorTask {
    type Output = String;
    type JsValue = String;

    fn compute(&mut self) -> Result<Self::Output> {
        let _export_guard = self.export_mutex.lock();
        let s = self.session.read();
        check_session_rev(&self.session_rev, self.expected_rev)?;
        let out = s
            .export_animator_with_clips(
                self.animator_id,
                &self.clip_ids,
                &self.output_dir,
                self.as_glb,
            )
            .map_err(to_napi_err)?;
        Ok(out.to_string_lossy().into_owned())
    }

    fn resolve(&mut self, _env: Env, output: Self::Output) -> Result<Self::JsValue> {
        Ok(output)
    }
}

pub struct ExportSceneSplitTask {
    session: Arc<RwLock<StudioSession>>,
    session_rev: Arc<AtomicU64>,
    export_mutex: Arc<Mutex<()>>,
    expected_rev: u64,
    node_ids: Vec<usize>,
    clip_ids: Vec<usize>,
    output_dir: PathBuf,
    as_glb: bool,
}

impl Task for ExportSceneSplitTask {
    type Output = String;
    type JsValue = String;

    fn compute(&mut self) -> Result<Self::Output> {
        let _export_guard = self.export_mutex.lock();
        let s = self.session.read();
        check_session_rev(&self.session_rev, self.expected_rev)?;
        let summary = s
            .export_scene_objects_split(
                &self.node_ids,
                &self.clip_ids,
                &self.output_dir,
                self.as_glb,
            )
            .map_err(to_napi_err)?;
        serde_json::to_string(&summary).map_err(to_napi_err)
    }

    fn resolve(&mut self, _env: Env, output: Self::Output) -> Result<Self::JsValue> {
        Ok(output)
    }
}

pub struct ExportSceneAllSplitTask {
    session: Arc<RwLock<StudioSession>>,
    session_rev: Arc<AtomicU64>,
    export_mutex: Arc<Mutex<()>>,
    expected_rev: u64,
    output_dir: PathBuf,
    as_glb: bool,
}

impl Task for ExportSceneAllSplitTask {
    type Output = String;
    type JsValue = String;

    fn compute(&mut self) -> Result<Self::Output> {
        let _export_guard = self.export_mutex.lock();
        let s = self.session.read();
        check_session_rev(&self.session_rev, self.expected_rev)?;
        let summary = s
            .export_all_scene_objects_split(&self.output_dir, self.as_glb)
            .map_err(to_napi_err)?;
        serde_json::to_string(&summary).map_err(to_napi_err)
    }

    fn resolve(&mut self, _env: Env, output: Self::Output) -> Result<Self::JsValue> {
        Ok(output)
    }
}

pub struct ExportSceneMergeTask {
    session: Arc<RwLock<StudioSession>>,
    session_rev: Arc<AtomicU64>,
    export_mutex: Arc<Mutex<()>>,
    expected_rev: u64,
    node_ids: Vec<usize>,
    clip_ids: Vec<usize>,
    output_file: PathBuf,
    as_glb: bool,
    overwrite: Option<bool>,
}

impl Task for ExportSceneMergeTask {
    type Output = ();
    type JsValue = ();

    fn compute(&mut self) -> Result<Self::Output> {
        let _export_guard = self.export_mutex.lock();
        let s = self.session.read();
        check_session_rev(&self.session_rev, self.expected_rev)?;
        let overwrite = self
            .overwrite
            .unwrap_or(s.export_options.overwrite_existing_files);
        s.export_scene_objects_merge_with_overwrite(
            &self.node_ids,
            &self.clip_ids,
            &self.output_file,
            self.as_glb,
            overwrite,
        )
        .map_err(to_napi_err)
    }

    fn resolve(&mut self, _env: Env, _: Self::Output) -> Result<Self::JsValue> {
        Ok(())
    }
}

pub struct ExportLive2DTask {
    session: Arc<RwLock<StudioSession>>,
    session_rev: Arc<AtomicU64>,
    export_mutex: Arc<Mutex<()>>,
    expected_rev: u64,
    moc_ids: Option<Vec<usize>>,
    clip_ids: Option<Vec<usize>>,
    output_dir: PathBuf,
}

impl Task for ExportLive2DTask {
    type Output = String;
    type JsValue = String;

    fn compute(&mut self) -> Result<Self::Output> {
        let _export_guard = self.export_mutex.lock();
        let s = self.session.read();
        check_session_rev(&self.session_rev, self.expected_rev)?;
        let summary = s
            .export_live2d(
                self.moc_ids.as_deref(),
                self.clip_ids.as_deref(),
                &self.output_dir,
            )
            .map_err(to_napi_err)?;
        serde_json::to_string(&summary).map_err(to_napi_err)
    }

    fn resolve(&mut self, _env: Env, output: Self::Output) -> Result<Self::JsValue> {
        Ok(output)
    }
}

pub struct ExportClassStructuresTask {
    session: Arc<RwLock<StudioSession>>,
    session_rev: Arc<AtomicU64>,
    export_mutex: Arc<Mutex<()>>,
    expected_rev: u64,
    output_dir: PathBuf,
}

impl Task for ExportClassStructuresTask {
    type Output = u32;
    type JsValue = u32;

    fn compute(&mut self) -> Result<Self::Output> {
        let _export_guard = self.export_mutex.lock();
        let s = self.session.read();
        check_session_rev(&self.session_rev, self.expected_rev)?;
        let count = s
            .export_class_structures(&self.output_dir)
            .map_err(to_napi_err)?;
        Ok(count as u32)
    }

    fn resolve(&mut self, _env: Env, output: Self::Output) -> Result<Self::JsValue> {
        Ok(output)
    }
}

pub struct ExtractArchivesTask {
    session: Arc<RwLock<StudioSession>>,
    export_mutex: Arc<Mutex<()>>,
    input_paths: Vec<PathBuf>,
    output_dir: PathBuf,
    is_folder: bool,
}

impl Task for ExtractArchivesTask {
    type Output = u32;
    type JsValue = u32;

    fn compute(&mut self) -> Result<Self::Output> {
        let _export_guard = self.export_mutex.lock();
        let (overwrite, logger, options) = {
            let s = self.session.read();
            (
                s.export_options.overwrite_existing_files,
                s.shared_logger(),
                s.manager.options.clone(),
            )
        };
        let mut manager = assetstudio_core::AssetsManager::new();
        manager.options = options;
        manager.logger = logger.clone();

        let mut total_extracted = 0usize;
        let mut errors: Vec<String> = Vec::new();

        if self.is_folder {
            for root in &self.input_paths {
                if !root.exists() {
                    return Err(Error::from_reason(format!(
                        "Input folder does not exist: {}",
                        root.display()
                    )));
                }
                let mut files = Vec::new();
                collect_recursive(root, &mut files).map_err(to_napi_err)?;
                for f in files {
                    let rel = f.strip_prefix(root).unwrap_or(&f);
                    let rel_unpacked = build_unpacked_rel(rel);
                    match manager.extract_archive_file_under_root(
                        &f,
                        &self.output_dir,
                        &rel_unpacked,
                        overwrite,
                    ) {
                        Ok(s) => {
                            total_extracted += s.extracted;
                            for err in s.errors {
                                logger.error(format!("{}: {err}", f.display()));
                                errors.push(format!("{}: {err}", f.display()));
                            }
                        }
                        Err(e) => {
                            let msg = format!("{}: {e}", f.display());
                            logger.error(msg.clone());
                            errors.push(msg);
                        }
                    }
                }
            }
        } else {
            for p in &self.input_paths {
                if !p.exists() {
                    return Err(Error::from_reason(format!(
                        "Input file does not exist: {}",
                        p.display()
                    )));
                }
                let fname = p
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "bundle".into());
                let rel_unpacked =
                    PathBuf::from(format!("{}_unpacked", sanitize_filename_component(&fname)));
                let summary = manager
                    .extract_archive_file_under_root(p, &self.output_dir, &rel_unpacked, overwrite)
                    .map_err(to_napi_err)?;
                if summary.extracted == 0 && summary.skipped == 0 && summary.failed == 0 {
                    let msg = format!(
                        "{}: unsupported or empty archive (expected Unity Bundle or WebFile)",
                        p.display()
                    );
                    logger.error(msg.clone());
                    errors.push(msg);
                } else {
                    total_extracted += summary.extracted;
                    for err in summary.errors {
                        logger.error(format!("{}: {err}", p.display()));
                        errors.push(format!("{}: {err}", p.display()));
                    }
                }
            }
        }

        if !errors.is_empty() {
            return Err(Error::from_reason(if total_extracted > 0 {
                format!(
                    "Extracted {total_extracted} file(s), but {} error(s) occurred: {}",
                    errors.len(),
                    errors.join("; ")
                )
            } else {
                errors.join("; ")
            }));
        }
        Ok(total_extracted as u32)
    }

    fn resolve(&mut self, _env: Env, output: Self::Output) -> Result<Self::JsValue> {
        Ok(output)
    }
}

#[napi]
pub struct AssetStudioEngine {
    session: Arc<RwLock<StudioSession>>,
    load_epoch: Arc<AtomicU64>,
    session_rev: Arc<AtomicU64>,
    options_epoch: Arc<AtomicU64>,
    load_mutex: Arc<Mutex<()>>,
    export_mutex: Arc<Mutex<()>>,
}

#[napi]
impl AssetStudioEngine {
    #[napi(constructor)]
    pub fn new() -> Self {
        Self {
            session: Arc::new(RwLock::new(StudioSession::new())),
            load_epoch: Arc::new(AtomicU64::new(0)),
            session_rev: Arc::new(AtomicU64::new(0)),
            options_epoch: Arc::new(AtomicU64::new(0)),
            load_mutex: Arc::new(Mutex::new(())),
            export_mutex: Arc::new(Mutex::new(())),
        }
    }

    #[napi]
    pub fn load_paths(&self, paths: Vec<String>) -> AsyncTask<LoadPathsTask> {
        let expected_epoch = self.load_epoch.fetch_add(1, Ordering::SeqCst) + 1;
        AsyncTask::new(LoadPathsTask {
            session: self.session.clone(),
            load_epoch: self.load_epoch.clone(),
            session_rev: self.session_rev.clone(),
            options_epoch: self.options_epoch.clone(),
            load_mutex: self.load_mutex.clone(),
            expected_epoch,
            paths: paths.into_iter().map(PathBuf::from).collect(),
        })
    }

    #[napi]
    pub fn clear(&self) -> AsyncTask<ClearTask> {
        let expected_epoch = self.load_epoch.fetch_add(1, Ordering::SeqCst) + 1;
        self.session_rev.fetch_add(1, Ordering::SeqCst);
        AsyncTask::new(ClearTask {
            session: self.session.clone(),
            load_epoch: self.load_epoch.clone(),
            session_rev: self.session_rev.clone(),
            load_mutex: self.load_mutex.clone(),
            export_mutex: self.export_mutex.clone(),
            expected_epoch,
        })
    }

    #[napi]
    pub fn get_session_rev(&self) -> u32 {
        self.session_rev.load(Ordering::SeqCst) as u32
    }

    #[napi]
    pub fn get_overview(&self) -> Result<String> {
        let session = self.session.read();
        serde_json::to_string(&session.overview).map_err(to_napi_err)
    }

    #[napi]
    pub fn query_assets(&self, query_json: String) -> Result<AsyncTask<QueryAssetsTask>> {
        let query: AssetListQuery = serde_json::from_str(&query_json).map_err(to_napi_err)?;
        let expected_rev = self.session_rev.load(Ordering::SeqCst);
        Ok(AsyncTask::new(QueryAssetsTask {
            session: self.session.clone(),
            session_rev: self.session_rev.clone(),
            expected_rev,
            query,
        }))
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
    pub fn get_asset_preview(
        &self,
        asset_id: u32,
        opts_json: String,
        expected_rev: Option<u32>,
    ) -> Result<AsyncTask<AssetPreviewTask>> {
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
        let expected_rev = expected_rev
            .map(u64::from)
            .unwrap_or_else(|| self.session_rev.load(Ordering::SeqCst));
        Ok(AsyncTask::new(AssetPreviewTask {
            session: self.session.clone(),
            session_rev: self.session_rev.clone(),
            expected_rev,
            asset_id: asset_id as usize,
            channels: opts.channels,
            sprite_keep_orig_size: opts.sprite_keep_orig_size,
            sprite_show_border: opts.sprite_show_border,
            mask_mode,
            shader_target,
        }))
    }

    #[napi]
    pub fn get_asset_dump_text(
        &self,
        asset_id: u32,
        expected_rev: Option<u32>,
    ) -> AsyncTask<AssetDumpTextTask> {
        let expected_rev = expected_rev
            .map(u64::from)
            .unwrap_or_else(|| self.session_rev.load(Ordering::SeqCst));
        AsyncTask::new(AssetDumpTextTask {
            session: self.session.clone(),
            session_rev: self.session_rev.clone(),
            expected_rev,
            asset_id: asset_id as usize,
        })
    }

    #[napi]
    pub fn get_asset_dump_json(
        &self,
        asset_id: u32,
        expected_rev: Option<u32>,
    ) -> AsyncTask<AssetDumpJsonTask> {
        let expected_rev = expected_rev
            .map(u64::from)
            .unwrap_or_else(|| self.session_rev.load(Ordering::SeqCst));
        AsyncTask::new(AssetDumpJsonTask {
            session: self.session.clone(),
            session_rev: self.session_rev.clone(),
            expected_rev,
            asset_id: asset_id as usize,
        })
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
    pub fn set_studio_options(&self, json: String) -> Result<AsyncTask<SetStudioOptionsTask>> {
        let dto: StudioOptionsDto = serde_json::from_str(&json).map_err(to_napi_err)?;
        Ok(AsyncTask::new(SetStudioOptionsTask {
            session: self.session.clone(),
            options_epoch: self.options_epoch.clone(),
            dto,
        }))
    }

    #[napi]
    pub fn get_export_options(&self) -> Result<String> {
        let s = self.session.read();
        serde_json::to_string(&s.export_options).map_err(to_napi_err)
    }

    #[napi]
    pub fn set_export_options(&self, json: String) -> Result<AsyncTask<SetExportOptionsTask>> {
        let opts: ExportOptions = serde_json::from_str(&json).map_err(to_napi_err)?;
        Ok(AsyncTask::new(SetExportOptionsTask {
            session: self.session.clone(),
            opts,
        }))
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
    pub fn set_game_options(&self, json: String) -> Result<AsyncTask<SetGameOptionsTask>> {
        let dto: GameOptionsDto = serde_json::from_str(&json).map_err(to_napi_err)?;
        let parsed_version = match dto.custom_unity_version.as_deref().map(str::trim) {
            Some(v) if !v.is_empty() => Some(UnityVersion::parse(v).map_err(to_napi_err)?),
            _ => None,
        };
        Ok(AsyncTask::new(SetGameOptionsTask {
            session: self.session.clone(),
            options_epoch: self.options_epoch.clone(),
            dto,
            parsed_version,
        }))
    }

    #[napi]
    pub fn load_asmo_file(&self, path: String) -> AsyncTask<LoadAsmoTask> {
        AsyncTask::new(LoadAsmoTask {
            session: self.session.clone(),
            options_epoch: self.options_epoch.clone(),
            path: PathBuf::from(path),
        })
    }

    #[napi]
    pub fn save_asmo_file(&self, path: String) -> AsyncTask<SaveAsmoTask> {
        AsyncTask::new(SaveAsmoTask {
            session: self.session.clone(),
            path: PathBuf::from(path),
        })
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
        expected_rev: Option<u32>,
    ) -> AsyncTask<ExportAssetsTask> {
        let m = match mode.to_ascii_lowercase().as_str() {
            "raw" => ExportMode::Raw,
            "dump" => ExportMode::Dump,
            "jsondump" => ExportMode::JsonDump,
            _ => ExportMode::Convert,
        };
        let expected_rev = expected_rev
            .map(u64::from)
            .unwrap_or_else(|| self.session_rev.load(Ordering::SeqCst));
        AsyncTask::new(ExportAssetsTask {
            session: self.session.clone(),
            session_rev: self.session_rev.clone(),
            export_mutex: self.export_mutex.clone(),
            expected_rev,
            ids: ids.into_iter().map(|i| i as usize).collect(),
            output_dir: PathBuf::from(output_dir),
            mode: m,
        })
    }

    #[napi]
    pub fn export_assets_xml(
        &self,
        ids: Vec<u32>,
        xml_path: String,
        overwrite: Option<bool>,
        expected_rev: Option<u32>,
    ) -> AsyncTask<ExportXmlTask> {
        let expected_rev = expected_rev
            .map(u64::from)
            .unwrap_or_else(|| self.session_rev.load(Ordering::SeqCst));
        AsyncTask::new(ExportXmlTask {
            session: self.session.clone(),
            session_rev: self.session_rev.clone(),
            export_mutex: self.export_mutex.clone(),
            expected_rev,
            ids: ids.into_iter().map(|i| i as usize).collect(),
            xml_path: PathBuf::from(xml_path),
            overwrite,
        })
    }

    #[napi]
    pub fn export_animator(
        &self,
        animator_id: u32,
        clip_ids: Vec<u32>,
        output_dir: String,
        as_glb: bool,
        expected_rev: Option<u32>,
    ) -> AsyncTask<ExportAnimatorTask> {
        let expected_rev = expected_rev
            .map(u64::from)
            .unwrap_or_else(|| self.session_rev.load(Ordering::SeqCst));
        AsyncTask::new(ExportAnimatorTask {
            session: self.session.clone(),
            session_rev: self.session_rev.clone(),
            export_mutex: self.export_mutex.clone(),
            expected_rev,
            animator_id: animator_id as usize,
            clip_ids: clip_ids.into_iter().map(|i| i as usize).collect(),
            output_dir: PathBuf::from(output_dir),
            as_glb,
        })
    }

    #[napi]
    pub fn export_scene_split(
        &self,
        node_ids: Vec<u32>,
        clip_ids: Vec<u32>,
        output_dir: String,
        as_glb: bool,
        expected_rev: Option<u32>,
    ) -> AsyncTask<ExportSceneSplitTask> {
        let expected_rev = expected_rev
            .map(u64::from)
            .unwrap_or_else(|| self.session_rev.load(Ordering::SeqCst));
        AsyncTask::new(ExportSceneSplitTask {
            session: self.session.clone(),
            session_rev: self.session_rev.clone(),
            export_mutex: self.export_mutex.clone(),
            expected_rev,
            node_ids: node_ids.into_iter().map(|i| i as usize).collect(),
            clip_ids: clip_ids.into_iter().map(|i| i as usize).collect(),
            output_dir: PathBuf::from(output_dir),
            as_glb,
        })
    }

    #[napi]
    pub fn export_scene_all_split(
        &self,
        output_dir: String,
        as_glb: bool,
        expected_rev: Option<u32>,
    ) -> AsyncTask<ExportSceneAllSplitTask> {
        let expected_rev = expected_rev
            .map(u64::from)
            .unwrap_or_else(|| self.session_rev.load(Ordering::SeqCst));
        AsyncTask::new(ExportSceneAllSplitTask {
            session: self.session.clone(),
            session_rev: self.session_rev.clone(),
            export_mutex: self.export_mutex.clone(),
            expected_rev,
            output_dir: PathBuf::from(output_dir),
            as_glb,
        })
    }

    #[napi]
    pub fn export_scene_merge(
        &self,
        node_ids: Vec<u32>,
        clip_ids: Vec<u32>,
        output_file: String,
        as_glb: bool,
        overwrite: Option<bool>,
        expected_rev: Option<u32>,
    ) -> AsyncTask<ExportSceneMergeTask> {
        let expected_rev = expected_rev
            .map(u64::from)
            .unwrap_or_else(|| self.session_rev.load(Ordering::SeqCst));
        AsyncTask::new(ExportSceneMergeTask {
            session: self.session.clone(),
            session_rev: self.session_rev.clone(),
            export_mutex: self.export_mutex.clone(),
            expected_rev,
            node_ids: node_ids.into_iter().map(|i| i as usize).collect(),
            clip_ids: clip_ids.into_iter().map(|i| i as usize).collect(),
            output_file: PathBuf::from(output_file),
            as_glb,
            overwrite,
        })
    }

    #[napi]
    pub fn export_live2d(
        &self,
        moc_ids: Option<Vec<u32>>,
        clip_ids: Option<Vec<u32>>,
        output_dir: String,
        expected_rev: Option<u32>,
    ) -> AsyncTask<ExportLive2DTask> {
        let expected_rev = expected_rev
            .map(u64::from)
            .unwrap_or_else(|| self.session_rev.load(Ordering::SeqCst));
        AsyncTask::new(ExportLive2DTask {
            session: self.session.clone(),
            session_rev: self.session_rev.clone(),
            export_mutex: self.export_mutex.clone(),
            expected_rev,
            moc_ids: moc_ids.map(|v| v.into_iter().map(|i| i as usize).collect()),
            clip_ids: clip_ids.map(|v| v.into_iter().map(|i| i as usize).collect()),
            output_dir: PathBuf::from(output_dir),
        })
    }

    #[napi]
    pub fn export_class_structures(&self, output_dir: String) -> AsyncTask<ExportClassStructuresTask> {
        let expected_rev = self.session_rev.load(Ordering::SeqCst);
        AsyncTask::new(ExportClassStructuresTask {
            session: self.session.clone(),
            session_rev: self.session_rev.clone(),
            export_mutex: self.export_mutex.clone(),
            expected_rev,
            output_dir: PathBuf::from(output_dir),
        })
    }

    #[napi]
    pub fn extract_archives(
        &self,
        input_paths: Vec<String>,
        output_dir: String,
        is_folder: bool,
    ) -> AsyncTask<ExtractArchivesTask> {
        AsyncTask::new(ExtractArchivesTask {
            session: self.session.clone(),
            export_mutex: self.export_mutex.clone(),
            input_paths: input_paths.into_iter().map(PathBuf::from).collect(),
            output_dir: PathBuf::from(output_dir),
            is_folder,
        })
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

fn collect_recursive(dir: &Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(dir)?
        .filter_map(|e| e.ok().map(|entry| entry.path()))
        .collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            collect_recursive(&p, out)?;
        } else if p.is_file() {
            out.push(p);
        }
    }
    Ok(())
}

fn build_unpacked_rel(rel: &Path) -> PathBuf {
    let rel_str = rel.to_string_lossy().replace('\\', "/");
    let mut safe_rel = sanitize_relative_dir(&rel_str);
    let file_part = safe_rel
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "archive".to_string());
    if safe_rel.as_os_str().is_empty() {
        PathBuf::from(format!("{file_part}_unpacked"))
    } else {
        safe_rel.set_file_name(format!("{file_part}_unpacked"));
        safe_rel
    }
}
