use crate::assembly::AssemblyLoader;
use crate::audio::extract_audio_clip;
use crate::fbx::{FbxSettings, export_fbx_with_sink_full, export_fbx_with_sink_opts};
use crate::live2d::Live2DOptions;
use crate::mesh_obj::export_mesh_obj;
use crate::model::ModelConverter;
use crate::shader::convert_shader;
use crate::sink::{
    ExportSink, FsSink, create_contained_dir, join_contained, reserve_unique_subdir,
    sanitize_filename_component, sanitize_relative_dir, write_contained_file,
    write_contained_file_exclusive,
};
use crate::sprite::{SpriteMaskMode, compute_sprite_hash, render_sprite};
use crate::texture::{ImageFormat, decode_texture2d, encode_image};
use assetstudio_core::class_id::ClassIDType;
use assetstudio_core::classes::{ObjectKey, ParsedObject};
use assetstudio_core::{AssetStudioError, AssetsManager, Result};
#[cfg(not(target_arch = "wasm32"))]
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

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

/// Prepared payload produced by a parallel-safe media encoder before ordered path reservation & write.
struct PreparedPayload {
    base_name: String,
    ext: String,
    image_hash: Option<u64>,
    bytes: Vec<u8>,
}

pub fn export_assets(
    manager: &AssetsManager,
    assembly_loader: &AssemblyLoader,
    items: &[ExportItemRef],
    output_dir: &Path,
    mode: ExportMode,
    options: &ExportOptions,
) -> Result<ExportSummary> {
    export_assets_with_sink(
        manager,
        assembly_loader,
        items,
        output_dir,
        mode,
        options,
        &FsSink,
    )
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

    let mut summary = ExportSummary::default();
    let mut claimed_paths: HashSet<String> = HashSet::new();
    let mut claimed_dirs: HashSet<String> = HashSet::new();

    let use_parallel =
        mode == ExportMode::Convert && options.parallel_export && options.parallel_export_count > 1;

    // Partition items while preserving exact input order within each group.
    // Media items decode/encode in bounded parallel chunks, then reserve & write sequentially
    // in input order so duplicate suffixing (`#1`, `#2`) is 100% deterministic across threads!
    if use_parallel {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let chunk_size = (options.parallel_export_count * 4).max(16);
            let pool = rayon::ThreadPoolBuilder::new()
                .num_threads(options.parallel_export_count.max(1))
                .build()
                .ok();

            let mut idx = 0usize;
            while idx < filtered.len() {
                if is_parallel_media_item(filtered[idx]) {
                    let start = idx;
                    while idx < filtered.len()
                        && (idx - start) < chunk_size
                        && is_parallel_media_item(filtered[idx])
                    {
                        idx += 1;
                    }
                    let slice = &filtered[start..idx];
                    let prepared: Vec<Result<Vec<PreparedPayload>>> = if let Some(ref p) = pool {
                        p.install(|| {
                            slice
                                .par_iter()
                                .map(|it| prepare_media_convert(manager, it, options))
                                .collect()
                        })
                    } else {
                        slice
                            .iter()
                            .map(|it| prepare_media_convert(manager, it, options))
                            .collect()
                    };

                    for (item, prep_res) in slice.iter().zip(prepared.into_iter()) {
                        let outcome = commit_prepared_media(
                            item,
                            prep_res,
                            output_dir,
                            options,
                            &mut claimed_paths,
                            sink,
                        );
                        record_outcome(&mut summary, item, outcome);
                    }
                } else {
                    let item = filtered[idx];
                    let outcome = export_single_item(
                        manager,
                        assembly_loader,
                        item,
                        output_dir,
                        mode,
                        options,
                        &mut claimed_paths,
                        &mut claimed_dirs,
                        sink,
                    );
                    record_outcome(&mut summary, item, outcome);
                    idx += 1;
                }
            }
            return Ok(summary);
        }
    }

    for item in filtered {
        let outcome = export_single_item(
            manager,
            assembly_loader,
            item,
            output_dir,
            mode,
            options,
            &mut claimed_paths,
            &mut claimed_dirs,
            sink,
        );
        record_outcome(&mut summary, item, outcome);
    }

    Ok(summary)
}

