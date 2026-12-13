use crate::assembly::AssemblyLoader;
use crate::audio::extract_audio_clip;
use crate::fbx::{FbxSettings, export_fbx_with_sink, export_glb_with_sink};
use crate::live2d::{Live2DOptions, sanitize_filename};
use crate::mesh_obj::export_mesh_obj;
use crate::model::ModelConverter;
use crate::shader::convert_shader;
use crate::sink::{ExportSink, FsSink};
use crate::sprite::{SpriteMaskMode, compute_sprite_hash, render_sprite};
use crate::texture::{ImageFormat, decode_texture2d, encode_image};
use assetstudio_core::class_id::ClassIDType;
use assetstudio_core::classes::{ObjectKey, ParsedObject};
use assetstudio_core::{AssetsManager, Result};
use parking_lot::Mutex;
#[cfg(not(target_arch = "wasm32"))]
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AssetGroupOption {
    TypeName = 0,
    ContainerPath = 1,
    ContainerPathFull = 2,
    SourceFileName = 3,
    SceneHierarchy = 4,
    DoNotGroup = 5,
}

impl Default for AssetGroupOption {
    fn default() -> Self {
        Self::TypeName
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FilenameFormat {
    AssetName = 0,
    AssetNamePathId = 1,
    PathId = 2,
    AssetNameHash = 3,
}

impl Default for FilenameFormat {
    fn default() -> Self {
        Self::AssetName
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExportMode {
    Convert,
    Raw,
    Dump,
    JsonDump,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExportOptions {
    pub asset_group_option: AssetGroupOption,
    pub filename_format: FilenameFormat,
    pub restore_extension_name: bool,
    pub overwrite_existing_files: bool,
    pub open_after_export: bool,
    pub parallel_export: bool,
    pub parallel_export_count: usize,
    pub convert_audio: bool,
    pub raw_byte_array_from_mono: bool,
    pub convert_texture: bool,
    pub image_format: ImageFormat,
    pub export_sprite_with_mask: bool,
    pub keep_sprite_size: bool,
    pub fbx_settings: FbxSettings,
    pub live2d_options: Live2DOptions,
}

impl Default for ExportOptions {
    fn default() -> Self {
        let cpus = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4);
        Self {
            asset_group_option: AssetGroupOption::TypeName,
            filename_format: FilenameFormat::AssetName,
            restore_extension_name: true,
            overwrite_existing_files: false,
            open_after_export: true,
            parallel_export: true,
            parallel_export_count: cpus.saturating_sub(1).max(1),
            convert_audio: true,
            raw_byte_array_from_mono: false,
            convert_texture: true,
            image_format: ImageFormat::Png,
            export_sprite_with_mask: true,
            keep_sprite_size: true,
            fbx_settings: FbxSettings::default(),
            live2d_options: Live2DOptions::default(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExportItemRef {
    pub id: usize,
    pub key: ObjectKey,
    pub array_layer: Option<usize>,
    pub name: String,
    pub container: String,
    pub type_string: String,
    pub class_type: ClassIDType,
    pub source_file_name: String,
    pub tree_node_path: String,
    pub full_size: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ExportSummary {
    pub exported: usize,
    pub skipped: usize,
    pub failed: usize,
    pub errors: Vec<String>,
}

pub fn export_assets(
    manager: &AssetsManager,
    assembly_loader: &AssemblyLoader,
    items: &[ExportItemRef],
    output_dir: &Path,
    mode: ExportMode,
    options: &ExportOptions,
) -> Result<ExportSummary> {
    export_assets_with_sink(manager, assembly_loader, items, output_dir, mode, options, &FsSink)
}

pub fn export_assets_with_sink(
    manager: &AssetsManager,
    assembly_loader: &AssemblyLoader,
    items: &[ExportItemRef],
    output_dir: &Path,
    mode: ExportMode,
    options: &ExportOptions,
    sink: &dyn ExportSink,
) -> Result<ExportSummary> {
    sink.create_dir_all(output_dir)?;

    // Deduplicate Texture2DArray if its synthetic Texture2DArrayImage layers are already selected
    let array_layer_parents: HashSet<ObjectKey> = items
        .iter()
        .filter(|it| it.array_layer.is_some())
        .map(|it| it.key)
        .collect();
    let filtered: Vec<&ExportItemRef> = items
        .iter()
        .filter(|it| {
            !(it.class_type == ClassIDType::Texture2DArray
                && it.array_layer.is_none()
                && array_layer_parents.contains(&it.key))
        })
        .collect();

    let exported = AtomicUsize::new(0);
    let skipped = AtomicUsize::new(0);
    let failed = AtomicUsize::new(0);
    let errors: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let claimed_paths: Mutex<HashSet<PathBuf>> = Mutex::new(HashSet::new());

    let run_one = |item: &ExportItemRef| {
        let res = match mode {
            ExportMode::Convert => export_single_convert(
                manager,
                assembly_loader,
                item,
                output_dir,
                options,
                &claimed_paths,
                sink,
            ),
            ExportMode::Raw => {
                export_single_raw(manager, item, output_dir, options, &claimed_paths, sink)
            }
            ExportMode::Dump => export_single_dump(
                manager,
                assembly_loader,
                item,
                output_dir,
                options,
                &claimed_paths,
                sink,
            ),
            ExportMode::JsonDump => export_single_json_dump(
                manager,
                assembly_loader,
                item,
                output_dir,
                options,
                &claimed_paths,
                sink,
            ),
        };
        match res {
            Ok(true) => {
                exported.fetch_add(1, Ordering::Relaxed);
            }
            Ok(false) => {
                skipped.fetch_add(1, Ordering::Relaxed);
            }
            Err(e) => {
                failed.fetch_add(1, Ordering::Relaxed);
                let mut errs = errors.lock();
                if errs.len() < 100 {
                    errs.push(format!("{} ({}): {e}", item.name, item.type_string));
                }
            }
        }
    };

    // Split parallel-safe media types vs sequential types (exact AssetStudioMod design)
    let (parallel_items, seq_items): (Vec<&ExportItemRef>, Vec<&ExportItemRef>) =
        if mode == ExportMode::Convert && options.parallel_export && options.parallel_export_count > 1
        {
            filtered.into_iter().partition(|it| {
                matches!(
                    it.class_type,
                    ClassIDType::Texture2D
                        | ClassIDType::Texture2DArray
                        | ClassIDType::Texture2DArrayImage
                        | ClassIDType::Sprite
                        | ClassIDType::AudioClip
                )
            })
        } else {
            (Vec::new(), filtered)
        };

    if !parallel_items.is_empty() {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let pool = rayon::ThreadPoolBuilder::new()
                .num_threads(options.parallel_export_count.max(1))
                .build();
            if let Ok(pool) = pool {
                pool.install(|| {
                    parallel_items.par_iter().for_each(|it| run_one(it));
                });
            } else {
                for it in parallel_items {
                    run_one(it);
                }
            }
        }
        #[cfg(target_arch = "wasm32")]
        {
            for it in parallel_items {
                run_one(it);
            }
        }
    }

    for it in seq_items {
        run_one(it);
    }

    Ok(ExportSummary {
        exported: exported.load(Ordering::Relaxed),
        skipped: skipped.load(Ordering::Relaxed),
        failed: failed.load(Ordering::Relaxed),
        errors: errors.into_inner(),
    })
}

fn resolve_export_dir(
    output_dir: &Path,
    item: &ExportItemRef,
    group_opt: AssetGroupOption,
) -> PathBuf {
    match group_opt {
        AssetGroupOption::TypeName => output_dir.join(&item.type_string),
        AssetGroupOption::ContainerPath => {
            if !item.container.is_empty() {
                if let Some(parent) = Path::new(&item.container).parent() {
                    let rel = parent
                        .to_string_lossy()
                        .trim_start_matches('/')
                        .replace("..", "_");
                    if !rel.is_empty() {
                        return output_dir.join(rel);
                    }
                }
            }
            output_dir.join(&item.type_string)
        }
        AssetGroupOption::ContainerPathFull => {
            if !item.container.is_empty() {
                let p = Path::new(&item.container);
                let rel = p
                    .with_extension("")
                    .to_string_lossy()
                    .trim_start_matches('/')
                    .replace("..", "_");
                if !rel.is_empty() {
                    return output_dir.join(rel);
                }
            }
            output_dir.join(&item.type_string)
        }
        AssetGroupOption::SourceFileName => {
            let folder = format!("{}_export", sanitize_filename(&item.source_file_name));
            output_dir.join(folder)
        }
        AssetGroupOption::SceneHierarchy => {
            if !item.tree_node_path.is_empty() {
                output_dir.join(item.tree_node_path.trim_start_matches('/'))
            } else {
                output_dir.join("_sceneRoot").join(&item.type_string)
            }
        }
        AssetGroupOption::DoNotGroup => output_dir.to_path_buf(),
    }
}

#[allow(clippy::too_many_arguments)]
fn reserve_output_path(
    dir: &Path,
    base_name: &str,
    ext: &str,
    item: &ExportItemRef,
    options: &ExportOptions,
    image_hash: Option<u64>,
    claimed: &Mutex<HashSet<PathBuf>>,
    sink: &dyn ExportSink,
) -> Result<Option<PathBuf>> {
    sink.create_dir_all(dir)?;
    let clean_base = sanitize_filename(base_name);
    let formatted = match options.filename_format {
        FilenameFormat::AssetName => clean_base.clone(),
        FilenameFormat::AssetNamePathId => format!("{clean_base} @{}", item.key.path_id),
        FilenameFormat::PathId => format!("{}", item.key.path_id),
        FilenameFormat::AssetNameHash => {
            if let Some(h) = image_hash {
                format!("{clean_base} @{h:x}")
            } else {
                clean_base.clone()
            }
        }
    };

    let mut guard = claimed.lock();
    let mut candidate = dir.join(format!("{formatted}{ext}"));
    let mut counter = 1usize;
    while guard.contains(&candidate) {
        candidate = dir.join(format!("{formatted} #{counter}{ext}"));
        counter += 1;
    }
    if sink.exists(&candidate) && !options.overwrite_existing_files {
        return Ok(None);
    }
    guard.insert(candidate.clone());
    Ok(Some(candidate))
}

#[allow(clippy::too_many_arguments)]
fn export_single_convert(
    manager: &AssetsManager,
    assembly_loader: &AssemblyLoader,
    item: &ExportItemRef,
    output_dir: &Path,
    options: &ExportOptions,
    claimed: &Mutex<HashSet<PathBuf>>,
    sink: &dyn ExportSink,
) -> Result<bool> {
    let dir = resolve_export_dir(output_dir, item, options.asset_group_option);
    let Some(obj) = manager.objects.get(&item.key) else {
        return Ok(false);
    };

    // Synthetic Texture2DArrayImage slice
    if let Some(layer) = item.array_layer {
        if let ParsedObject::Texture2DArray(arr) = &obj.parsed {
            if let Some(slice_tex) = arr.slice_layer(layer) {
                return export_texture2d_obj(&slice_tex, item, &dir, options, claimed, sink);
            }
        }
        return Ok(false);
    }

    match &obj.parsed {
        ParsedObject::Texture2D(tex) => {
            export_texture2d_obj(tex, item, &dir, options, claimed, sink)
        }
        ParsedObject::Texture2DArray(arr) => {
            let mut exported_any = false;
            for layer in 0..arr.depth.max(0) as usize {
                if let Some(slice_tex) = arr.slice_layer(layer) {
                    let mut layer_item = item.clone();
                    layer_item.name = slice_tex.name.clone();
                    if export_texture2d_obj(&slice_tex, &layer_item, &dir, options, claimed, sink)? {
                        exported_any = true;
                    }
                }
            }
            Ok(exported_any)
        }
        ParsedObject::Sprite(sp) => {
            let mask_mode = if options.export_sprite_with_mask {
                SpriteMaskMode::On
            } else {
                SpriteMaskMode::Off
            };
            let hash = if options.filename_format == FilenameFormat::AssetNameHash {
                compute_sprite_hash(manager, item.key, sp, options.keep_sprite_size, mask_mode).ok()
            } else {
                None
            };
            let img = render_sprite(manager, item.key, sp, options.keep_sprite_size, mask_mode)?;
            let encoded = encode_image(&img, options.image_format)?;
            let ext = options.image_format.extension();
            if let Some(path) =
                reserve_output_path(&dir, &item.name, ext, item, options, hash, claimed, sink)?
            {
                sink.write_file(&path, &encoded)?;
                return Ok(true);
            }
            Ok(false)
        }
        ParsedObject::AudioClip(clip) => {
            let decoded = extract_audio_clip(clip, options.convert_audio)?;
            if let Some(path) = reserve_output_path(
                &dir,
                &item.name,
                &decoded.extension,
                item,
                options,
                None,
                claimed,
                sink,
            )? {
                sink.write_file(&path, &decoded.bytes)?;
                return Ok(true);
            }
            Ok(false)
        }
        ParsedObject::Mesh(mesh) => {
            let mut m = mesh.clone();
            let obj_text = export_mesh_obj(&mut m)?;
            if let Some(path) =
                reserve_output_path(&dir, &item.name, ".obj", item, options, None, claimed, sink)?
            {
                sink.write_file(&path, obj_text.as_bytes())?;
                return Ok(true);
            }
            Ok(false)
        }
        ParsedObject::TextAsset(ta) => {
            let ext = if options.restore_extension_name {
                if Path::new(&ta.name).extension().is_some() {
                    String::new()
                } else if let Some(cext) = Path::new(&item.container).extension().and_then(|e| e.to_str()) {
                    format!(".{cext}")
                } else {
                    ".txt".to_string()
                }
            } else {
                ".txt".to_string()
            };
            if let Some(path) =
                reserve_output_path(&dir, &item.name, &ext, item, options, None, claimed, sink)?
            {
                sink.write_file(&path, &ta.script)?;
                return Ok(true);
            }
            Ok(false)
        }
        ParsedObject::Shader(sh) => {
            let text = convert_shader(sh);
            if let Some(path) = reserve_output_path(
                &dir,
                &item.name,
                ".shader",
                item,
                options,
                None,
                claimed,
                sink,
            )? {
                sink.write_file(&path, text.as_bytes())?;
                return Ok(true);
            }
            Ok(false)
        }
        ParsedObject::Font(f) => {
            if f.font_data.is_empty() {
                return Ok(false);
            }
            let ext = if f.font_data.len() >= 4 && &f.font_data[0..4] == b"OTTO" {
                ".otf"
            } else {
                ".ttf"
            };
            if let Some(path) =
                reserve_output_path(&dir, &item.name, ext, item, options, None, claimed, sink)?
            {
                sink.write_file(&path, &f.font_data)?;
                return Ok(true);
            }
            Ok(false)
        }
        ParsedObject::MovieTexture(mt) => {
            if mt.movie_data.is_empty() {
                return Ok(false);
            }
            if let Some(path) =
                reserve_output_path(&dir, &item.name, ".ogv", item, options, None, claimed, sink)?
            {
                sink.write_file(&path, &mt.movie_data)?;
                return Ok(true);
            }
            Ok(false)
        }
        ParsedObject::VideoClip(vc) => {
            let data = vc.video_data.get_data()?;
            if data.is_empty() {
                return Ok(false);
            }
            let ext = Path::new(&vc.original_path)
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| format!(".{e}"))
                .unwrap_or_else(|| ".mp4".to_string());
            if let Some(path) =
                reserve_output_path(&dir, &item.name, &ext, item, options, None, claimed, sink)?
            {
                sink.write_file(&path, &data)?;
                return Ok(true);
            }
            Ok(false)
        }
        ParsedObject::MonoBehaviour(mb) => {
            let gen_tt = if manager
                .make_object_reader(item.key)
                .and_then(|r| r.serialized_type.as_ref().and_then(|s| s.type_tree.as_ref()).map(|_| ()))
                .is_none()
            {
                assembly_loader.generate_typetree(manager, item.key, mb)
            } else {
                None
            };
            let Some(val) = manager.dump_object_json(item.key, gen_tt.as_ref()) else {
                return Ok(false);
            };
            let pretty = serde_json::to_string_pretty(&val)?;
            if let Some(path) =
                reserve_output_path(&dir, &item.name, ".json", item, options, None, claimed, sink)?
            {
                sink.write_file(&path, pretty.as_bytes())?;
                return Ok(true);
            }
            Ok(false)
        }
        ParsedObject::Animator(_) => {
            let model = ModelConverter::convert_animator(
                manager,
                item.key,
                options.image_format,
                None,
            )?;
            let sub_dir = dir.join(sanitize_filename(&item.name));
            sink.create_dir_all(&sub_dir)?;
            let fbx_path = sub_dir.join(format!("{}.fbx", sanitize_filename(&item.name)));
            export_fbx_with_sink(&model, &fbx_path, &options.fbx_settings, sink)?;
            if options.fbx_settings.dump_materials {
                dump_model_materials_with_sink(manager, &model, &sub_dir, sink)?;
            }
            Ok(true)
        }
        ParsedObject::AnimationClip(_) => Ok(false),
        _ => export_single_raw(manager, item, output_dir, options, claimed, sink),
    }
}

fn export_texture2d_obj(
    tex: &assetstudio_core::classes::Texture2D,
    item: &ExportItemRef,
    dir: &Path,
    options: &ExportOptions,
    claimed: &Mutex<HashSet<PathBuf>>,
    sink: &dyn ExportSink,
) -> Result<bool> {
    if !options.convert_texture {
        let raw = tex.image_data.get_data()?;
        if let Some(path) =
            reserve_output_path(dir, &item.name, ".tex", item, options, None, claimed, sink)?
        {
            sink.write_file(&path, &raw)?;
            return Ok(true);
        }
        return Ok(false);
    }

    let hash = if options.filename_format == FilenameFormat::AssetNameHash {
        tex.image_data.hash_xxh3().ok()
    } else {
        None
    };

    // Pass-through for Tuanjie PNG/WebP matching target format
    let (bytes, ext) = if (options.image_format == ImageFormat::Png && tex.texture_format.is_png())
        || (options.image_format == ImageFormat::Webp && tex.texture_format.is_webp())
    {
        (tex.image_data.get_data()?, options.image_format.extension())
    } else {
        let img = decode_texture2d(tex, true)?;
        (encode_image(&img, options.image_format)?, options.image_format.extension())
    };

    if let Some(path) =
        reserve_output_path(dir, &item.name, ext, item, options, hash, claimed, sink)?
    {
        sink.write_file(&path, &bytes)?;
        return Ok(true);
    }
    Ok(false)
}

fn export_single_raw(
    manager: &AssetsManager,
    item: &ExportItemRef,
    output_dir: &Path,
    options: &ExportOptions,
    claimed: &Mutex<HashSet<PathBuf>>,
    sink: &dyn ExportSink,
) -> Result<bool> {
    let dir = resolve_export_dir(output_dir, item, options.asset_group_option);
    let Some(mut reader) = manager.make_object_reader(item.key) else {
        return Ok(false);
    };
    let raw = reader.read_raw_object_bytes()?;
    let Some(path) =
        reserve_output_path(&dir, &item.name, ".dat", item, options, None, claimed, sink)?
    else {
        return Ok(false);
    };

    // AssetStudioMod: extract leading byte array from MonoBehaviour if enabled
    if options.raw_byte_array_from_mono {
        if let Some(ParsedObject::MonoBehaviour(mb)) =
            manager.objects.get(&item.key).map(|o| &o.parsed)
        {
            reader.set_position(mb.data_offset);
            if let Ok(arr_len) = reader.read_i32() {
                if arr_len > 0 && (arr_len as i64) <= reader.remaining() {
                    if let Ok(extracted) = reader.read_bytes(arr_len as usize) {
                        let ext_path = path.with_file_name(format!(
                            "{}_extracted.dat",
                            path.file_stem().unwrap_or_default().to_string_lossy()
                        ));
                        sink.write_file(&ext_path, &extracted)?;
                    }
                }
            }
        }
    }

    sink.write_file(&path, &raw)?;

    // Companion streamed resource data (`_data.dat`)
    if let Some(obj) = manager.objects.get(&item.key) {
        let streamed_bytes = match &obj.parsed {
            ParsedObject::Texture2D(t) if t.image_data.is_external() => t.image_data.get_data().ok(),
            ParsedObject::AudioClip(a) if a.audio_data.is_external() => a.audio_data.get_data().ok(),
            ParsedObject::VideoClip(v) if v.video_data.is_external() => v.video_data.get_data().ok(),
            _ => None,
        };
        if let Some(bytes) = streamed_bytes {
            let data_path = path.with_file_name(format!(
                "{}_data.dat",
                path.file_stem().unwrap_or_default().to_string_lossy()
            ));
            sink.write_file(&data_path, &bytes)?;
        }
    }

    Ok(true)
}

#[allow(clippy::too_many_arguments)]
fn export_single_dump(
    manager: &AssetsManager,
    assembly_loader: &AssemblyLoader,
    item: &ExportItemRef,
    output_dir: &Path,
    options: &ExportOptions,
    claimed: &Mutex<HashSet<PathBuf>>,
    sink: &dyn ExportSink,
) -> Result<bool> {
    let dir = resolve_export_dir(output_dir, item, options.asset_group_option);
    let gen_tt = resolve_monobehaviour_typetree(manager, assembly_loader, item.key);
    let text = manager
        .dump_object_text(item.key, gen_tt.as_ref())
        .or_else(|| {
            manager
                .dump_object_json(item.key, gen_tt.as_ref())
                .and_then(|v| serde_json::to_string_pretty(&v).ok())
        });
    let Some(text) = text else {
        return Ok(false);
    };
    if let Some(path) =
        reserve_output_path(&dir, &item.name, ".txt", item, options, None, claimed, sink)?
    {
        sink.write_file(&path, text.as_bytes())?;
        return Ok(true);
    }
    Ok(false)
}

#[allow(clippy::too_many_arguments)]
fn export_single_json_dump(
    manager: &AssetsManager,
    assembly_loader: &AssemblyLoader,
    item: &ExportItemRef,
    output_dir: &Path,
    options: &ExportOptions,
    claimed: &Mutex<HashSet<PathBuf>>,
    sink: &dyn ExportSink,
) -> Result<bool> {
    let dir = resolve_export_dir(output_dir, item, options.asset_group_option);
    let gen_tt = resolve_monobehaviour_typetree(manager, assembly_loader, item.key);
    let Some(val) = manager.dump_object_json(item.key, gen_tt.as_ref()) else {
        return Ok(false);
    };
    let text = serde_json::to_string_pretty(&val)?;
    if let Some(path) =
        reserve_output_path(&dir, &item.name, ".json", item, options, None, claimed, sink)?
    {
        sink.write_file(&path, text.as_bytes())?;
        return Ok(true);
    }
    Ok(false)
}

pub fn resolve_monobehaviour_typetree(
    manager: &AssetsManager,
    assembly_loader: &AssemblyLoader,
    key: ObjectKey,
) -> Option<assetstudio_core::TypeTree> {
    let has_embedded = manager
        .make_object_reader(key)
        .and_then(|r| r.serialized_type.as_ref().and_then(|s| s.type_tree.as_ref()).map(|_| ()))
        .is_some();
    if has_embedded {
        return None;
    }
    if let Some(ParsedObject::MonoBehaviour(mb)) = manager.objects.get(&key).map(|o| &o.parsed) {
        return assembly_loader.generate_typetree(manager, key, mb);
    }
    None
}

pub fn dump_model_materials(
    manager: &AssetsManager,
    model: &crate::model::ImportedModel,
    fbx_dir: &Path,
) -> Result<()> {
    dump_model_materials_with_sink(manager, model, fbx_dir, &FsSink)
}

pub fn dump_model_materials_with_sink(
    manager: &AssetsManager,
    model: &crate::model::ImportedModel,
    fbx_dir: &Path,
    sink: &dyn ExportSink,
) -> Result<()> {
    if model.materials.is_empty() {
        return Ok(());
    }
    let mat_dir = fbx_dir.join("Materials");
    sink.create_dir_all(&mat_dir)?;
    for mat in &model.materials {
        if let Some(val) = manager.dump_object_json(mat.object_key, None) {
            let p = mat_dir.join(format!("{}.json", sanitize_filename(&mat.name)));
            sink.write_file(&p, serde_json::to_string_pretty(&val)?.as_bytes())?;
        }
    }
    Ok(())
}

/// Builds `assets.xml` string matching AssetStudio / AssetStudioMod's exact XML schema.
pub fn build_assets_xml(items: &[ExportItemRef], filename_label: &str) -> String {
    let now = chrono::Utc::now().format("%Y-%m-%dT%H:%M:%S");
    let mut xml = String::with_capacity(items.len() * 200);
    xml.push_str("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n");
    xml.push_str(&format!(
        "<Assets filename=\"{}\" createdAt=\"{now}\">\n",
        xml_escape(filename_label)
    ));
    for it in items {
        xml.push_str("  <Asset>\n");
        xml.push_str(&format!("    <Name>{}</Name>\n", xml_escape(&it.name)));
        xml.push_str(&format!(
            "    <Container>{}</Container>\n",
            xml_escape(&it.container)
        ));
        xml.push_str(&format!(
            "    <Type id=\"{}\">{}</Type>\n",
            it.class_type as i32,
            xml_escape(&it.type_string)
        ));
        xml.push_str(&format!("    <PathID>{}</PathID>\n", it.key.path_id));
        xml.push_str(&format!(
            "    <Source>{}</Source>\n",
            xml_escape(&it.source_file_name)
        ));
        xml.push_str(&format!(
            "    <TreeNode>{}</TreeNode>\n",
            xml_escape(&it.tree_node_path)
        ));
        xml.push_str(&format!("    <Size>{}</Size>\n", it.full_size));
        xml.push_str("  </Asset>\n");
    }
    xml.push_str("</Assets>\n");
    xml
}

/// Exports `assets.xml` matching AssetStudio / AssetStudioMod's exact XML schema.
pub fn export_assets_xml(items: &[ExportItemRef], xml_path: &Path) -> Result<()> {
    if let Some(parent) = xml_path.parent() {
        FsSink.create_dir_all(parent)?;
    }
    let xml = build_assets_xml(items, &xml_path.to_string_lossy());
    FsSink.write_file(xml_path, xml.as_bytes())?;
    Ok(())
}

pub fn export_game_objects_split(
    manager: &AssetsManager,
    go_keys: &[ObjectKey],
    output_dir: &Path,
    options: &ExportOptions,
    explicit_clips: Option<&[ObjectKey]>,
    as_glb: bool,
) -> Result<ExportSummary> {
    export_game_objects_split_with_sink(
        manager,
        go_keys,
        output_dir,
        options,
        explicit_clips,
        as_glb,
        &FsSink,
    )
}

pub fn export_game_objects_split_with_sink(
    manager: &AssetsManager,
    go_keys: &[ObjectKey],
    output_dir: &Path,
    options: &ExportOptions,
    explicit_clips: Option<&[ObjectKey]>,
    as_glb: bool,
    sink: &dyn ExportSink,
) -> Result<ExportSummary> {
    sink.create_dir_all(output_dir)?;
    let mut summary = ExportSummary::default();
    let mut used_dirs: HashMap<String, usize> = HashMap::new();

    for &gk in go_keys {
        let name = manager
            .objects
            .get(&gk)
            .and_then(|o| o.parsed.name())
            .unwrap_or("GameObject");
        let clean = sanitize_filename(name);
        let count = used_dirs.entry(clean.to_ascii_lowercase()).or_insert(0);
        let folder_name = if *count == 0 {
            clean.clone()
        } else {
            format!("{clean} ({})", *count)
        };
        *count += 1;

        match ModelConverter::convert_game_object(manager, gk, options.image_format, explicit_clips)
        {
            Ok(model) => {
                if model.meshes.is_empty() {
                    summary.skipped += 1;
                    continue;
                }
                let sub_dir = output_dir.join(&folder_name);
                let ext = if as_glb { "glb" } else { "fbx" };
                let out_file = sub_dir.join(format!("{clean}.{ext}"));
                let res = if as_glb {
                    export_glb_with_sink(&model, &out_file, sink)
                } else {
                    export_fbx_with_sink(&model, &out_file, &options.fbx_settings, sink)
                };
                match res {
                    Ok(()) => {
                        if !as_glb && options.fbx_settings.dump_materials {
                            let _ = dump_model_materials_with_sink(manager, &model, &sub_dir, sink);
                        }
                        summary.exported += 1;
                    }
                    Err(e) => {
                        summary.failed += 1;
                        summary.errors.push(format!("{name}: {e}"));
                    }
                }
            }
            Err(e) => {
                summary.failed += 1;
                summary.errors.push(format!("{name}: {e}"));
            }
        }
    }
    Ok(summary)
}

pub fn export_game_objects_merge(
    manager: &AssetsManager,
    go_keys: &[ObjectKey],
    output_file: &Path,
    options: &ExportOptions,
    explicit_clips: Option<&[ObjectKey]>,
    as_glb: bool,
) -> Result<()> {
    export_game_objects_merge_with_sink(
        manager,
        go_keys,
        output_file,
        options,
        explicit_clips,
        as_glb,
        &FsSink,
    )
}

pub fn export_game_objects_merge_with_sink(
    manager: &AssetsManager,
    go_keys: &[ObjectKey],
    output_file: &Path,
    options: &ExportOptions,
    explicit_clips: Option<&[ObjectKey]>,
    as_glb: bool,
    sink: &dyn ExportSink,
) -> Result<()> {
    let root_name = output_file
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Merged".to_string());
    let model = ModelConverter::convert_merged_game_objects(
        manager,
        &root_name,
        go_keys,
        options.image_format,
        explicit_clips,
    )?;
    if as_glb {
        export_glb_with_sink(&model, output_file, sink)?;
    } else {
        export_fbx_with_sink(&model, output_file, &options.fbx_settings, sink)?;
        if options.fbx_settings.dump_materials {
            if let Some(dir) = output_file.parent() {
                dump_model_materials_with_sink(manager, &model, dir, sink)?;
            }
        }
    }
    Ok(())
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}
