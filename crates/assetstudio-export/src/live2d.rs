use crate::assembly::AssemblyLoader;
use crate::sink::{ExportSink, FsSink};
use crate::texture::{ImageFormat, decode_texture2d, encode_image};
use assetstudio_core::class_id::ClassIDType;
use assetstudio_core::classes::{ObjectKey, ParsedObject};
use assetstudio_core::io::{EndianReader, EndianType};
use assetstudio_core::{AssetStudioError, AssetsManager, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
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

    // Check MonoScript name or probe MOC3 magic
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
        if !is_moc_script {
            return None;
        }
        return None;
    }

    let sdk_ver = match moc_bytes.get(4).copied().unwrap_or(0) {
        1 => "3.0",
        2 => "3.3",
        3 => "4.0",
        4 => "4.2",
        5 => "5.0",
        6 => "5.3",
        v => return Some(fallback_moc(key, &mb.name, container_path, format!("Unknown ({v})"), moc_bytes)),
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
    export_live2d_model_with_sink(
        manager,
        assembly_loader,
        moc_key,
        container_map,
        output_root,
        options,
        explicit_clips,
        &FsSink,
    )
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
    let moc_container = container_map
        .get(&moc_key)
        .map(String::as_str)
        .unwrap_or("");
    let parsed = try_parse_cubism_moc(manager, moc_key, moc_container).ok_or_else(|| {
        AssetStudioError::InvalidData("selected asset is not a valid CubismMoc".into())
    })?;

    let model_name = sanitize_filename(&parsed.info.model_name);
    let sf = &manager.assets_file_list[moc_key.file_index];
    let subdir = match options.model_group_option {
        Live2DModelGroupOption::ContainerPath if !moc_container.is_empty() => {
            Path::new(moc_container)
                .parent()
                .map(|p| p.to_path_buf())
                .unwrap_or_else(|| PathBuf::from(&model_name))
        }
        Live2DModelGroupOption::SourceFileName => {
            let stem = Path::new(&sf.file_name)
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| model_name.clone());
            PathBuf::from(stem)
        }
        _ => PathBuf::from(&model_name),
    };

    let dest_dir = output_root.join("Live2DOutput").join(subdir);
    let tex_dir = dest_dir.join("textures");
    let motions_dir = dest_dir.join("motions");
    let exp_dir = dest_dir.join("expressions");
    sink.create_dir_all(&dest_dir)?;

    // 1. Write .moc3
    let moc_filename = format!("{model_name}.moc3");
    sink.write_file(&dest_dir.join(&moc_filename), &parsed.moc_bytes)?;

    // 2. Collect sibling assets (textures, clips, expressions) by container base or source file
    let base_container = moc_container
        .rfind('/')
        .map(|i| &moc_container[..i])
        .unwrap_or("");

    let is_related = |k: ObjectKey| -> bool {
        if options.search_by_filename || base_container.is_empty() {
            k.file_index == moc_key.file_index
        } else {
            container_map
                .get(&k)
                .is_some_and(|c| c.starts_with(base_container))
        }
    };

    let mut texture_refs = Vec::new();
    let mut motion_refs: BTreeMap<String, Vec<serde_json::Value>> = BTreeMap::new();
    let mut expression_refs = Vec::new();

    for &k in &manager.object_order {
        if !is_related(k) {
            continue;
        }
        let Some(obj) = manager.objects.get(&k) else {
            continue;
        };
        match &obj.parsed {
            ParsedObject::Texture2D(tex) => {
                if options.search_by_filename
                    && options.filter_textures
                    && !tex.name.to_ascii_lowercase().contains("texture")
                {
                    continue;
                }
                if let Ok(img) = decode_texture2d(tex, true) {
                    if let Ok(png) = encode_image(&img, ImageFormat::Png) {
                        sink.create_dir_all(&tex_dir)?;
                        let tname = format!("{}.png", sanitize_filename(&tex.name));
                        sink.write_file(&tex_dir.join(&tname), &png)?;
                        texture_refs.push(format!("textures/{tname}"));
                    }
                }
            }
            ParsedObject::MonoBehaviour(mb) => {
                let script_name = manager
                    .resolve_pptr(k.file_index, mb.script)
                    .and_then(|sk| match manager.objects.get(&sk).map(|o| &o.parsed) {
                        Some(ParsedObject::MonoScript(ms)) => Some(ms.class_name.clone()),
                        _ => None,
                    })
                    .unwrap_or_default();
                if script_name == "CubismExpressionData" {
                    let tt = assembly_loader.generate_typetree(manager, k, mb);
                    if let Some(json) = manager.dump_object_json(k, tt.as_ref()) {
                        sink.create_dir_all(&exp_dir)?;
                        let ename = sanitize_filename(&mb.name);
                        let rel = format!("expressions/{ename}.exp3.json");
                        let exp_doc = build_exp3_json(&json);
                        sink.write_file(
                            &dest_dir.join(&rel),
                            serde_json::to_string_pretty(&exp_doc)?.as_bytes(),
                        )?;
                        expression_refs.push(serde_json::json!({
                            "Name": ename,
                            "File": rel
                        }));
                    }
                }
            }
            _ => {}
        }
    }

    // 3. Export motions from explicit clips or sibling AnimationClips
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
            let h = crc32fast::hash(format!("Parameters/{p}").as_bytes());
            path_hash_map.insert(h, ("Parameter", p.clone()));
        }
        for p in &parsed.info.part_names {
            let h = crc32fast::hash(format!("Parts/{p}").as_bytes());
            path_hash_map.insert(h, ("PartOpacity", p.clone()));
        }

        for ck in clip_keys {
            if let Some(ParsedObject::AnimationClip(clip)) =
                manager.objects.get(&ck).map(|o| &o.parsed)
            {
                if let Some(m3) = convert_clip_to_motion3(clip, &path_hash_map) {
                    sink.create_dir_all(&motions_dir)?;
                    let mname = sanitize_filename(&clip.name);
                    let rel = format!("motions/{mname}.motion3.json");
                    sink.write_file(
                        &dest_dir.join(&rel),
                        serde_json::to_string_pretty(&m3)?.as_bytes(),
                    )?;
                    motion_refs
                        .entry(mname)
                        .or_default()
                        .push(serde_json::json!({ "File": rel }));
                }
            }
        }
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
    sink.write_file(
        &dest_dir.join(&cdi_filename),
        serde_json::to_string_pretty(&cdi_json)?.as_bytes(),
    )?;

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
    sink.write_file(
        &dest_dir.join(format!("{model_name}.model3.json")),
        serde_json::to_string_pretty(&model3)?.as_bytes(),
    )?;

    Ok(dest_dir)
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