fn is_parallel_media_item(it: &ExportItemRef) -> bool {
    matches!(
        it.class_type,
        ClassIDType::Texture2D
            | ClassIDType::Texture2DArray
            | ClassIDType::Texture2DArrayImage
            | ClassIDType::Sprite
            | ClassIDType::AudioClip
    )
}

fn record_outcome(summary: &mut ExportSummary, item: &ExportItemRef, res: Result<bool>) {
    match res {
        Ok(true) => summary.exported += 1,
        Ok(false) => summary.skipped += 1,
        Err(e) => {
            summary.failed += 1;
            if summary.errors.len() < 100 {
                summary
                    .errors
                    .push(format!("{} ({}): {e}", item.name, item.type_string));
            }
        }
    }
}

fn prepare_media_convert(
    manager: &AssetsManager,
    item: &ExportItemRef,
    options: &ExportOptions,
) -> Result<Vec<PreparedPayload>> {
    let Some(obj) = manager.objects.get(&item.key) else {
        return Ok(Vec::new());
    };
    if let ParsedObject::ParseFailed { error } = &obj.parsed {
        return Err(AssetStudioError::InvalidData(error.clone()));
    }
    if let Some(layer) = item.array_layer {
        if let ParsedObject::Texture2DArray(arr) = &obj.parsed {
            if let Some(slice_tex) = arr.slice_layer(layer) {
                return Ok(vec![prepare_texture2d_payload(&slice_tex, &item.name, options)?]);
            }
        }
        return Ok(Vec::new());
    }
    match &obj.parsed {
        ParsedObject::Texture2D(tex) => {
            Ok(vec![prepare_texture2d_payload(tex, &item.name, options)?])
        }
        ParsedObject::Texture2DArray(arr) => {
            let mut out = Vec::new();
            for layer in 0..arr.depth.max(0) as usize {
                if let Some(slice_tex) = arr.slice_layer(layer) {
                    out.push(prepare_texture2d_payload(&slice_tex, &slice_tex.name, options)?);
                }
            }
            Ok(out)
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
            Ok(vec![PreparedPayload {
                base_name: item.name.clone(),
                ext: options.image_format.extension().to_string(),
                image_hash: hash,
                bytes: encoded,
            }])
        }
        ParsedObject::AudioClip(clip) => {
            let decoded = extract_audio_clip(clip, options.convert_audio)?;
            Ok(vec![PreparedPayload {
                base_name: item.name.clone(),
                ext: decoded.extension,
                image_hash: None,
                bytes: decoded.bytes,
            }])
        }
        _ => Ok(Vec::new()),
    }
}

fn prepare_texture2d_payload(
    tex: &assetstudio_core::classes::Texture2D,
    base_name: &str,
    options: &ExportOptions,
) -> Result<PreparedPayload> {
    if !options.convert_texture {
        let raw = tex.image_data.get_data()?;
        return Ok(PreparedPayload {
            base_name: base_name.to_string(),
            ext: ".tex".to_string(),
            image_hash: None,
            bytes: raw,
        });
    }
    let hash = if options.filename_format == FilenameFormat::AssetNameHash {
        tex.image_data.hash_xxh3().ok()
    } else {
        None
    };
    let (bytes, ext) = if (options.image_format == ImageFormat::Png && tex.texture_format.is_png())
        || (options.image_format == ImageFormat::Webp && tex.texture_format.is_webp())
    {
        (tex.image_data.get_data()?, options.image_format.extension())
    } else {
        let img = decode_texture2d(tex, true)?;
        (
            encode_image(&img, options.image_format)?,
            options.image_format.extension(),
        )
    };
    Ok(PreparedPayload {
        base_name: base_name.to_string(),
        ext: ext.to_string(),
        image_hash: hash,
        bytes,
    })
}

