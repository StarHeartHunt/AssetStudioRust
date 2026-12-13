use crate::assembly::AssemblyLoader;
use crate::exporter::resolve_monobehaviour_typetree;
use crate::sink::{
    ExportSink, FsSink, create_contained_dir, reserve_unique_subdir, sanitize_filename_component,
    sanitize_relative_dir, write_contained_file, write_contained_file_exclusive,
};
use crate::texture::{ImageFormat, decode_texture2d, encode_image};
use assetstudio_core::class_id::ClassIDType;
use assetstudio_core::classes::{ObjectKey, PPtr, ParsedObject};
use assetstudio_core::io::{EndianReader, EndianType};
use assetstudio_core::{AssetStudioError, AssetsManager, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Live2DModelGroupOption {
    ContainerPath = 0,
    SourceFileName = 1,
    ModelName = 2,
}

impl Default for Live2DModelGroupOption {
    fn default() -> Self {
        Self::ContainerPath
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Live2DMotionMode {
    MonoBehaviour = 0,
    AnimationClipV2 = 1,
}

impl Default for Live2DMotionMode {
    fn default() -> Self {
        Self::MonoBehaviour
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Live2DOptions {
    pub model_group_option: Live2DModelGroupOption,
    pub motion_mode: Live2DMotionMode,
    pub force_bezier: bool,
    pub search_by_filename: bool,
    pub filter_textures: bool,
}

impl Default for Live2DOptions {
    fn default() -> Self {
        Self {
            model_group_option: Live2DModelGroupOption::ContainerPath,
            motion_mode: Live2DMotionMode::MonoBehaviour,
            force_bezier: false,
            search_by_filename: false,
            filter_textures: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CubismMocInfo {
    pub moc_key: ObjectKey,
    pub model_name: String,
    pub sdk_version: String,
    pub canvas_width: f32,
    pub canvas_height: f32,
    pub central_pos_x: f32,
    pub central_pos_y: f32,
    pub pixel_per_unit: f32,
    pub param_count: u32,
    pub part_count: u32,
    pub param_names: Vec<String>,
    pub part_names: Vec<String>,
    pub container_path: String,
    pub pre_linked_clip_count: usize,
}

pub struct ParsedCubismMoc {
    pub info: CubismMocInfo,
    pub moc_bytes: Vec<u8>,
}

/// Output summary of exporting a single Live2D model, including any warnings/missing items.
#[derive(Debug, Clone)]
pub struct Live2DExportOutcome {
    pub output_dir: PathBuf,
    pub texture_count: usize,
    pub failed_textures: usize,
    pub motion_count: usize,
    pub expression_count: usize,
    pub warnings: Vec<String>,
}

/// Parses a Live2D Cubism `.moc3` payload embedded in a `CubismMoc` MonoBehaviour.
pub fn try_parse_cubism_moc(
    manager: &AssetsManager,
    key: ObjectKey,
    container_path: &str,
) -> Option<ParsedCubismMoc> {
    let mut reader = manager.make_object_reader(key)?;
    let obj = manager.objects.get(&key)?;
    let ParsedObject::MonoBehaviour(mb) = &obj.parsed else {
        return None;
    };

    let is_moc_script = manager
        .resolve_pptr(key.file_index, mb.script)
        .and_then(|sk| match manager.objects.get(&sk).map(|o| &o.parsed) {
            Some(ParsedObject::MonoScript(ms)) => Some(ms.class_name.as_str()),
            _ => None,
        })
        .is_some_and(|cn| cn == "CubismMoc");

    reader.set_position(mb.data_offset);
    let data_size = reader.read_u32().ok()? as usize;
    if data_size < 64 || (data_size as i64) > reader.remaining() {
        return None;
    }
    let moc_bytes = reader.read_bytes(data_size).ok()?;
    if !moc_bytes.starts_with(b"MOC3") {
        let _ = is_moc_script;
        return None;
    }

    let sdk_ver = match moc_bytes.get(4).copied().unwrap_or(0) {
        1 => "3.0",
        2 => "3.3",
        3 => "4.0",
        4 => "4.2",
        5 => "5.0",
        6 => "5.3",
        v => {
            return Some(fallback_moc(
                key,
                &mb.name,
                container_path,
                format!("Unknown ({v})"),
                moc_bytes,
            ));
        }
    }
    .to_string();
    let is_be = moc_bytes.get(5).copied().unwrap_or(0) != 0;
    let endian = if is_be {
        EndianType::BigEndian
    } else {
        EndianType::LittleEndian
    };
    let mut mr = EndianReader::from_bytes(moc_bytes.clone(), endian);

    let read_u32_at = |r: &mut EndianReader, off: u64| -> u32 {
        if off + 4 <= r.len() {
            r.set_position(off);
            r.read_u32().unwrap_or(0)
        } else {
            0
        }
    };

    let count_info_off = read_u32_at(&mut mr, 64) as u64;
    let canvas_info_off = read_u32_at(&mut mr, 68) as u64;
    let part_ids_off = read_u32_at(&mut mr, 76) as u64;
    let param_ids_off = read_u32_at(&mut mr, 264) as u64;

    let mut pixel_per_unit = 0.0;
    let mut central_pos_x = 0.0;
    let mut central_pos_y = 0.0;
    let mut canvas_width = 0.0;
    let mut canvas_height = 0.0;
    if canvas_info_off + 20 <= mr.len() {
        mr.set_position(canvas_info_off);
        pixel_per_unit = mr.read_f32().unwrap_or(0.0);
        central_pos_x = mr.read_f32().unwrap_or(0.0);
        central_pos_y = mr.read_f32().unwrap_or(0.0);
        canvas_width = mr.read_f32().unwrap_or(0.0);
        canvas_height = mr.read_f32().unwrap_or(0.0);
    }

    let part_count = read_u32_at(&mut mr, count_info_off);
    let param_count = read_u32_at(&mut mr, count_info_off + 20);

    let read_fixed64_names = |off: u64, count: u32| -> Vec<String> {
        let mut names = Vec::new();
        for i in 0..count.min(4096) {
            let start = off as usize + (i as usize) * 64;
            if start + 64 > moc_bytes.len() {
                break;
            }
            let slice = &moc_bytes[start..start + 64];
            let end = slice.iter().position(|&b| b == 0).unwrap_or(64);
            names.push(String::from_utf8_lossy(&slice[..end]).into_owned());
        }
        names
    };

    let part_names = read_fixed64_names(part_ids_off, part_count);
    let param_names = read_fixed64_names(param_ids_off, param_count);

    let model_name = if !mb.name.is_empty() {
        mb.name.trim_end_matches(".moc3").to_string()
    } else {
        Path::new(container_path)
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| format!("Live2D_{}", key.path_id))
    };

    Some(ParsedCubismMoc {
        info: CubismMocInfo {
            moc_key: key,
            model_name,
            sdk_version: sdk_ver,
            canvas_width,
            canvas_height,
            central_pos_x,
            central_pos_y,
            pixel_per_unit,
            param_count,
            part_count,
            param_names,
            part_names,
            container_path: container_path.to_string(),
            pre_linked_clip_count: 0,
        },
        moc_bytes,
    })
}

fn fallback_moc(
    key: ObjectKey,
    mb_name: &str,
    container_path: &str,
    sdk_version: String,
    moc_bytes: Vec<u8>,
) -> ParsedCubismMoc {
    let model_name = if !mb_name.is_empty() {
        mb_name.trim_end_matches(".moc3").to_string()
    } else {
        format!("Live2D_{}", key.path_id)
    };
    ParsedCubismMoc {
        info: CubismMocInfo {
            moc_key: key,
            model_name,
            sdk_version,
            canvas_width: 0.0,
            canvas_height: 0.0,
            central_pos_x: 0.0,
            central_pos_y: 0.0,
            pixel_per_unit: 0.0,
            param_count: 0,
            part_count: 0,
            param_names: Vec::new(),
            part_names: Vec::new(),
            container_path: container_path.to_string(),
            pre_linked_clip_count: 0,
        },
        moc_bytes,
    }
}

/// Checks if `candidate_path` lies inside directory `base_dir` by exact path-component boundary.
/// Prevents `"models/hero"` from erroneously matching `"models/hero2/tex.png"`.
fn is_under_container_dir(candidate_path: &str, base_dir: &str) -> bool {
    let norm_base = base_dir
        .replace('\\', "/")
        .trim_matches('/')
        .to_ascii_lowercase();
    if norm_base.is_empty() {
        return false;
    }
    let norm_cand = candidate_path
        .replace('\\', "/")
        .trim_start_matches('/')
        .to_ascii_lowercase();
    norm_cand == norm_base || norm_cand.starts_with(&format!("{norm_base}/"))
}

fn container_parent_dir(path: &str) -> String {
    let norm = path.replace('\\', "/");
    let trimmed = norm.trim_start_matches('/');
    match trimmed.rfind('/') {
        Some(idx) => trimmed[..idx].to_string(),
        None => String::new(),
    }
}

/// Exports a detected Live2D Cubism model (`.moc3`, textures, `.model3.json`, `.cdi3.json`, expressions, motions).
#[allow(clippy::too_many_arguments)]
pub fn export_live2d_model(
    manager: &AssetsManager,
    assembly_loader: &AssemblyLoader,
    moc_key: ObjectKey,
    container_map: &HashMap<ObjectKey, String>,
    output_root: &Path,
    options: &Live2DOptions,
    explicit_clips: Option<&[ObjectKey]>,
) -> Result<PathBuf> {
    let mut claimed = HashSet::new();
    let outcome = export_live2d_model_with_context(
        manager,
        assembly_loader,
        moc_key,
        container_map,
        None,
        output_root,
        options,
        explicit_clips,
        false,
        &mut claimed,
        &FsSink,
    )?;
    Ok(outcome.output_dir)
}

#[allow(clippy::too_many_arguments)]
pub fn export_live2d_model_with_sink(
    manager: &AssetsManager,
    assembly_loader: &AssemblyLoader,
    moc_key: ObjectKey,
    container_map: &HashMap<ObjectKey, String>,
    output_root: &Path,
    options: &Live2DOptions,
    explicit_clips: Option<&[ObjectKey]>,
    sink: &dyn ExportSink,
) -> Result<PathBuf> {
    let mut claimed = HashSet::new();
    let outcome = export_live2d_model_with_context(
        manager,
        assembly_loader,
        moc_key,
        container_map,
        None,
        output_root,
        options,
        explicit_clips,
        false,
        &mut claimed,
        sink,
    )?;
    Ok(outcome.output_dir)
}

#[allow(clippy::too_many_arguments)]
pub fn export_live2d_model_with_context(
    manager: &AssetsManager,
    assembly_loader: &AssemblyLoader,
    moc_key: ObjectKey,
    container_map: &HashMap<ObjectKey, String>,
    containers_by_object: Option<&HashMap<ObjectKey, Vec<String>>>,
    output_root: &Path,
    options: &Live2DOptions,
    explicit_clips: Option<&[ObjectKey]>,
    overwrite_existing: bool,
    claimed_dirs: &mut HashSet<String>,
    sink: &dyn ExportSink,
) -> Result<Live2DExportOutcome> {
    let moc_container = container_map
        .get(&moc_key)
        .map(String::as_str)
        .unwrap_or("");
    let parsed = try_parse_cubism_moc(manager, moc_key, moc_container).ok_or_else(|| {
        AssetStudioError::InvalidData("selected asset is not a valid CubismMoc".into())
    })?;

    let model_name = sanitize_filename_component(&parsed.info.model_name);
    let sf = &manager.assets_file_list[moc_key.file_index];
    let raw_subdir = match options.model_group_option {
        Live2DModelGroupOption::ContainerPath if !moc_container.is_empty() => {
            let parent = container_parent_dir(moc_container);
            if parent.is_empty() {
                PathBuf::from(&model_name)
            } else {
                sanitize_relative_dir(&parent)
            }
        }
        Live2DModelGroupOption::SourceFileName => {
            let stem = Path::new(&sf.file_name)
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| model_name.clone());
            PathBuf::from(sanitize_filename_component(&stem))
        }
        _ => PathBuf::from(&model_name),
    };

    let l2d_root = if output_root.as_os_str().is_empty() {
        PathBuf::from("Live2DOutput")
    } else {
        output_root.join("Live2DOutput")
    };
    create_contained_dir(output_root, &l2d_root, sink)?;

    let (parent_dir, leaf_name) = match (raw_subdir.parent(), raw_subdir.file_name()) {
        (Some(p), Some(f)) if !p.as_os_str().is_empty() => (
            l2d_root.join(p),
            f.to_string_lossy().into_owned(),
        ),
        (_, Some(f)) => (l2d_root.clone(), f.to_string_lossy().into_owned()),
        _ => (l2d_root.clone(), model_name.clone()),
    };
    create_contained_dir(output_root, &parent_dir, sink)?;
    let dest_dir = reserve_unique_subdir(
        output_root,
        &parent_dir,
        &leaf_name,
        overwrite_existing,
        claimed_dirs,
        sink,
    )?;

    let tex_dir = dest_dir.join("textures");
    let motions_dir = dest_dir.join("motions");
    let exp_dir = dest_dir.join("expressions");

    let mut warnings = Vec::new();

    // 1. Write .moc3
    let moc_filename = format!("{model_name}.moc3");
    write_l2d_file(
        output_root,
        &dest_dir.join(&moc_filename),
        &parsed.moc_bytes,
        overwrite_existing,
        sink,
    )?;

    // 2. Determine related assets using component-boundary container match (checking ALL containers
    //    per object when available) + explicit PPtr list references!
    //    When container info is absent AND multiple `.moc3` models coexist in the same file,
    //    match strictly on token boundaries (so `hero` never steals `hero2`'s assets).
    let base_container = container_parent_dir(moc_container);
    let sibling_model_names: Vec<String> = if base_container.is_empty() {
        manager
            .object_order
            .iter()
            .filter_map(|&k| {
                if k.file_index != moc_key.file_index {
                    return None;
                }
                let obj = manager.objects.get(&k)?;
                if obj.class_type != ClassIDType::MonoBehaviour {
                    return None;
                }
                let parsed = try_parse_cubism_moc(manager, k, "")?;
                Some(parsed.info.model_name.to_ascii_lowercase())
            })
            .collect()
    } else {
        Vec::new()
    };
    let multi_moc_in_file = sibling_model_names.len() > 1;
    let model_name_lower = model_name.to_ascii_lowercase();

    let is_related = |k: ObjectKey| -> bool {
        if options.search_by_filename {
            return k.file_index == moc_key.file_index;
        }
        if base_container.is_empty() {
            if k.file_index != moc_key.file_index {
                return false;
            }
            if !multi_moc_in_file || model_name_lower.is_empty() {
                return true;
            }
            return manager
                .objects
                .get(&k)
                .and_then(|o| o.parsed.name())
                .is_some_and(|n| {
                    matches_live2d_model_token(n, &model_name_lower, &sibling_model_names)
                });
        }
        if let Some(multi) = containers_by_object {
            if let Some(list) = multi.get(&k) {
                return list.iter().any(|c| is_under_container_dir(c, &base_container));
            }
        }
        container_map
            .get(&k)
            .is_some_and(|c| is_under_container_dir(c, &base_container))
    };

    let mut texture_refs = Vec::new();
    let mut failed_textures = 0usize;
    let mut file_parse_failed_textures = 0usize;
    let mut used_tex_files: HashSet<String> = HashSet::new();
    let mut motion_refs: BTreeMap<String, Vec<serde_json::Value>> = BTreeMap::new();
    let mut used_motion_names: HashSet<String> = HashSet::new();
    let mut expression_refs = Vec::new();
    let mut used_exp_names: HashSet<String> = HashSet::new();

    // Collect explicit & sibling fade motion MonoBehaviours and expression MonoBehaviours
    let mut fade_motion_keys: Vec<ObjectKey> = Vec::new();
    let mut fade_motion_seen: HashSet<ObjectKey> = HashSet::new();
    let mut expression_keys: Vec<ObjectKey> = Vec::new();
    let mut expression_seen: HashSet<ObjectKey> = HashSet::new();

    for &k in &manager.object_order {
        let Some(obj) = manager.objects.get(&k) else {
            continue;
        };
        if !is_related(k) {
            // In containerless multi-model files, ParseFailed Texture2Ds have no parsed name to match
            // against a specific model token; track them so textureless models still report failure!
            if base_container.is_empty()
                && multi_moc_in_file
                && k.file_index == moc_key.file_index
                && obj.class_type == ClassIDType::Texture2D
                && matches!(obj.parsed, ParsedObject::ParseFailed { .. })
            {
                file_parse_failed_textures += 1;
            }
            continue;
        }
        match &obj.parsed {
            ParsedObject::ParseFailed { error } if obj.class_type == ClassIDType::Texture2D => {
                failed_textures += 1;
                let msg = format!(
                    "Live2D '{model_name}': texture (PathID={}) failed to parse: {error}",
                    k.path_id
                );
                manager.logger.warn(msg.clone());
                warnings.push(msg);
            }
            ParsedObject::Texture2D(tex) => {
                if options.search_by_filename
                    && options.filter_textures
                    && !tex.name.to_ascii_lowercase().contains("texture")
                {
                    continue;
                }
                match decode_texture2d(tex, true)
                    .and_then(|img| encode_image(&img, ImageFormat::Png))
                {
                    Ok(png) => {
                        create_contained_dir(output_root, &tex_dir, sink)?;
                        let base_t = sanitize_filename_component(&tex.name);
                        let mut tname = format!("{base_t}.png");
                        let mut n = 1usize;
                        while !used_tex_files.insert(tname.to_ascii_lowercase()) {
                            tname = format!("{base_t}_{n}.png");
                            n += 1;
                        }
                        write_l2d_file(
                            output_root,
                            &tex_dir.join(&tname),
                            &png,
                            overwrite_existing,
                            sink,
                        )?;
                        texture_refs.push(format!("textures/{tname}"));
                    }
                    Err(e) => {
                        failed_textures += 1;
                        let msg = format!(
                            "Live2D '{model_name}': failed to decode/encode texture '{}' (PathID={}): {e}",
                            tex.name, k.path_id
                        );
                        manager.logger.warn(msg.clone());
                        warnings.push(msg);
                    }
                }
            }
            ParsedObject::MonoBehaviour(mb) => {
                let script_name = mono_script_class_name(manager, k, mb);
                match script_name.as_str() {
                    "CubismExpressionList" => {
                        let tt = resolve_monobehaviour_typetree(manager, assembly_loader, k);
                        if let Some(json) = manager.dump_object_json(k, tt.as_ref()) {
                            for ptr in extract_pptr_array(&json, "CubismExpressionObjects") {
                                if let Some(ek) = manager.resolve_pptr(k.file_index, ptr) {
                                    if expression_seen.insert(ek) {
                                        expression_keys.push(ek);
                                    }
                                }
                            }
                        }
                    }
                    "CubismExpressionData" => {
                        if expression_seen.insert(k) {
                            expression_keys.push(k);
                        }
                    }
                    "CubismFadeMotionList" => {
                        let tt = resolve_monobehaviour_typetree(manager, assembly_loader, k);
                        if let Some(json) = manager.dump_object_json(k, tt.as_ref()) {
                            for ptr in extract_pptr_array(&json, "CubismFadeMotionObjects") {
                                if let Some(fk) = manager.resolve_pptr(k.file_index, ptr) {
                                    if fade_motion_seen.insert(fk) {
                                        fade_motion_keys.push(fk);
                                    }
                                }
                            }
                        }
                    }
                    "CubismFadeMotionData" => {
                        if fade_motion_seen.insert(k) {
                            fade_motion_keys.push(k);
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    // Export expressions
    for ek in expression_keys {
        let Some(ParsedObject::MonoBehaviour(mb)) = manager.objects.get(&ek).map(|o| &o.parsed)
        else {
            continue;
        };
        let tt = resolve_monobehaviour_typetree(manager, assembly_loader, ek);
        let Some(json) = manager.dump_object_json(ek, tt.as_ref()) else {
            let msg = format!(
                "Live2D '{model_name}': could not parse CubismExpressionData '{}' (PathID={})",
                mb.name, ek.path_id
            );
            manager.logger.warn(msg.clone());
            warnings.push(msg);
            continue;
        };
        create_contained_dir(output_root, &exp_dir, sink)?;
        let raw_ename = if mb.name.is_empty() {
            format!("expression_{}", ek.path_id)
        } else {
            mb.name.trim_end_matches(".exp3").to_string()
        };
        let base_e = sanitize_filename_component(&raw_ename);
        let mut ename = base_e.clone();
        let mut n = 1usize;
        while !used_exp_names.insert(ename.to_ascii_lowercase()) {
            ename = format!("{base_e}_{n}");
            n += 1;
        }
        let rel = format!("expressions/{ename}.exp3.json");
        let exp_doc = build_exp3_json(&json);
        write_l2d_file(
            output_root,
            &dest_dir.join(&rel),
            serde_json::to_string_pretty(&exp_doc)?.as_bytes(),
            overwrite_existing,
            sink,
        )?;
        expression_refs.push(serde_json::json!({
            "Name": ename,
            "File": rel
        }));
    }

    // 3. Export motions respecting `options.motion_mode` & `options.force_bezier`
    let param_set: HashSet<&str> = parsed.info.param_names.iter().map(String::as_str).collect();
    let part_set: HashSet<&str> = parsed.info.part_names.iter().map(String::as_str).collect();

    if explicit_clips.is_none()
        && options.motion_mode == Live2DMotionMode::MonoBehaviour
        && !fade_motion_keys.is_empty()
    {
        for fk in &fade_motion_keys {
            match parse_fade_motion_data(manager, assembly_loader, *fk) {
                Some(fade) if !fade.parameter_ids.is_empty() => {
                    if let Some(m3) =
                        convert_fade_motion_to_motion3(&fade, &param_set, &part_set, options.force_bezier)
                    {
                        create_contained_dir(output_root, &motions_dir, sink)?;
                        let raw_name = if !fade.motion_name.is_empty() {
                            fade.motion_name.clone()
                        } else if !fade.asset_name.is_empty() {
                            fade.asset_name.clone()
                        } else {
                            format!("motion_{}", fk.path_id)
                        };
                        let stem = raw_name
                            .trim_end_matches(".motion3.json")
                            .trim_end_matches(".fade");
                        let base_m = sanitize_filename_component(stem);
                        let mut mname = base_m.clone();
                        let mut n = 1usize;
                        while !used_motion_names.insert(mname.to_ascii_lowercase()) {
                            mname = format!("{base_m}_{n}");
                            n += 1;
                        }
                        let rel = format!("motions/{mname}.motion3.json");
                        write_l2d_file(
                            output_root,
                            &dest_dir.join(&rel),
                            serde_json::to_string_pretty(&m3)?.as_bytes(),
                            overwrite_existing,
                            sink,
                        )?;
                        motion_refs
                            .entry(mname)
                            .or_default()
                            .push(serde_json::json!({ "File": rel }));
                    }
                }
                _ => {
                    let msg = format!(
                        "Live2D '{model_name}': could not parse CubismFadeMotionData (PathID={})",
                        fk.path_id
                    );
                    manager.logger.warn(msg.clone());
                    warnings.push(msg);
                }
            }
        }
    }

    // AnimationClip path (explicitly selected, AnimationClipV2 mode, or MonoBehaviour fallback when 0 fade motions exported)
    if motion_refs.is_empty() {
        let clip_keys: Vec<ObjectKey> = if let Some(explicit) = explicit_clips {
            explicit.to_vec()
        } else {
            manager
                .object_order
                .iter()
                .copied()
                .filter(|&k| {
                    is_related(k)
                        && manager
                            .objects
                            .get(&k)
                            .is_some_and(|o| o.class_type == ClassIDType::AnimationClip)
                })
                .collect()
        };

        if !clip_keys.is_empty() {
            let mut path_hash_map: HashMap<u32, (&'static str, String)> = HashMap::new();
            for p in &parsed.info.param_names {
                let h_full = crc32fast::hash(format!("Parameters/{p}").as_bytes());
                path_hash_map.insert(h_full, ("Parameter", p.clone()));
                let h_bare = crc32fast::hash(p.as_bytes());
                path_hash_map
                    .entry(h_bare)
                    .or_insert(("Parameter", p.clone()));
            }
            for p in &parsed.info.part_names {
                let h_full = crc32fast::hash(format!("Parts/{p}").as_bytes());
                path_hash_map.insert(h_full, ("PartOpacity", p.clone()));
                let h_bare = crc32fast::hash(p.as_bytes());
                path_hash_map
                    .entry(h_bare)
                    .or_insert(("PartOpacity", p.clone()));
            }

            for ck in clip_keys {
                if let Some(ParsedObject::AnimationClip(clip)) =
                    manager.objects.get(&ck).map(|o| &o.parsed)
                {
                    if let Some(m3) = convert_clip_to_motion3(
                        manager,
                        ck.file_index,
                        clip,
                        &path_hash_map,
                        options.force_bezier,
                    ) {
                        create_contained_dir(output_root, &motions_dir, sink)?;
                        let base_m = sanitize_filename_component(&clip.name);
                        let mut mname = base_m.clone();
                        let mut n = 1usize;
                        while !used_motion_names.insert(mname.to_ascii_lowercase()) {
                            mname = format!("{base_m}_{n}");
                            n += 1;
                        }
                        let rel = format!("motions/{mname}.motion3.json");
                        write_l2d_file(
                            output_root,
                            &dest_dir.join(&rel),
                            serde_json::to_string_pretty(&m3)?.as_bytes(),
                            overwrite_existing,
                            sink,
                        )?;
                        motion_refs
                            .entry(mname)
                            .or_default()
                            .push(serde_json::json!({ "File": rel }));
                    }
                }
            }
        }
    }

    if texture_refs.is_empty() {
        if failed_textures == 0 && file_parse_failed_textures > 0 {
            failed_textures = file_parse_failed_textures;
        }
        let msg = format!("Live2D '{model_name}': no textures exported for model");
        manager.logger.warn(msg.clone());
        warnings.push(msg);
    }

    // 4. Write .cdi3.json
    let cdi_filename = format!("{model_name}.cdi3.json");
    let mut params_sorted = parsed.info.param_names.clone();
    params_sorted.sort_by_key(|s| s.to_ascii_lowercase());
    let mut parts_sorted = parsed.info.part_names.clone();
    parts_sorted.sort_by_key(|s| s.to_ascii_lowercase());
    let cdi_json = serde_json::json!({
        "Version": 3,
        "Parameters": params_sorted.iter().map(|id| serde_json::json!({
            "Id": id, "GroupId": "", "Name": id
        })).collect::<Vec<_>>(),
        "ParameterGroups": [],
        "Parts": parts_sorted.iter().map(|id| serde_json::json!({
            "Id": id, "Name": id
        })).collect::<Vec<_>>()
    });
    write_l2d_file(
        output_root,
        &dest_dir.join(&cdi_filename),
        serde_json::to_string_pretty(&cdi_json)?.as_bytes(),
        overwrite_existing,
        sink,
    )?;

    // Sort texture references deterministically (matching AssetStudioMod)
    texture_refs.sort();

    // 5. Write .model3.json
    let mut file_refs = serde_json::Map::new();
    file_refs.insert("Moc".into(), serde_json::json!(moc_filename));
    file_refs.insert("Textures".into(), serde_json::json!(texture_refs));
    file_refs.insert("DisplayInfo".into(), serde_json::json!(cdi_filename));
    if !expression_refs.is_empty() {
        file_refs.insert("Expressions".into(), serde_json::json!(expression_refs));
    }
    if !motion_refs.is_empty() {
        file_refs.insert("Motions".into(), serde_json::json!(motion_refs));
    }

    let model3 = serde_json::json!({
        "Version": 3,
        "FileReferences": file_refs,
        "Groups": [
            { "Target": "Parameter", "Name": "EyeBlink", "Ids": [] },
            { "Target": "Parameter", "Name": "LipSync", "Ids": [] }
        ]
    });
    write_l2d_file(
        output_root,
        &dest_dir.join(format!("{model_name}.model3.json")),
        serde_json::to_string_pretty(&model3)?.as_bytes(),
        overwrite_existing,
        sink,
    )?;

    Ok(Live2DExportOutcome {
        output_dir: dest_dir,
        texture_count: texture_refs.len(),
        failed_textures,
        motion_count: motion_refs.len(),
        expression_count: expression_refs.len(),
        warnings,
    })
}

fn mono_script_class_name(
    manager: &AssetsManager,
    key: ObjectKey,
    mb: &assetstudio_core::classes::MonoBehaviour,
) -> String {
    manager
        .resolve_pptr(key.file_index, mb.script)
        .and_then(|sk| match manager.objects.get(&sk).map(|o| &o.parsed) {
            Some(ParsedObject::MonoScript(ms)) => Some(ms.class_name.clone()),
            _ => None,
        })
        .unwrap_or_default()
}

fn extract_pptr_array(json: &serde_json::Value, field: &str) -> Vec<PPtr> {
    let mut out = Vec::new();
    if let Some(arr) = json.get(field).and_then(|x| x.as_array()) {
        for item in arr {
            let file_id = item
                .get("m_FileID")
                .and_then(|v| v.as_i64())
                .unwrap_or(0) as i32;
            let path_id = item
                .get("m_PathID")
                .and_then(|v| v.as_i64())
                .unwrap_or(0);
            if path_id != 0 {
                out.push(PPtr { file_id, path_id });
            }
        }
    }
    out
}

#[derive(Debug, Clone)]
struct MotionKeyframe {
    time: f32,
    value: f32,
    in_slope: f32,
    out_slope: f32,
}

#[derive(Debug, Clone)]
struct ParsedFadeMotion {
    asset_name: String,
    motion_name: String,
    fade_in_time: f32,
    fade_out_time: f32,
    motion_length: f32,
    parameter_ids: Vec<String>,
    parameter_curves: Vec<Vec<MotionKeyframe>>,
    parameter_fade_in_times: Vec<f32>,
    parameter_fade_out_times: Vec<f32>,
}

fn parse_fade_motion_data(
    manager: &AssetsManager,
    assembly_loader: &AssemblyLoader,
    key: ObjectKey,
) -> Option<ParsedFadeMotion> {
    let mb = match manager.objects.get(&key).map(|o| &o.parsed) {
        Some(ParsedObject::MonoBehaviour(mb)) => mb,
        _ => return None,
    };

    // 1. Try TypeTree / AssemblyLoader JSON first
    let tt = resolve_monobehaviour_typetree(manager, assembly_loader, key);
    if let Some(json) = manager.dump_object_json(key, tt.as_ref()) {
        if let Some(parsed) = parse_fade_motion_from_json(&mb.name, &json) {
            return Some(parsed);
        }
    }

    // 2. Fallback: direct Unity binary deserialization of standard `CubismFadeMotionData` fields
    parse_fade_motion_binary(manager, key, mb)
}

fn json_f32(v: Option<&serde_json::Value>, default: f32) -> f32 {
    let Some(v) = v else { return default };
    if let Some(f) = v.as_f64() {
        return f as f32;
    }
    if let Some(s) = v.as_str() {
        if s.eq_ignore_ascii_case("infinity") || s == "Infinity" {
            return f32::INFINITY;
        }
        if s.eq_ignore_ascii_case("-infinity") || s == "-Infinity" {
            return f32::NEG_INFINITY;
        }
    }
    default
}

fn parse_fade_motion_from_json(
    asset_name: &str,
    json: &serde_json::Value,
) -> Option<ParsedFadeMotion> {
    let param_ids: Vec<String> = json
        .get("ParameterIds")?
        .as_array()?
        .iter()
        .map(|v| v.as_str().unwrap_or_default().to_string())
        .collect();
    let curves_arr = json.get("ParameterCurves")?.as_array()?;
    let mut parameter_curves = Vec::with_capacity(curves_arr.len());
    for c_val in curves_arr {
        let mut keys = Vec::new();
        if let Some(k_arr) = c_val.get("m_Curve").and_then(|x| x.as_array()) {
            for kv in k_arr {
                keys.push(MotionKeyframe {
                    time: json_f32(kv.get("time"), 0.0),
                    value: json_f32(kv.get("value"), 0.0),
                    in_slope: json_f32(kv.get("inSlope"), 0.0),
                    out_slope: json_f32(kv.get("outSlope"), 0.0),
                });
            }
        }
        parameter_curves.push(keys);
    }
    let fade_ins: Vec<f32> = json
        .get("ParameterFadeInTimes")
        .and_then(|x| x.as_array())
        .map(|arr| arr.iter().map(|v| json_f32(Some(v), -1.0)).collect())
        .unwrap_or_default();
    let fade_outs: Vec<f32> = json
        .get("ParameterFadeOutTimes")
        .and_then(|x| x.as_array())
        .map(|arr| arr.iter().map(|v| json_f32(Some(v), -1.0)).collect())
        .unwrap_or_default();

    Some(ParsedFadeMotion {
        asset_name: asset_name.to_string(),
        motion_name: json
            .get("MotionName")
            .and_then(|x| x.as_str())
            .unwrap_or(asset_name)
            .to_string(),
        fade_in_time: json_f32(json.get("FadeInTime"), 0.0),
        fade_out_time: json_f32(json.get("FadeOutTime"), 0.0),
        motion_length: json_f32(json.get("MotionLength"), 0.0),
        parameter_ids: param_ids,
        parameter_curves,
        parameter_fade_in_times: fade_ins,
        parameter_fade_out_times: fade_outs,
    })
}

fn parse_fade_motion_binary(
    manager: &AssetsManager,
    key: ObjectKey,
    mb: &assetstudio_core::classes::MonoBehaviour,
) -> Option<ParsedFadeMotion> {
    let mut r = manager.make_object_reader(key)?;
    r.set_position(mb.data_offset);
    let motion_name = r.read_aligned_string().ok()?;
    let fade_in_time = r.read_f32().ok()?;
    let fade_out_time = r.read_f32().ok()?;
    let parameter_ids = r.read_string_array().ok()?;
    let curve_count = r.read_checked_count(12).ok()?;
    let mut parameter_curves = Vec::with_capacity(curve_count);
    for _ in 0..curve_count {
        let kf_count = r.read_checked_count(16).ok()?;
        let mut keys = Vec::with_capacity(kf_count);
        for _ in 0..kf_count {
            let time = r.read_f32().ok()?;
            let value = r.read_f32().ok()?;
            let in_slope = r.read_f32().ok()?;
            let out_slope = r.read_f32().ok()?;
            if r.version.ge_major(2018) {
                let _weighted = r.read_i32().ok()?;
                let _in_w = r.read_f32().ok()?;
                let _out_w = r.read_f32().ok()?;
            }
            keys.push(MotionKeyframe {
                time,
                value,
                in_slope,
                out_slope,
            });
        }
        let _pre_inf = r.read_i32().ok()?;
        let _post_inf = r.read_i32().ok()?;
        if r.version.ge_tuple2(5, 3) {
            let _rot_order = r.read_i32().ok()?;
        }
        parameter_curves.push(keys);
    }
    let parameter_fade_in_times = r.read_f32_array().ok()?;
    let parameter_fade_out_times = r.read_f32_array().ok()?;
    let motion_length = r.read_f32().ok()?;

    Some(ParsedFadeMotion {
        asset_name: mb.name.clone(),
        motion_name,
        fade_in_time,
        fade_out_time,
        motion_length,
        parameter_ids,
        parameter_curves,
        parameter_fade_in_times,
        parameter_fade_out_times,
    })
}

/// Builds Cubism `.motion3.json` flattened `Segments` matching AssetStudioMod `CubismMotion3Json.cs`.
/// Returns `(segments, segment_count, point_count)`.
fn build_cubism_segments(
    keys: &[MotionKeyframe],
    duration: f32,
    force_bezier: bool,
) -> (Vec<f32>, usize, usize) {
    if keys.is_empty() {
        return (Vec::new(), 0, 0);
    }
    let mut segs = Vec::with_capacity(keys.len() * 4);
    let mut seg_count = 0usize;
    let mut pt_count = 0usize;

    segs.push(keys[0].time);
    segs.push(keys[0].value);
    pt_count += 1;

    if keys.len() == 1 {
        let seg_id = if keys[0].in_slope.is_infinite() && keys[0].in_slope.is_sign_positive() {
            2.0
        } else {
            0.0
        };
        segs.push(seg_id);
        segs.push(duration);
        segs.push(keys[0].value);
        seg_count += 1;
        pt_count += 1;
        return (segs, seg_count, pt_count);
    }

    let mut j = 1usize;
    while j < keys.len() {
        let cur = &keys[j];
        let prev = &keys[j - 1];

        // InverseSteppedSegment (ID = 3)
        if (cur.time - prev.time - 0.01).abs() < 0.0001 {
            if let Some(next) = keys.get(j + 1) {
                if (next.value - cur.value).abs() < 1e-6 {
                    segs.push(3.0);
                    segs.push(next.time);
                    segs.push(next.value);
                    j += 2;
                    pt_count += 1;
                    seg_count += 1;
                    continue;
                }
            }
        }

        if cur.in_slope.is_infinite() && cur.in_slope.is_sign_positive() {
            // SteppedSegment (ID = 2)
            segs.push(2.0);
            segs.push(cur.time);
            segs.push(cur.value);
            pt_count += 1;
        } else if prev.out_slope == 0.0 && cur.in_slope.abs() < 0.0001 && !force_bezier {
            // LinearSegment (ID = 0)
            segs.push(0.0);
            segs.push(cur.time);
            segs.push(cur.value);
            pt_count += 1;
        } else {
            // BezierSegment (ID = 1)
            let tangent_len = (cur.time - prev.time) / 3.0;
            let p1_x = prev.time + tangent_len;
            let p1_y = prev.out_slope * tangent_len + prev.value;
            let p2_x = cur.time - tangent_len;
            let p2_y = cur.value - cur.in_slope * tangent_len;
            segs.push(1.0);
            segs.push(p1_x);
            segs.push(p1_y);
            segs.push(p2_x);
            segs.push(p2_y);
            segs.push(cur.time);
            segs.push(cur.value);
            pt_count += 3;
        }
        seg_count += 1;
        j += 1;
    }

    (segs, seg_count, pt_count)
}

fn convert_fade_motion_to_motion3(
    fade: &ParsedFadeMotion,
    param_names: &HashSet<&str>,
    part_names: &HashSet<&str>,
    force_bezier: bool,
) -> Option<serde_json::Value> {
    let duration = fade.motion_length.max(0.0);
    let mut total_segments = 0usize;
    let mut total_points = 0usize;
    let mut curves_json = Vec::new();

    for (i, keys) in fade.parameter_curves.iter().enumerate() {
        if keys.is_empty() {
            continue;
        }
        let Some(param_id) = fade.parameter_ids.get(i) else {
            continue;
        };
        let target = match param_id.as_str() {
            "Opacity" | "EyeBlink" | "LipSync" => "Model",
            other if param_names.contains(other) => "Parameter",
            other if part_names.contains(other) => "PartOpacity",
            other => {
                if other.to_ascii_lowercase().contains("part") {
                    "PartOpacity"
                } else {
                    "Parameter"
                }
            }
        };
        let (segs, sc, pc) = build_cubism_segments(keys, duration, force_bezier);
        total_segments += sc;
        total_points += pc;
        let mut curve_obj = serde_json::json!({
            "Target": target,
            "Id": param_id,
            "Segments": segs
        });
        if let Some(&fi) = fade.parameter_fade_in_times.get(i) {
            if fi >= 0.0 {
                curve_obj["FadeInTime"] = serde_json::json!(fi);
            }
        }
        if let Some(&fo) = fade.parameter_fade_out_times.get(i) {
            if fo >= 0.0 {
                curve_obj["FadeOutTime"] = serde_json::json!(fo);
            }
        }
        curves_json.push(curve_obj);
    }

    if curves_json.is_empty() {
        return None;
    }

    Some(serde_json::json!({
        "Version": 3,
        "Meta": {
            "Duration": duration,
            "Fps": 30.0,
            "Loop": true,
            "AreBeziersRestricted": true,
            "FadeInTime": fade.fade_in_time,
            "FadeOutTime": fade.fade_out_time,
            "CurveCount": curves_json.len(),
            "TotalSegmentCount": total_segments,
            "TotalPointCount": total_points,
            "UserDataCount": 0,
            "TotalUserDataSize": 0
        },
        "Curves": curves_json
    }))
}

fn build_exp3_json(json: &serde_json::Value) -> serde_json::Value {
    let fade_in = json.get("FadeInTime").and_then(|x| x.as_f64()).unwrap_or(0.5);
    let fade_out = json
        .get("FadeOutTime")
        .and_then(|x| x.as_f64())
        .unwrap_or(0.5);
    let mut params = Vec::new();
    if let Some(arr) = json.get("Parameters").and_then(|x| x.as_array()) {
        for p in arr {
            let id = p.get("Id").and_then(|x| x.as_str()).unwrap_or("");
            let val = p.get("Value").and_then(|x| x.as_f64()).unwrap_or(0.0);
            let blend = match p.get("Blend").and_then(|x| x.as_i64()).unwrap_or(0) {
                1 => "Add",
                2 => "Multiply",
                _ => "Overwrite",
            };
            params.push(serde_json::json!({
                "Id": id,
                "Value": val,
                "Blend": blend
            }));
        }
    }
    serde_json::json!({
        "Type": "Live2D Expression",
        "FadeInTime": fade_in,
        "FadeOutTime": fade_out,
        "Parameters": params
    })
}

fn resolve_live2d_binding(
    manager: &AssetsManager,
    clip_file_index: usize,
    binding: &assetstudio_core::classes::animation::GenericBinding,
    path_map: &HashMap<u32, (&'static str, String)>,
) -> Option<(&'static str, String)> {
    if binding.path != 0 {
        if let Some((target, id)) = path_map.get(&binding.path) {
            return Some((*target, id.clone()));
        }
    }
    if let Some(sk) = manager.resolve_pptr(clip_file_index, binding.script) {
        if let Some(ParsedObject::MonoScript(ms)) = manager.objects.get(&sk).map(|o| &o.parsed) {
            return match ms.class_name.as_str() {
                "CubismRenderController" => Some(("Model", "Opacity".to_string())),
                "CubismEyeBlinkController" => Some(("Model", "EyeBlink".to_string())),
                "CubismMouthController" => Some(("Model", "LipSync".to_string())),
                _ => None,
            };
        }
    }
    None
}

fn convert_clip_to_motion3(
    manager: &AssetsManager,
    clip_file_index: usize,
    clip: &assetstudio_core::classes::AnimationClip,
    path_map: &HashMap<u32, (&'static str, String)>,
    force_bezier: bool,
) -> Option<serde_json::Value> {
    let fps = if clip.sample_rate > 0.0 {
        clip.sample_rate
    } else {
        30.0
    };
    let mut duration = clip.muscle_clip.stop_time.max(0.0);
    let mut curves_map: BTreeMap<(String, String), Vec<MotionKeyframe>> = BTreeMap::new();

    // 1. Legacy float_curves (if legacy clip)
    if clip.legacy {
        for fc in &clip.float_curves {
            let h = crc32fast::hash(fc.path.as_bytes());
            if let Some((target, id)) = path_map.get(&h) {
                let entry = curves_map
                    .entry(((*target).to_string(), id.clone()))
                    .or_default();
                for k in &fc.curve.curve {
                    duration = duration.max(k.time);
                    entry.push(MotionKeyframe {
                        time: k.time,
                        value: k.value,
                        in_slope: k.in_slope,
                        out_slope: k.out_slope,
                    });
                }
            }
        }
    }

    // 2. Generic MuscleClip: StreamedClip + DenseClip + ConstantClip (all three!)
    let mc = &clip.muscle_clip;
    let bindings = &clip.clip_binding_constant;
    let stream_count = mc.clip.streamed_clip.curve_count as usize;
    let dense_count = mc.clip.dense_clip.curve_count as usize;

    // 2a. StreamedClip (preserving in_slope & out_slope!)
    let frames = mc.clip.streamed_clip.read_frames();
    if frames.len() > 2 {
        for frame in &frames[1..frames.len() - 1] {
            for k in &frame.key_list {
                if let Some(b) = bindings.find_binding(k.index as usize) {
                    if let Some((target, id)) =
                        resolve_live2d_binding(manager, clip_file_index, b, path_map)
                    {
                        curves_map
                            .entry((target.to_string(), id))
                            .or_default()
                            .push(MotionKeyframe {
                                time: frame.time,
                                value: k.value,
                                in_slope: k.in_slope,
                                out_slope: k.out_slope,
                            });
                    }
                }
            }
        }
    }

    // 2b. DenseClip
    let dc = &mc.clip.dense_clip;
    if dc.frame_count > 0 && dc.curve_count > 0 && dc.sample_rate > 0.0 {
        for f in 0..dc.frame_count as usize {
            let t = dc.begin_time + (f as f32) / dc.sample_rate;
            for c in 0..dense_count {
                if let Some(b) = bindings.find_binding(stream_count + c) {
                    if let Some((target, id)) =
                        resolve_live2d_binding(manager, clip_file_index, b, path_map)
                    {
                        if let Some(&v) = dc.sample_array.get(f * dense_count + c) {
                            curves_map
                                .entry((target.to_string(), id))
                                .or_default()
                                .push(MotionKeyframe {
                                    time: t,
                                    value: v,
                                    in_slope: 0.0,
                                    out_slope: 0.0,
                                });
                        }
                    }
                }
            }
        }
    }

    // 2c. ConstantClip (matching Mod `CubismMotion3Converter.cs:59-70`: emit start=0.0 and end=stop_time!)
    let cc = &mc.clip.constant_clip;
    if !cc.data.is_empty() {
        for (c, &v) in cc.data.iter().enumerate() {
            if let Some(b) = bindings.find_binding(stream_count + dense_count + c) {
                if let Some((target, id)) =
                    resolve_live2d_binding(manager, clip_file_index, b, path_map)
                {
                    let entry = curves_map.entry((target.to_string(), id)).or_default();
                    entry.push(MotionKeyframe {
                        time: 0.0,
                        value: v,
                        in_slope: 0.0,
                        out_slope: 0.0,
                    });
                    entry.push(MotionKeyframe {
                        time: duration,
                        value: v,
                        in_slope: 0.0,
                        out_slope: 0.0,
                    });
                }
            }
        }
    }

    if curves_map.is_empty() {
        return None;
    }

    let mut total_segments = 0usize;
    let mut total_points = 0usize;
    let mut curves_json = Vec::new();
    for ((target, id), mut pts) in curves_map {
        if pts.is_empty() {
            continue;
        }
        pts.sort_by(|a, b| a.time.total_cmp(&b.time));
        let (segs, sc, pc) = build_cubism_segments(&pts, duration, force_bezier);
        total_segments += sc;
        total_points += pc;
        curves_json.push(serde_json::json!({
            "Target": target,
            "Id": id,
            "Segments": segs
        }));
    }

    Some(serde_json::json!({
        "Version": 3,
        "Meta": {
            "Duration": duration,
            "Fps": fps,
            "Loop": true,
            "AreBeziersRestricted": true,
            "CurveCount": curves_json.len(),
            "TotalSegmentCount": total_segments,
            "TotalPointCount": total_points,
            "UserDataCount": 0,
            "TotalUserDataSize": 0
        },
        "Curves": curves_json
    }))
}

pub fn sanitize_filename(name: &str) -> String {
    sanitize_filename_component(name)
}

/// Token-boundary-safe Live2D model name matcher for containerless files containing multiple
/// `.moc3` models (e.g. `hero` matches `hero_tex_00`, `hero.2048`, `hero-idle`, but NEVER
/// matches `hero2_tex_00` or steals assets belonging to a more specific sibling model `hero2`).
fn matches_live2d_model_token(
    candidate: &str,
    model_lower: &str,
    sibling_models: &[String],
) -> bool {
    let cand = candidate.to_ascii_lowercase();
    if !has_token_match(&cand, model_lower) {
        return false;
    }
    // Reject if a more specific (longer) sibling model also matches on a token boundary
    for sib in sibling_models {
        if sib != model_lower && sib.len() > model_lower.len() && has_token_match(&cand, sib) {
            return false;
        }
    }
    true
}

fn write_l2d_file(
    output_root: &Path,
    target: &Path,
    data: &[u8],
    overwrite_existing: bool,
    sink: &dyn ExportSink,
) -> Result<()> {
    if overwrite_existing {
        write_contained_file(output_root, target, data, sink)
    } else if write_contained_file_exclusive(output_root, target, data, sink)? {
        Ok(())
    } else {
        Err(AssetStudioError::Io(std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            format!("Refusing to overwrite existing Live2D file: {}", target.display()),
        )))
    }
}

fn has_token_match(cand_lower: &str, needle_lower: &str) -> bool {
    if needle_lower.is_empty() {
        return false;
    }
    if cand_lower == needle_lower {
        return true;
    }
    let is_sep = |b: u8| matches!(b, b'_' | b'-' | b'.' | b' ' | b'/' | b'\\');
    let bytes = cand_lower.as_bytes();
    let nlen = needle_lower.len();
    let mut start = 0usize;
    while start <= cand_lower.len() {
        let Some(rel) = cand_lower[start..].find(needle_lower) else {
            break;
        };
        let pos = start + rel;
        let end = pos + nlen;
        let left_ok = pos == 0 || is_sep(bytes[pos - 1]);
        let right_ok = end == bytes.len() || is_sep(bytes[end]);
        if left_ok && right_ok {
            return true;
        }
        // Advance strictly by full UTF-8 character width so multibyte names (e.g. `猫` / `猫2`) never panic!
        let step = cand_lower[pos..]
            .chars()
            .next()
            .map_or(1, char::len_utf8);
        start = pos + step;
    }
    false
}