fn convert_clip_to_motion3(
    clip: &assetstudio_core::classes::AnimationClip,
    path_map: &HashMap<u32, (&'static str, String)>,
) -> Option<serde_json::Value> {
    let fps = if clip.sample_rate > 0.0 {
        clip.sample_rate
    } else {
        30.0
    };
    let duration = clip.muscle_clip.stop_time.max(0.0);
    let mut curves_map: BTreeMap<(String, String), Vec<(f32, f32)>> = BTreeMap::new();

    // Extract from DenseClip + ConstantClip + StreamedClip
    let mc = &clip.muscle_clip;
    let bindings = &clip.clip_binding_constant;
    let stream_count = mc.clip.streamed_clip.curve_count as usize;
    let dense_count = mc.clip.dense_clip.curve_count as usize;

    let frames = mc.clip.streamed_clip.read_frames();
    if frames.len() > 2 {
        for frame in &frames[1..frames.len() - 1] {
            for k in &frame.key_list {
                if let Some(b) = bindings.find_binding(k.index as usize) {
                    if let Some((target, id)) = path_map.get(&b.path) {
                        curves_map
                            .entry(((*target).to_string(), id.clone()))
                            .or_default()
                            .push((frame.time, k.value));
                    }
                }
            }
        }
    }

    let dc = &mc.clip.dense_clip;
    if dc.frame_count > 0 && dc.curve_count > 0 && dc.sample_rate > 0.0 {
        for f in 0..dc.frame_count as usize {
            let t = dc.begin_time + (f as f32) / dc.sample_rate;
            for c in 0..dense_count {
                if let Some(b) = bindings.find_binding(stream_count + c) {
                    if let Some((target, id)) = path_map.get(&b.path) {
                        if let Some(&v) = dc.sample_array.get(f * dense_count + c) {
                            curves_map
                                .entry(((*target).to_string(), id.clone()))
                                .or_default()
                                .push((t, v));
                        }
                    }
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
    for ((target, id), pts) in curves_map {
        if pts.is_empty() {
            continue;
        }
        let mut segs = Vec::with_capacity(pts.len() * 3);
        segs.push(pts[0].0);
        segs.push(pts[0].1);
        total_points += 1;
        for &(t, v) in &pts[1..] {
            segs.push(0.0); // Linear segment type = 0
            segs.push(t);
            segs.push(v);
            total_segments += 1;
            total_points += 1;
        }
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
    let cleaned: String = name
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '\0' => '_',
            _ => c,
        })
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        "unnamed".to_string()
    } else {
        trimmed.to_string()
    }
}