fn commit_prepared_media(
    item: &ExportItemRef,
    prep_res: Result<Vec<PreparedPayload>>,
    output_dir: &Path,
    options: &ExportOptions,
    claimed: &mut HashSet<String>,
    sink: &dyn ExportSink,
) -> Result<bool> {
    let payloads = prep_res?;
    if payloads.is_empty() {
        return Ok(false);
    }
    let dir = resolve_export_dir(output_dir, item, options.asset_group_option, sink)?;
    let mut exported_any = false;
    for p in payloads {
        if write_reserved_output(
            output_dir,
            &dir,
            &p.base_name,
            &p.ext,
            item,
            options,
            p.image_hash,
            &p.bytes,
            claimed,
            sink,
        )? {
            exported_any = true;
        }
    }
    Ok(exported_any)
}

#[allow(clippy::too_many_arguments)]
fn write_reserved_output(
    output_root: &Path,
    dir: &Path,
    base_name: &str,
    ext: &str,
    item: &ExportItemRef,
    options: &ExportOptions,
    image_hash: Option<u64>,
    data: &[u8],
    claimed: &mut HashSet<String>,
    sink: &dyn ExportSink,
) -> Result<bool> {
    let Some(path) = reserve_output_path(
        output_root,
        dir,
        base_name,
        ext,
        item,
        options,
        image_hash,
        claimed,
        sink,
    )?
    else {
        return Ok(false);
    };
    if options.overwrite_existing_files {
        write_contained_file(output_root, &path, data, sink)?;
        Ok(true)
    } else {
        write_contained_file_exclusive(output_root, &path, data, sink)
    }
}

#[allow(clippy::too_many_arguments)]
fn export_single_item(
    manager: &AssetsManager,
    assembly_loader: &AssemblyLoader,
    item: &ExportItemRef,
    output_dir: &Path,
    mode: ExportMode,
    options: &ExportOptions,
    claimed_paths: &mut HashSet<String>,
    claimed_dirs: &mut HashSet<String>,
    sink: &dyn ExportSink,
) -> Result<bool> {
    match mode {
        ExportMode::Convert => export_single_convert(
            manager,
            assembly_loader,
            item,
            output_dir,
            options,
            claimed_paths,
            claimed_dirs,
            sink,
        ),
        ExportMode::Raw => export_single_raw(manager, item, output_dir, options, claimed_paths, sink),
        ExportMode::Dump => export_single_dump(
            manager,
            assembly_loader,
            item,
            output_dir,
            options,
            claimed_paths,
            sink,
        ),
        ExportMode::JsonDump => export_single_json_dump(
            manager,
            assembly_loader,
            item,
            output_dir,
            options,
            claimed_paths,
            sink,
        ),
    }
}

fn resolve_export_dir(
    output_dir: &Path,
    item: &ExportItemRef,
    group_opt: AssetGroupOption,
    sink: &dyn ExportSink,
) -> Result<PathBuf> {
    let rel: PathBuf = match group_opt {
        AssetGroupOption::TypeName => PathBuf::from(sanitize_filename_component(&item.type_string)),
        AssetGroupOption::ContainerPath => {
            if !item.container.is_empty() {
                let norm = item.container.replace('\\', "/");
                if let Some(idx) = norm.rfind('/') {
                    let parent_rel = sanitize_relative_dir(&norm[..idx]);
                    if !parent_rel.as_os_str().is_empty() {
                        parent_rel
                    } else {
                        PathBuf::from(sanitize_filename_component(&item.type_string))
                    }
                } else {
                    PathBuf::from(sanitize_filename_component(&item.type_string))
                }
            } else {
                PathBuf::from(sanitize_filename_component(&item.type_string))
            }
        }
        AssetGroupOption::ContainerPathFull => {
            if !item.container.is_empty() {
                let norm = item.container.replace('\\', "/");
                let stripped = Path::new(&norm).with_extension("");
                let rel = sanitize_relative_dir(&stripped.to_string_lossy());
                if !rel.as_os_str().is_empty() {
                    rel
                } else {
                    PathBuf::from(sanitize_filename_component(&item.type_string))
                }
            } else {
                PathBuf::from(sanitize_filename_component(&item.type_string))
            }
        }
        AssetGroupOption::SourceFileName => {
            let folder = format!("{}_export", sanitize_filename_component(&item.source_file_name));
            PathBuf::from(folder)
        }
        AssetGroupOption::SceneHierarchy => {
            if !item.tree_node_path.is_empty() {
                let rel = sanitize_relative_dir(&item.tree_node_path);
                if !rel.as_os_str().is_empty() {
                    rel
                } else {
                    PathBuf::from("_sceneRoot")
                        .join(sanitize_filename_component(&item.type_string))
                }
            } else {
                PathBuf::from("_sceneRoot").join(sanitize_filename_component(&item.type_string))
            }
        }
        AssetGroupOption::DoNotGroup => PathBuf::new(),
    };
    join_contained(output_dir, &rel, sink)
}

#[allow(clippy::too_many_arguments)]
fn reserve_output_path(
    output_root: &Path,
    dir: &Path,
    base_name: &str,
    ext: &str,
    item: &ExportItemRef,
    options: &ExportOptions,
    image_hash: Option<u64>,
    claimed: &mut HashSet<String>,
    sink: &dyn ExportSink,
) -> Result<Option<PathBuf>> {
    create_contained_dir(output_root, dir, sink)?;
    let clean_base = sanitize_filename_component(base_name);
    let clean_ext = if ext.is_empty() {
        String::new()
    } else if let Some(stripped) = ext.strip_prefix('.') {
        format!(".{}", sanitize_filename_component(stripped))
    } else {
        sanitize_filename_component(ext)
    };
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

    let mut counter = 0usize;
    loop {
        let fname = if counter == 0 {
            format!("{formatted}{clean_ext}")
        } else {
            format!("{formatted} #{counter}{clean_ext}")
        };
        let candidate = if dir.as_os_str().is_empty() {
            PathBuf::from(&fname)
        } else {
            dir.join(&fname)
        };
        sink.ensure_contained(output_root, &candidate)?;
        let claim_key = candidate
            .to_string_lossy()
            .replace('\\', "/")
            .to_ascii_lowercase();
        if claimed.contains(&claim_key) {
            counter += 1;
            continue;
        }
        if sink.exists(&candidate) && !options.overwrite_existing_files {
            return Ok(None);
        }
        claimed.insert(claim_key);
        return Ok(Some(candidate));
    }
}

#[allow(clippy::too_many_arguments)]
fn export_single_convert(
    manager: &AssetsManager,
    assembly_loader: &AssemblyLoader,
    item: &ExportItemRef,
    output_dir: &Path,
    options: &ExportOptions,
    claimed: &mut HashSet<String>,
    claimed_dirs: &mut HashSet<String>,
    sink: &dyn ExportSink,
) -> Result<bool> {
    let Some(obj) = manager.objects.get(&item.key) else {
        return Ok(false);
    };

    // Never silently convert a failed parse into a `.dat` raw fallback and count it as success!
    if let ParsedObject::ParseFailed { error } = &obj.parsed {
        return Err(AssetStudioError::InvalidData(error.clone()));
    }

    if is_parallel_media_item(item) {
        let prep = prepare_media_convert(manager, item, options);
        return commit_prepared_media(item, prep, output_dir, options, claimed, sink);
    }

    let dir = resolve_export_dir(output_dir, item, options.asset_group_option, sink)?;

    match &obj.parsed {
        ParsedObject::Mesh(mesh) => {
            let mut m = mesh.clone();
            let obj_text = export_mesh_obj(&mut m)?;
            write_reserved_output(
                output_dir,
                &dir,
                &item.name,
                ".obj",
                item,
                options,
                None,
                obj_text.as_bytes(),
                claimed,
                sink,
            )
        }
        ParsedObject::TextAsset(ta) => {
            let ext = if options.restore_extension_name {
                if Path::new(&ta.name).extension().is_some() {
                    String::new()
                } else if let Some(cext) =
                    Path::new(&item.container).extension().and_then(|e| e.to_str())
                {
                    format!(".{cext}")
                } else {
                    ".txt".to_string()
                }
            } else {
                ".txt".to_string()
            };
            write_reserved_output(
                output_dir,
                &dir,
                &item.name,
                &ext,
                item,
                options,
                None,
                &ta.script,
                claimed,
                sink,
            )
        }
        ParsedObject::Shader(sh) => {
            let text = convert_shader(sh);
            write_reserved_output(
                output_dir,
                &dir,
                &item.name,
                ".shader",
                item,
                options,
                None,
                text.as_bytes(),
                claimed,
                sink,
            )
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
            write_reserved_output(
                output_dir,
                &dir,
                &item.name,
                ext,
                item,
                options,
                None,
                &f.font_data,
                claimed,
                sink,
            )
        }
        ParsedObject::MovieTexture(mt) => {
            if mt.movie_data.is_empty() {
                return Ok(false);
            }
            write_reserved_output(
                output_dir,
                &dir,
                &item.name,
                ".ogv",
                item,
                options,
                None,
                &mt.movie_data,
                claimed,
                sink,
            )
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
            write_reserved_output(
                output_dir,
                &dir,
                &item.name,
                &ext,
                item,
                options,
                None,
                &data,
                claimed,
                sink,
            )
        }
        ParsedObject::MonoBehaviour(_) => {
            let gen_tt = resolve_monobehaviour_typetree(manager, assembly_loader, item.key);
            let Some(val) = manager.dump_object_json(item.key, gen_tt.as_ref()) else {
                return Ok(false);
            };
            let pretty = serde_json::to_string_pretty(&val)?;
            write_reserved_output(
                output_dir,
                &dir,
                &item.name,
                ".json",
                item,
                options,
                None,
                pretty.as_bytes(),
                claimed,
                sink,
            )
        }
        ParsedObject::Animator(_) => {
            let model = ModelConverter::convert_animator(
                manager,
                item.key,
                options.image_format,
                None,
            )?;
            let clean = sanitize_filename_component(&item.name);
            let sub_dir = reserve_unique_subdir(
                output_dir,
                &dir,
                &clean,
                options.overwrite_existing_files,
                claimed_dirs,
                sink,
            )?;
            let fbx_path = sub_dir.join(format!("{clean}.fbx"));
            export_fbx_with_sink_opts(
                &model,
                &fbx_path,
                &options.fbx_settings,
                options.overwrite_existing_files,
                output_dir,
                sink,
            )?;
            if options.fbx_settings.dump_materials {
                dump_model_materials_with_sink_opts(
                    manager,
                    &model,
                    &sub_dir,
                    output_dir,
                    options.overwrite_existing_files,
                    sink,
                )?;
            }
            Ok(true)
        }
        ParsedObject::AnimationClip(_) => Ok(false),
        _ => export_single_raw(manager, item, output_dir, options, claimed, sink),
    }
}

fn export_single_raw(
    manager: &AssetsManager,
    item: &ExportItemRef,
    output_dir: &Path,
    options: &ExportOptions,
    claimed: &mut HashSet<String>,
    sink: &dyn ExportSink,
) -> Result<bool> {
    let dir = resolve_export_dir(output_dir, item, options.asset_group_option, sink)?;
    let Some(mut reader) = manager.make_object_reader(item.key) else {
        return Ok(false);
    };
    let raw = reader.read_raw_object_bytes()?;
    // Resolve ALL companion data (MonoBehaviour byte array + external .resS/.resource) BEFORE
    // reserving or writing ANY file so a missing external resource fails cleanly with zero dangling `.dat`.
    let mono_extracted: Option<Vec<u8>> = if options.raw_byte_array_from_mono {
        if let Some(ParsedObject::MonoBehaviour(mb)) =
            manager.objects.get(&item.key).map(|o| &o.parsed)
        {
            reader.set_position(mb.data_offset);
            reader.read_i32().ok().and_then(|arr_len| {
                if arr_len > 0 && (arr_len as i64) <= reader.remaining() {
                    reader.read_bytes(arr_len as usize).ok()
                } else {
                    None
                }
            })
        } else {
            None
        }
    } else {
        None
    };

    let streamed_companion: Option<Vec<u8>> = if let Some(obj) = manager.objects.get(&item.key) {
        let streamed_res = match &obj.parsed {
            ParsedObject::Texture2D(t) if t.image_data.is_external() => Some(t.image_data.get_data()),
            ParsedObject::Texture2DArray(t) if t.image_data.is_external() => {
                Some(t.image_data.get_data())
            }
            ParsedObject::AudioClip(a) if a.audio_data.is_external() => Some(a.audio_data.get_data()),
            ParsedObject::VideoClip(v) if v.video_data.is_external() => Some(v.video_data.get_data()),
            _ => None,
        };
        match streamed_res {
            Some(res) => Some(res?),
            None => None,
        }
    } else {
        None
    };

    let Some(path) = reserve_output_path(
        output_dir,
        &dir,
        &item.name,
        ".dat",
        item,
        options,
        None,
        claimed,
        sink,
    )?
    else {
        return Ok(false);
    };

    let base_stem = path
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();

    // Atomically write primary file first; if another concurrent process beat us when
    // `!overwrite_existing_files`, skip cleanly without clobbering or emitting orphan attachments.
    if options.overwrite_existing_files {
        write_contained_file(output_dir, &path, &raw, sink)?;
    } else if !write_contained_file_exclusive(output_dir, &path, &raw, sink)? {
        return Ok(false);
    }

    // Write ALL attachments through the SAME batch-wide `claimed` set with atomic exclusive retry
    // when `!overwrite_existing_files` so attachments never collide, race, or get silently omitted!
    if let Some(extracted) = mono_extracted {
        write_attachment_file(
            output_dir,
            &dir,
            &format!("{base_stem}_extracted"),
            ".dat",
            &extracted,
            options.overwrite_existing_files,
            claimed,
            sink,
        )?;
    }
    if let Some(bytes) = streamed_companion {
        write_attachment_file(
            output_dir,
            &dir,
            &format!("{base_stem}_data"),
            ".dat",
            &bytes,
            options.overwrite_existing_files,
            claimed,
            sink,
        )?;
    }

    Ok(true)
}

#[allow(clippy::too_many_arguments)]
fn write_attachment_file(
    output_dir: &Path,
    dir: &Path,
    base_stem: &str,
    ext: &str,
    data: &[u8],
    overwrite: bool,
    claimed: &mut HashSet<String>,
    sink: &dyn ExportSink,
) -> Result<PathBuf> {
    let clean = sanitize_filename_component(base_stem);
    let mut suffix = 0usize;
    loop {
        let fname = if suffix == 0 {
            format!("{clean}{ext}")
        } else {
            format!("{clean} #{suffix}{ext}")
        };
        let candidate = if dir.as_os_str().is_empty() {
            PathBuf::from(&fname)
        } else {
            dir.join(&fname)
        };
        sink.ensure_contained(output_dir, &candidate)?;
        let key = candidate
            .to_string_lossy()
            .replace('\\', "/")
            .to_ascii_lowercase();
        if !claimed.contains(&key) {
            if overwrite {
                write_contained_file(output_dir, &candidate, data, sink)?;
                claimed.insert(key);
                return Ok(candidate);
            } else if !sink.exists(&candidate)
                && write_contained_file_exclusive(output_dir, &candidate, data, sink)?
            {
                claimed.insert(key);
                return Ok(candidate);
            }
        }
        suffix += 1;
    }
}

#[allow(clippy::too_many_arguments)]
fn export_single_dump(
    manager: &AssetsManager,
    assembly_loader: &AssemblyLoader,
    item: &ExportItemRef,
    output_dir: &Path,
    options: &ExportOptions,
    claimed: &mut HashSet<String>,
    sink: &dyn ExportSink,
) -> Result<bool> {
    let dir = resolve_export_dir(output_dir, item, options.asset_group_option, sink)?;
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
    write_reserved_output(
        output_dir,
        &dir,
        &item.name,
        ".txt",
        item,
        options,
        None,
        text.as_bytes(),
        claimed,
        sink,
    )
}

#[allow(clippy::too_many_arguments)]
fn export_single_json_dump(
    manager: &AssetsManager,
    assembly_loader: &AssemblyLoader,
    item: &ExportItemRef,
    output_dir: &Path,
    options: &ExportOptions,
    claimed: &mut HashSet<String>,
    sink: &dyn ExportSink,
) -> Result<bool> {
    let dir = resolve_export_dir(output_dir, item, options.asset_group_option, sink)?;
    let gen_tt = resolve_monobehaviour_typetree(manager, assembly_loader, item.key);
    let Some(val) = manager.dump_object_json(item.key, gen_tt.as_ref()) else {
        return Ok(false);
    };
    let text = serde_json::to_string_pretty(&val)?;
    write_reserved_output(
        output_dir,
        &dir,
        &item.name,
        ".json",
        item,
        options,
        None,
        text.as_bytes(),
        claimed,
        sink,
    )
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
    dump_model_materials_with_sink_opts(manager, model, fbx_dir, fbx_dir, true, &FsSink)
}

pub fn dump_model_materials_with_sink(
    manager: &AssetsManager,
    model: &crate::model::ImportedModel,
    fbx_dir: &Path,
    sink: &dyn ExportSink,
) -> Result<()> {
    dump_model_materials_with_sink_opts(manager, model, fbx_dir, fbx_dir, true, sink)
}

pub fn dump_model_materials_with_sink_opts(
    manager: &AssetsManager,
    model: &crate::model::ImportedModel,
    fbx_dir: &Path,
    root_dir: &Path,
    overwrite_existing: bool,
    sink: &dyn ExportSink,
) -> Result<()> {
    if model.materials.is_empty() {
        return Ok(());
    }
    let mat_dir = fbx_dir.join("Materials");
    create_contained_dir(root_dir, &mat_dir, sink)?;
    let mut used_names: HashSet<String> = HashSet::new();
    for mat in &model.materials {
        if let Some(val) = manager.dump_object_json(mat.object_key, None) {
            let pretty = serde_json::to_string_pretty(&val)?;
            let base = sanitize_filename_component(&mat.name);
            let mut idx = 0usize;
            loop {
                let fname = if idx == 0 {
                    format!("{base}.json")
                } else {
                    format!("{base} ({idx}).json")
                };
                let candidate = mat_dir.join(&fname);
                let key = fname.to_ascii_lowercase();
                if !used_names.contains(&key) {
                    if overwrite_existing {
                        write_contained_file(root_dir, &candidate, pretty.as_bytes(), sink)?;
                        used_names.insert(key);
                        break;
                    } else if !sink.exists(&candidate)
                        && write_contained_file_exclusive(
                            root_dir,
                            &candidate,
                            pretty.as_bytes(),
                            sink,
                        )?
                    {
                        used_names.insert(key);
                        break;
                    }
                }
                idx += 1;
            }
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
/// Overwrites an explicitly confirmed Save As target.
pub fn export_assets_xml(items: &[ExportItemRef], xml_path: &Path) -> Result<()> {
    export_assets_xml_with_overwrite(items, xml_path, true)
}

/// Exports `assets.xml` respecting `overwrite` (when `false`, refuses to clobber an existing file).
pub fn export_assets_xml_with_overwrite(
    items: &[ExportItemRef],
    xml_path: &Path,
    overwrite: bool,
) -> Result<()> {
    if !overwrite && FsSink.exists(xml_path) {
        return Err(AssetStudioError::InvalidData(format!(
            "Refusing to overwrite existing XML file '{}' (pass -r / enable overwrite to replace)",
            xml_path.display()
        )));
    }
    if let Some(parent) = xml_path.parent() {
        FsSink.create_dir_all(parent)?;
    }
    let xml = build_assets_xml(items, &xml_path.to_string_lossy());
    if overwrite {
        FsSink.write_file(xml_path, xml.as_bytes())?;
    } else if !FsSink.write_file_exclusive(xml_path, xml.as_bytes())? {
        return Err(AssetStudioError::InvalidData(format!(
            "Refusing to overwrite existing XML file '{}'",
            xml_path.display()
        )));
    }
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
    let mut claimed_dirs: HashSet<String> = HashSet::new();

    for &gk in go_keys {
        let name = manager
            .objects
            .get(&gk)
            .and_then(|o| o.parsed.name())
            .unwrap_or("GameObject");
        let clean = sanitize_filename_component(name);

        match ModelConverter::convert_game_object(manager, gk, options.image_format, explicit_clips)
        {
            Ok(model) => {
                if model.meshes.is_empty() {
                    summary.skipped += 1;
                    continue;
                }
                let sub_dir = match reserve_unique_subdir(
                    output_dir,
                    output_dir,
                    &clean,
                    options.overwrite_existing_files,
                    &mut claimed_dirs,
                    sink,
                ) {
                    Ok(d) => d,
                    Err(e) => {
                        summary.failed += 1;
                        summary.errors.push(format!("{name}: {e}"));
                        continue;
                    }
                };
                let ext = if as_glb { "glb" } else { "fbx" };
                let out_file = sub_dir.join(format!("{clean}.{ext}"));
                let res = if as_glb {
                    crate::fbx::export_glb_with_sink_full(
                        &model,
                        &out_file,
                        output_dir,
                        options.overwrite_existing_files,
                        sink,
                    )
                } else {
                    export_fbx_with_sink_opts(
                        &model,
                        &out_file,
                        &options.fbx_settings,
                        options.overwrite_existing_files,
                        output_dir,
                        sink,
                    )
                    .and_then(|()| {
                        if options.fbx_settings.dump_materials {
                            dump_model_materials_with_sink_opts(
                                manager,
                                &model,
                                &sub_dir,
                                output_dir,
                                options.overwrite_existing_files,
                                sink,
                            )?;
                        }
                        Ok(())
                    })
                };
                match res {
                    Ok(()) => {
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
    export_game_objects_merge_with_opts(
        manager,
        go_keys,
        output_file,
        options,
        explicit_clips,
        as_glb,
        options.overwrite_existing_files,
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
    export_game_objects_merge_with_opts(
        manager,
        go_keys,
        output_file,
        options,
        explicit_clips,
        as_glb,
        options.overwrite_existing_files,
        sink,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn export_game_objects_merge_with_opts(
    manager: &AssetsManager,
    go_keys: &[ObjectKey],
    output_file: &Path,
    options: &ExportOptions,
    explicit_clips: Option<&[ObjectKey]>,
    as_glb: bool,
    overwrite_primary: bool,
    sink: &dyn ExportSink,
) -> Result<()> {
    if !overwrite_primary && sink.exists(output_file) {
        return Err(AssetStudioError::InvalidData(format!(
            "Refusing to overwrite existing model file '{}' (enable overwrite to replace)",
            output_file.display()
        )));
    }
    let root_dir = output_file.parent().unwrap_or_else(|| Path::new(""));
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
        crate::fbx::export_glb_with_sink_full(&model, output_file, root_dir, overwrite_primary, sink)?;
    } else {
        export_fbx_with_sink_full(
            &model,
            output_file,
            &options.fbx_settings,
            overwrite_primary,
            options.overwrite_existing_files,
            root_dir,
            sink,
        )?;
        if options.fbx_settings.dump_materials {
            dump_model_materials_with_sink_opts(
                manager,
                &model,
                root_dir,
                root_dir,
                options.overwrite_existing_files,
                sink,
            )?;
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
