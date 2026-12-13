use crate::model::{
    ImportedAnimation, ImportedFrame, ImportedMaterial, ImportedMesh, ImportedModel,
};
use crate::sink::{
    ExportSink, FsSink, create_contained_dir, sanitize_filename_component, write_contained_file,
    write_contained_file_exclusive,
};
use crate::texture::{ImageFormat, encode_image};
use assetstudio_core::math::{Matrix4x4, Quaternion, Vector3};
use assetstudio_core::{AssetStudioError, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write as FmtWrite;
use std::path::Path;

const FBX_TIME_UNIT: i64 = 46_186_158_000;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FbxSettings {
    pub euler_filter: bool,
    pub filter_precision: f32,
    pub export_all_nodes: bool,
    pub export_skins: bool,
    pub export_animations: bool,
    pub export_blend_shape: bool,
    pub dump_materials: bool,
    pub cast_to_bone: bool,
    pub bone_size: i32,
    pub scale_factor: f32,
    /// 0 = Binary, 1 = ASCII
    pub fbx_format: i32,
    /// Supported FBX versions:
    /// 3 = FBX 2014 / 2015 (7.4, 32-bit binary records)
    /// 4..=7 = FBX 2016 – 2020 (7.5, 64-bit binary records)
    pub fbx_version_index: i32,
    pub export_all_uvs_as_diffuse_maps: bool,
    pub uv_bindings: BTreeMap<i32, i32>,
}

impl FbxSettings {
    /// Resolves `fbx_version_index` to a spec-compliant `(numeric_version, ascii_label)`.
    /// Versions >= 7500 use 64-bit binary record headers; 7400 uses 32-bit binary record headers.
    pub fn resolved_fbx_version(&self) -> (u32, &'static str) {
        if self.fbx_version_index >= 4 {
            (7500, "7.5.0")
        } else {
            (7400, "7.4.0")
        }
    }
}

impl Default for FbxSettings {
    fn default() -> Self {
        let mut uv_bindings = BTreeMap::new();
        for i in 0..8 {
            uv_bindings.insert(i, i + 1);
        }
        Self {
            euler_filter: true,
            filter_precision: 0.25,
            export_all_nodes: true,
            export_skins: true,
            export_animations: true,
            export_blend_shape: true,
            dump_materials: false,
            cast_to_bone: false,
            bone_size: 10,
            scale_factor: 1.0,
            fbx_format: 0,
            fbx_version_index: 3,
            export_all_uvs_as_diffuse_maps: false,
            uv_bindings,
        }
    }
}

/// Pure-Rust FBX 7.4 / 7.5 exporter supporting both Binary (`Kaydara FBX Binary`) and ASCII formats,
/// exporting complete hierarchy, meshes, normals, multi-UVs, vertex colors, Phong materials,
/// textures, skin clusters + bind poses, blendshape morphs, and keyframed animations with Euler unroll.
pub fn export_fbx(
    model: &ImportedModel,
    output_path: &Path,
    settings: &FbxSettings,
) -> Result<()> {
    export_fbx_with_sink(model, output_path, settings, &FsSink)
}

pub fn export_fbx_with_sink(
    model: &ImportedModel,
    output_path: &Path,
    settings: &FbxSettings,
    sink: &dyn ExportSink,
) -> Result<()> {
    let root = output_path.parent().unwrap_or_else(|| Path::new(""));
    export_fbx_with_sink_opts(model, output_path, settings, true, root, sink)
}

pub fn export_fbx_with_sink_opts(
    model: &ImportedModel,
    output_path: &Path,
    settings: &FbxSettings,
    overwrite_existing: bool,
    root_dir: &Path,
    sink: &dyn ExportSink,
) -> Result<()> {
    export_fbx_with_sink_full(
        model,
        output_path,
        settings,
        overwrite_existing,
        overwrite_existing,
        root_dir,
        sink,
    )
}

/// Exports FBX with independent overwrite control for the primary `.fbx` file vs companion textures
/// (e.g. an OS Save As dialog may confirm overwriting `Hero.fbx` while global overwrite remains off
/// for unrelated pre-existing textures in the same directory).
pub fn export_fbx_with_sink_full(
    model: &ImportedModel,
    output_path: &Path,
    settings: &FbxSettings,
    overwrite_primary: bool,
    overwrite_textures: bool,
    root_dir: &Path,
    sink: &dyn ExportSink,
) -> Result<()> {
    if !overwrite_primary && sink.exists(output_path) {
        return Err(AssetStudioError::Io(std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            format!("Refusing to overwrite existing FBX file: {}", output_path.display()),
        )));
    }

    let mut resolved_tex_names = Vec::with_capacity(model.textures.len());
    if let Some(parent) = output_path.parent() {
        if !parent.as_os_str().is_empty() {
            create_contained_dir(root_dir, parent, sink)?;
        }
        // Write companion textures beside the .fbx file; when overwrite_textures is false,
        // disambiguate colliding texture filenames and bind the exact written names in the FBX!
        let mut claimed_tex_names: HashSet<String> = HashSet::new();
        for tex in &model.textures {
            let safe_name = sanitize_filename_component(&tex.name);
            let (stem, ext_suffix) = split_filename_stem_ext(&safe_name);
            let mut suffix = 0usize;
            let final_name = loop {
                let cand = if suffix == 0 {
                    safe_name.clone()
                } else {
                    format!("{stem} ({suffix}){ext_suffix}")
                };
                let claim_key = cand.to_ascii_lowercase();
                if !claimed_tex_names.contains(&claim_key) {
                    let tex_path = if parent.as_os_str().is_empty() {
                        Path::new(&cand).to_path_buf()
                    } else {
                        parent.join(&cand)
                    };
                    if overwrite_textures {
                        write_contained_file(root_dir, &tex_path, &tex.data, sink)?;
                        claimed_tex_names.insert(claim_key);
                        break cand;
                    } else if !sink.exists(&tex_path)
                        && write_contained_file_exclusive(root_dir, &tex_path, &tex.data, sink)?
                    {
                        claimed_tex_names.insert(claim_key);
                        break cand;
                    }
                }
                suffix += 1;
            };
            resolved_tex_names.push(final_name);
        }
    }

    let (fbx_ver, ver_label) = settings.resolved_fbx_version();
    let doc = build_fbx_document(model, settings, fbx_ver, &resolved_tex_names);
    let bytes = if settings.fbx_format == 1 {
        serialize_fbx_ascii(&doc, ver_label).into_bytes()
    } else {
        serialize_fbx_binary(&doc, fbx_ver)
    };
    if overwrite_primary {
        write_contained_file(root_dir, output_path, &bytes, sink)?;
    } else if !write_contained_file_exclusive(root_dir, output_path, &bytes, sink)? {
        return Err(AssetStudioError::Io(std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            format!("Refusing to overwrite existing FBX file: {}", output_path.display()),
        )));
    }
    Ok(())
}

fn split_filename_stem_ext(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(idx) if idx > 0 && idx + 1 < name.len() => (&name[..idx], &name[idx..]),
        _ => (name, ""),
    }
}

/// Modern glTF 2.0 Binary (`.glb`) exporter preserving full node hierarchy, TRS transforms,
/// PBR materials & embedded textures, multi-UVs, vertex colors, skins, morph targets, and animations.
pub fn export_glb(model: &ImportedModel, output_path: &Path) -> Result<()> {
    export_glb_with_sink(model, output_path, &FsSink)
}

pub fn export_glb_with_sink(
    model: &ImportedModel,
    output_path: &Path,
    sink: &dyn ExportSink,
) -> Result<()> {
    let root = output_path.parent().unwrap_or_else(|| Path::new(""));
    export_glb_with_sink_full(model, output_path, root, true, sink)
}

pub fn export_glb_with_sink_opts(
    model: &ImportedModel,
    output_path: &Path,
    root_dir: &Path,
    sink: &dyn ExportSink,
) -> Result<()> {
    export_glb_with_sink_full(model, output_path, root_dir, true, sink)
}

pub fn export_glb_with_sink_full(
    model: &ImportedModel,
    output_path: &Path,
    root_dir: &Path,
    overwrite_existing: bool,
    sink: &dyn ExportSink,
) -> Result<()> {
    if !overwrite_existing && sink.exists(output_path) {
        return Err(AssetStudioError::Io(std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            format!("Refusing to overwrite existing GLB file: {}", output_path.display()),
        )));
    }
    if let Some(parent) = output_path.parent() {
        if !parent.as_os_str().is_empty() {
            create_contained_dir(root_dir, parent, sink)?;
        }
    }

    let mut bin = Vec::<u8>::new();
    let mut buffer_views = Vec::<serde_json::Value>::new();
    let mut accessors = Vec::<serde_json::Value>::new();
    let mut images_json = Vec::<serde_json::Value>::new();
    let mut textures_json = Vec::<serde_json::Value>::new();
    let mut materials_json = Vec::<serde_json::Value>::new();
    let mut meshes_json = Vec::<serde_json::Value>::new();
    let mut nodes_json = Vec::<serde_json::Value>::new();
    let mut skins_json = Vec::<serde_json::Value>::new();
    let mut animations_json = Vec::<serde_json::Value>::new();

    let push_view = |bin: &mut Vec<u8>,
                     buffer_views: &mut Vec<serde_json::Value>,
                     bytes: &[u8],
                     target: Option<u32>|
     -> usize {
        while bin.len() % 4 != 0 {
            bin.push(0);
        }
        let byte_offset = bin.len();
        bin.extend_from_slice(bytes);
        let idx = buffer_views.len();
        let mut obj = serde_json::json!({
            "buffer": 0,
            "byteOffset": byte_offset,
            "byteLength": bytes.len()
        });
        if let Some(t) = target {
            obj["target"] = serde_json::json!(t);
        }
        buffer_views.push(obj);
        idx
    };

    // 1. Embed textures & images (glTF 2.0 core supports image/png & image/jpeg; transcode BMP/TGA/WebP -> PNG)
    let mut tex_idx_to_gltf_tex: HashMap<usize, usize> = HashMap::new();
    for (ti, tex) in model.textures.iter().enumerate() {
        let (img_bytes, mime): (std::borrow::Cow<'_, [u8]>, &str) = match tex.mime_type.as_str() {
            "image/png" => (std::borrow::Cow::Borrowed(&tex.data), "image/png"),
            "image/jpeg" => (std::borrow::Cow::Borrowed(&tex.data), "image/jpeg"),
            _ => {
                if let Ok(dyn_img) = image::load_from_memory(&tex.data) {
                    if let Ok(png) = encode_image(&dyn_img.to_rgba8(), ImageFormat::Png) {
                        (std::borrow::Cow::Owned(png), "image/png")
                    } else {
                        continue;
                    }
                } else {
                    continue;
                }
            }
        };
        let bv = push_view(&mut bin, &mut buffer_views, &img_bytes, None);
        let img_idx = images_json.len();
        images_json.push(serde_json::json!({
            "name": tex.name,
            "bufferView": bv,
            "mimeType": mime
        }));
        let gltf_tex_idx = textures_json.len();
        textures_json.push(serde_json::json!({
            "sampler": 0,
            "source": img_idx
        }));
        tex_idx_to_gltf_tex.insert(ti, gltf_tex_idx);
    }

    // 2. Materials (PBR Metallic-Roughness)
    for mat in &model.materials {
        let alpha = if mat.transparency > 0.01 {
            (1.0 - mat.transparency).clamp(0.0, 1.0)
        } else {
            mat.diffuse.a.clamp(0.0, 1.0)
        };
        let mut pbr = serde_json::json!({
            "baseColorFactor": [
                mat.diffuse.r.clamp(0.0, 1.0),
                mat.diffuse.g.clamp(0.0, 1.0),
                mat.diffuse.b.clamp(0.0, 1.0),
                alpha
            ],
            "metallicFactor": 0.0,
            "roughnessFactor": (1.0 - (mat.shininess / 128.0).clamp(0.0, 1.0)).clamp(0.1, 1.0)
        });

        let mut diffuse_tex = None;
        let mut normal_tex = None;
        for mt in &mat.textures {
            if let Some(&gt) = tex_idx_to_gltf_tex.get(&mt.texture_index) {
                match mt.dest {
                    0 if diffuse_tex.is_none() => diffuse_tex = Some(gt),
                    1 | 3 if normal_tex.is_none() => normal_tex = Some(gt),
                    _ => {}
                }
            }
        }
        if let Some(gt) = diffuse_tex {
            pbr["baseColorTexture"] = serde_json::json!({ "index": gt });
        }

        let mut mat_obj = serde_json::json!({
            "name": mat.name,
            "pbrMetallicRoughness": pbr
        });
        if let Some(nt) = normal_tex {
            mat_obj["normalTexture"] = serde_json::json!({ "index": nt });
        }
        if mat.emissive.r > 0.001 || mat.emissive.g > 0.001 || mat.emissive.b > 0.001 {
            mat_obj["emissiveFactor"] = serde_json::json!([
                mat.emissive.r.clamp(0.0, 1.0),
                mat.emissive.g.clamp(0.0, 1.0),
                mat.emissive.b.clamp(0.0, 1.0)
            ]);
        }
        if alpha < 0.99 {
            mat_obj["alphaMode"] = serde_json::json!("BLEND");
        }
        materials_json.push(mat_obj);
    }

    // 3. Emit complete `ImportedFrame` node hierarchy recursively (preserving ancestor transforms!)
    let mut node_id_to_gltf: HashMap<usize, usize> = HashMap::new();
    let mut path_to_gltf: HashMap<String, usize> = HashMap::new();

    fn emit_gltf_frame(
        frame: &ImportedFrame,
        nodes_json: &mut Vec<serde_json::Value>,
        node_id_to_gltf: &mut HashMap<usize, usize>,
        path_to_gltf: &mut HashMap<String, usize>,
    ) -> usize {
        let my_idx = nodes_json.len();
        node_id_to_gltf.insert(frame.node_id, my_idx);
        path_to_gltf.entry(frame.path.clone()).or_insert(my_idx);

        // Normalize quaternion for glTF 2.0 spec compliance
        let q = normalize_quat(frame.local_rotation);
        let mut node_obj = serde_json::json!({
            "name": frame.name,
        });
        let t = frame.local_position;
        if t.x.abs() > 1e-7 || t.y.abs() > 1e-7 || t.z.abs() > 1e-7 {
            node_obj["translation"] = serde_json::json!([t.x, t.y, t.z]);
        }
        if q.x.abs() > 1e-7 || q.y.abs() > 1e-7 || q.z.abs() > 1e-7 || (q.w - 1.0).abs() > 1e-7 {
            node_obj["rotation"] = serde_json::json!([q.x, q.y, q.z, q.w]);
        }
        let s = frame.local_scale;
        if (s.x - 1.0).abs() > 1e-7 || (s.y - 1.0).abs() > 1e-7 || (s.z - 1.0).abs() > 1e-7 {
            node_obj["scale"] = serde_json::json!([s.x, s.y, s.z]);
        }
        nodes_json.push(node_obj);

        let mut child_indices = Vec::with_capacity(frame.children.len());
        for ch in &frame.children {
            child_indices.push(emit_gltf_frame(
                ch,
                nodes_json,
                node_id_to_gltf,
                path_to_gltf,
            ));
        }
        if !child_indices.is_empty() {
            nodes_json[my_idx]["children"] = serde_json::json!(child_indices);
        }
        my_idx
    }

    let root_gltf_idx = emit_gltf_frame(
        &model.root_frame,
        &mut nodes_json,
        &mut node_id_to_gltf,
        &mut path_to_gltf,
    );

    // 4. Meshes, Skins & Morph Targets bound to their exact `node_id` glTF nodes
    // Track progressive morph channels per `node_id` -> (target glTF node, total targets, channel specs)
    struct GltfMorphChannelSpec {
        name: String,
        keyframe_weights: Vec<f32>,
        target_indices: Vec<usize>,
    }
    let mut node_morph_specs: HashMap<usize, (usize, usize, Vec<GltfMorphChannelSpec>)> =
        HashMap::new();

    for m in &model.meshes {
        if m.vertices.is_empty() {
            continue;
        }
        let vcount = m.vertices.len();
        let mut pos_bytes = Vec::with_capacity(vcount * 12);
        let mut norm_bytes = Vec::with_capacity(vcount * 12);
        let mut col_bytes = if m.has_color {
            Vec::with_capacity(vcount * 16)
        } else {
            Vec::new()
        };
        let active_uvs: Vec<usize> = (0..8).filter(|&ch| m.has_uv[ch]).collect();
        let mut uv_buffers: Vec<Vec<u8>> = active_uvs
            .iter()
            .map(|_| Vec::with_capacity(vcount * 8))
            .collect();

        let has_skin = !m.bones.is_empty();
        let use_u16_joints = m.bones.len() > 256;
        let mut joint_bytes = if has_skin {
            Vec::with_capacity(vcount * if use_u16_joints { 8 } else { 4 })
        } else {
            Vec::new()
        };
        let mut weight_bytes = if has_skin {
            Vec::with_capacity(vcount * 16)
        } else {
            Vec::new()
        };

        let mut min_p = [f32::INFINITY; 3];
        let mut max_p = [f32::NEG_INFINITY; 3];
        for v in &m.vertices {
            let p = [v.position.x, v.position.y, v.position.z];
            for k in 0..3 {
                min_p[k] = min_p[k].min(p[k]);
                max_p[k] = max_p[k].max(p[k]);
                pos_bytes.extend_from_slice(&p[k].to_le_bytes());
            }
            for c in [v.normal.x, v.normal.y, v.normal.z] {
                norm_bytes.extend_from_slice(&c.to_le_bytes());
            }
            if m.has_color {
                for c in [v.color.r, v.color.g, v.color.b, v.color.a] {
                    col_bytes.extend_from_slice(&c.to_le_bytes());
                }
            }
            for (slot, buf) in uv_buffers.iter_mut().enumerate() {
                let uv = v.uvs.get(slot).copied().unwrap_or_default();
                buf.extend_from_slice(&uv.x.to_le_bytes());
                buf.extend_from_slice(&(1.0 - uv.y).to_le_bytes());
            }
            if has_skin {
                let max_joint = m.bones.len().saturating_sub(1).min(u16::MAX as usize) as u16;
                let mut w = v.weights;
                let sum: f32 = w.iter().sum();
                if sum > 1e-6 {
                    for x in &mut w {
                        *x /= sum;
                    }
                } else {
                    w = [1.0, 0.0, 0.0, 0.0];
                }
                for k in 0..4 {
                    let j_idx = v.bone_indices[k].min(max_joint);
                    if use_u16_joints {
                        joint_bytes.extend_from_slice(&j_idx.to_le_bytes());
                    } else {
                        joint_bytes.push(j_idx as u8);
                    }
                    weight_bytes.extend_from_slice(&w[k].to_le_bytes());
                }
            }
        }

        let pos_bv = push_view(&mut bin, &mut buffer_views, &pos_bytes, Some(34962));
        let pos_acc = accessors.len();
        accessors.push(serde_json::json!({
            "bufferView": pos_bv,
            "componentType": 5126,
            "count": vcount,
            "type": "VEC3",
            "min": min_p,
            "max": max_p
        }));

        let norm_bv = push_view(&mut bin, &mut buffer_views, &norm_bytes, Some(34962));
        let norm_acc = accessors.len();
        accessors.push(serde_json::json!({
            "bufferView": norm_bv,
            "componentType": 5126,
            "count": vcount,
            "type": "VEC3"
        }));

        let color_acc = if m.has_color {
            let bv = push_view(&mut bin, &mut buffer_views, &col_bytes, Some(34962));
            let acc = accessors.len();
            accessors.push(serde_json::json!({
                "bufferView": bv,
                "componentType": 5126,
                "count": vcount,
                "type": "VEC4"
            }));
            Some(acc)
        } else {
            None
        };

        let mut uv_accs = Vec::with_capacity(uv_buffers.len());
        for buf in &uv_buffers {
            let bv = push_view(&mut bin, &mut buffer_views, buf, Some(34962));
            let acc = accessors.len();
            accessors.push(serde_json::json!({
                "bufferView": bv,
                "componentType": 5126,
                "count": vcount,
                "type": "VEC2"
            }));
            uv_accs.push(acc);
        }

        // Skin joints & inverseBindMatrices (create stub joint nodes for unresolved bones
        // instead of dropping the entire skin!)
        let mut skin_idx_opt = None;
        let (joints_acc, weights_acc) = if has_skin {
            let mut joints_gltf = Vec::with_capacity(m.bones.len());
            let mut ibm_bytes = Vec::with_capacity(m.bones.len() * 64);
            for (bi, b) in m.bones.iter().enumerate() {
                let target_gltf = b
                    .node_id
                    .and_then(|nid| node_id_to_gltf.get(&nid).copied())
                    .or_else(|| path_to_gltf.get(&b.path).copied());
                let g_node = if let Some(existing) = target_gltf {
                    existing
                } else {
                    // Preserve partial skeletons by attaching an identity stub joint node under root
                    let stub_idx = nodes_json.len();
                    let stub_name = b
                        .path
                        .rsplit('/')
                        .next()
                        .filter(|s| !s.is_empty())
                        .map(|s| s.to_string())
                        .unwrap_or_else(|| format!("missing_bone_{bi}"));
                    nodes_json.push(serde_json::json!({ "name": stub_name }));
                    if let Some(arr) = nodes_json[root_gltf_idx]
                        .get_mut("children")
                        .and_then(|v| v.as_array_mut())
                    {
                        arr.push(serde_json::json!(stub_idx));
                    } else {
                        nodes_json[root_gltf_idx]["children"] = serde_json::json!([stub_idx]);
                    }
                    path_to_gltf.entry(b.path.clone()).or_insert(stub_idx);
                    stub_idx
                };
                joints_gltf.push(g_node);
                // glTF 2.0 MAT4 is column-major; Unity Matrix4x4 is stored row-major
                let col_major = b.matrix.transpose().m;
                for f in col_major {
                    ibm_bytes.extend_from_slice(&f.to_le_bytes());
                }
            }
            if !joints_gltf.is_empty() {
                let j_bv = push_view(&mut bin, &mut buffer_views, &joint_bytes, Some(34962));
                let j_acc = accessors.len();
                accessors.push(serde_json::json!({
                    "bufferView": j_bv,
                    "componentType": if use_u16_joints { 5123 } else { 5121 }, // UNSIGNED_SHORT / UNSIGNED_BYTE
                    "count": vcount,
                    "type": "VEC4"
                }));
                let w_bv = push_view(&mut bin, &mut buffer_views, &weight_bytes, Some(34962));
                let w_acc = accessors.len();
                accessors.push(serde_json::json!({
                    "bufferView": w_bv,
                    "componentType": 5126,
                    "count": vcount,
                    "type": "VEC4"
                }));
                let ibm_bv = push_view(&mut bin, &mut buffer_views, &ibm_bytes, None);
                let ibm_acc = accessors.len();
                accessors.push(serde_json::json!({
                    "bufferView": ibm_bv,
                    "componentType": 5126,
                    "count": joints_gltf.len(),
                    "type": "MAT4"
                }));
                let s_idx = skins_json.len();
                skins_json.push(serde_json::json!({
                    "name": format!("{}_Skin", m.path),
                    "inverseBindMatrices": ibm_acc,
                    "joints": joints_gltf
                }));
                skin_idx_opt = Some(s_idx);
                (Some(j_acc), Some(w_acc))
            } else {
                (None, None)
            }
        } else {
            (None, None)
        };

        // Morph targets (preserve ALL progressive keyframes per channel + their fullWeights!)
        let mut morph_targets_json = Vec::new();
        let mut morph_names = Vec::new();
        let mut mesh_morph_specs = Vec::new();
        for ch in &m.morphs {
            if ch.keyframes.is_empty() {
                continue;
            }
            let mut keyframe_weights = Vec::with_capacity(ch.keyframes.len());
            let mut target_indices = Vec::with_capacity(ch.keyframes.len());
            for (ki, kf) in ch.keyframes.iter().enumerate() {
                let mut dpos = vec![0.0f32; vcount * 3];
                let mut dnorm = if kf.has_normals {
                    vec![0.0f32; vcount * 3]
                } else {
                    Vec::new()
                };
                let mut min_d = [0.0f32; 3];
                let mut max_d = [0.0f32; 3];
                for mv in &kf.vertices {
                    let vi = mv.index as usize;
                    if let Some(bv) = m.vertices.get(vi) {
                        let dp = [
                            mv.position.x - bv.position.x,
                            mv.position.y - bv.position.y,
                            mv.position.z - bv.position.z,
                        ];
                        for k in 0..3 {
                            dpos[vi * 3 + k] = dp[k];
                            min_d[k] = min_d[k].min(dp[k]);
                            max_d[k] = max_d[k].max(dp[k]);
                        }
                        if kf.has_normals {
                            dnorm[vi * 3] = mv.normal.x;
                            dnorm[vi * 3 + 1] = mv.normal.y;
                            dnorm[vi * 3 + 2] = mv.normal.z;
                        }
                    }
                }
                let dpos_bytes: Vec<u8> = dpos.iter().flat_map(|f| f.to_le_bytes()).collect();
                let dp_bv = push_view(&mut bin, &mut buffer_views, &dpos_bytes, Some(34962));
                let dp_acc = accessors.len();
                accessors.push(serde_json::json!({
                    "bufferView": dp_bv,
                    "componentType": 5126,
                    "count": vcount,
                    "type": "VEC3",
                    "min": min_d,
                    "max": max_d
                }));
                let mut target_obj = serde_json::json!({ "POSITION": dp_acc });
                if kf.has_normals && !dnorm.is_empty() {
                    let dn_bytes: Vec<u8> = dnorm.iter().flat_map(|f| f.to_le_bytes()).collect();
                    let dn_bv = push_view(&mut bin, &mut buffer_views, &dn_bytes, Some(34962));
                    let dn_acc = accessors.len();
                    accessors.push(serde_json::json!({
                        "bufferView": dn_bv,
                        "componentType": 5126,
                        "count": vcount,
                        "type": "VEC3"
                    }));
                    target_obj["NORMAL"] = serde_json::json!(dn_acc);
                }
                let t_idx = morph_targets_json.len();
                morph_targets_json.push(target_obj);
                let target_name = if ki == 0 {
                    ch.name.clone()
                } else {
                    format!("{}_{}", ch.name, ki + 1)
                };
                morph_names.push(target_name);
                keyframe_weights.push(kf.weight);
                target_indices.push(t_idx);
            }
            if !target_indices.is_empty() {
                mesh_morph_specs.push(GltfMorphChannelSpec {
                    name: ch.name.clone(),
                    keyframe_weights,
                    target_indices,
                });
            }
        }

        let mut primitives = Vec::new();
        for sm in &m.submeshes {
            if sm.indices.is_empty() {
                continue;
            }
            let mut idx_bytes = Vec::with_capacity(sm.indices.len() * 4);
            for &ix in &sm.indices {
                idx_bytes.extend_from_slice(&ix.to_le_bytes());
            }
            let idx_bv = push_view(&mut bin, &mut buffer_views, &idx_bytes, Some(34963));
            let idx_acc = accessors.len();
            accessors.push(serde_json::json!({
                "bufferView": idx_bv,
                "componentType": 5125,
                "count": sm.indices.len(),
                "type": "SCALAR"
            }));
            let mut attrs = serde_json::json!({
                "POSITION": pos_acc,
                "NORMAL": norm_acc
            });
            if let Some(ca) = color_acc {
                attrs["COLOR_0"] = serde_json::json!(ca);
            }
            for (slot, &ua) in uv_accs.iter().enumerate() {
                attrs[format!("TEXCOORD_{slot}")] = serde_json::json!(ua);
            }
            if let (Some(ja), Some(wa)) = (joints_acc, weights_acc) {
                attrs["JOINTS_0"] = serde_json::json!(ja);
                attrs["WEIGHTS_0"] = serde_json::json!(wa);
            }
            let mut prim = serde_json::json!({
                "attributes": attrs,
                "indices": idx_acc
            });
            if let Some(mat_idx) = sm.material_index {
                if mat_idx < materials_json.len() {
                    prim["material"] = serde_json::json!(mat_idx);
                }
            }
            if !morph_targets_json.is_empty() {
                prim["targets"] = serde_json::json!(morph_targets_json);
            }
            primitives.push(prim);
        }

        if primitives.is_empty() {
            continue;
        }

        let mesh_idx = meshes_json.len();
        let mut mesh_obj = serde_json::json!({
            "name": m.path,
            "primitives": primitives
        });
        let total_morph_targets = morph_targets_json.len();
        if total_morph_targets > 0 {
            mesh_obj["weights"] = serde_json::json!(vec![0.0f32; total_morph_targets]);
            mesh_obj["extras"] = serde_json::json!({ "targetNames": morph_names });
        }
        meshes_json.push(mesh_obj);

        // Attach mesh (and optional skin) directly to the exact `ImportedFrame` glTF node!
        if let Some(&target_node_idx) = node_id_to_gltf.get(&m.node_id) {
            let mesh_gltf_node = if nodes_json[target_node_idx].get("mesh").is_none() {
                nodes_json[target_node_idx]["mesh"] = serde_json::json!(mesh_idx);
                if let Some(si) = skin_idx_opt {
                    nodes_json[target_node_idx]["skin"] = serde_json::json!(si);
                }
                target_node_idx
            } else {
                // Node already owns another mesh (e.g. both MeshRenderer & SkinnedMeshRenderer): spawn child
                let extra_idx = nodes_json.len();
                let mut extra = serde_json::json!({
                    "name": format!("{}_mesh_{mesh_idx}", m.path),
                    "mesh": mesh_idx
                });
                if let Some(si) = skin_idx_opt {
                    extra["skin"] = serde_json::json!(si);
                }
                nodes_json.push(extra);
                if let Some(arr) = nodes_json[target_node_idx]
                    .get_mut("children")
                    .and_then(|v| v.as_array_mut())
                {
                    arr.push(serde_json::json!(extra_idx));
                } else {
                    nodes_json[target_node_idx]["children"] = serde_json::json!([extra_idx]);
                }
                extra_idx
            };
            if total_morph_targets > 0 {
                node_morph_specs.insert(
                    m.node_id,
                    (mesh_gltf_node, total_morph_targets, mesh_morph_specs),
                );
            }
        }
    }

    // 5. Keyframed Animations (translation, rotation quaternion, scale, morph weights)
    for anim in &model.animations {
        let mut samplers = Vec::new();
        let mut channels = Vec::new();

        for tr in &anim.tracks {
            let target_gltf = tr
                .node_id
                .and_then(|nid| node_id_to_gltf.get(&nid).copied())
                .or_else(|| path_to_gltf.get(&tr.path).copied());
            let Some(g_node) = target_gltf else {
                continue;
            };

            if !tr.translations.is_empty() {
                let mut keys = tr.translations.clone();
                keys.sort_by(|a, b| a.time.total_cmp(&b.time));
                let (t_bytes, min_t, max_t) = pack_times(&keys.iter().map(|k| k.time).collect::<Vec<_>>());
                let v_bytes: Vec<u8> = keys
                    .iter()
                    .flat_map(|k| [k.value.x, k.value.y, k.value.z])
                    .flat_map(|f| f.to_le_bytes())
                    .collect();
                let t_bv = push_view(&mut bin, &mut buffer_views, &t_bytes, None);
                let t_acc = accessors.len();
                accessors.push(serde_json::json!({
                    "bufferView": t_bv, "componentType": 5126, "count": keys.len(),
                    "type": "SCALAR", "min": [min_t], "max": [max_t]
                }));
                let v_bv = push_view(&mut bin, &mut buffer_views, &v_bytes, None);
                let v_acc = accessors.len();
                accessors.push(serde_json::json!({
                    "bufferView": v_bv, "componentType": 5126, "count": keys.len(), "type": "VEC3"
                }));
                let s_idx = samplers.len();
                samplers.push(serde_json::json!({ "input": t_acc, "interpolation": "LINEAR", "output": v_acc }));
                channels.push(serde_json::json!({ "sampler": s_idx, "target": { "node": g_node, "path": "translation" } }));
            }

            if !tr.rotations.is_empty() {
                let mut keys = tr.rotations.clone();
                keys.sort_by(|a, b| a.time.total_cmp(&b.time));
                let (t_bytes, min_t, max_t) = pack_times(&keys.iter().map(|k| k.time).collect::<Vec<_>>());
                let v_bytes: Vec<u8> = keys
                    .iter()
                    .flat_map(|k| {
                        let q = euler_xyz_degrees_to_quat(k.value);
                        [q.x, q.y, q.z, q.w]
                    })
                    .flat_map(|f| f.to_le_bytes())
                    .collect();
                let t_bv = push_view(&mut bin, &mut buffer_views, &t_bytes, None);
                let t_acc = accessors.len();
                accessors.push(serde_json::json!({
                    "bufferView": t_bv, "componentType": 5126, "count": keys.len(),
                    "type": "SCALAR", "min": [min_t], "max": [max_t]
                }));
                let v_bv = push_view(&mut bin, &mut buffer_views, &v_bytes, None);
                let v_acc = accessors.len();
                accessors.push(serde_json::json!({
                    "bufferView": v_bv, "componentType": 5126, "count": keys.len(), "type": "VEC4"
                }));
                let s_idx = samplers.len();
                samplers.push(serde_json::json!({ "input": t_acc, "interpolation": "LINEAR", "output": v_acc }));
                channels.push(serde_json::json!({ "sampler": s_idx, "target": { "node": g_node, "path": "rotation" } }));
            }

            if !tr.scalings.is_empty() {
                let mut keys = tr.scalings.clone();
                keys.sort_by(|a, b| a.time.total_cmp(&b.time));
                let (t_bytes, min_t, max_t) = pack_times(&keys.iter().map(|k| k.time).collect::<Vec<_>>());
                let v_bytes: Vec<u8> = keys
                    .iter()
                    .flat_map(|k| [k.value.x, k.value.y, k.value.z])
                    .flat_map(|f| f.to_le_bytes())
                    .collect();
                let t_bv = push_view(&mut bin, &mut buffer_views, &t_bytes, None);
                let t_acc = accessors.len();
                accessors.push(serde_json::json!({
                    "bufferView": t_bv, "componentType": 5126, "count": keys.len(),
                    "type": "SCALAR", "min": [min_t], "max": [max_t]
                }));
                let v_bv = push_view(&mut bin, &mut buffer_views, &v_bytes, None);
                let v_acc = accessors.len();
                accessors.push(serde_json::json!({
                    "bufferView": v_bv, "componentType": 5126, "count": keys.len(), "type": "VEC3"
                }));
                let s_idx = samplers.len();
                samplers.push(serde_json::json!({ "input": t_acc, "interpolation": "LINEAR", "output": v_acc }));
                channels.push(serde_json::json!({ "sampler": s_idx, "target": { "node": g_node, "path": "scale" } }));
            }

            if !tr.blend_shapes.is_empty() {
                if let Some((morph_g_node, total_targets, specs)) =
                    tr.node_id.and_then(|nid| node_morph_specs.get(&nid))
                {
                    let mut all_times: Vec<f32> = tr
                        .blend_shapes
                        .values()
                        .flat_map(|ks| ks.iter().map(|k| k.time))
                        .collect();
                    all_times.sort_by(|a, b| a.total_cmp(b));
                    all_times.dedup_by(|a, b| (*a - *b).abs() < 1e-5);
                    // Insert exact crossing timestamps whenever a progressive morph channel's
                    // source curve crosses an intermediate fullWeight threshold so glTF LINEAR
                    // interpolation hits every intermediate target accurately!
                    let mut extra_times = Vec::new();
                    for spec in specs {
                        if spec.keyframe_weights.len() <= 1 {
                            continue;
                        }
                        let Some(ks) = tr.blend_shapes.get(&spec.name) else {
                            continue;
                        };
                        for win in all_times.windows(2) {
                            let (t0, t1) = (win[0], win[1]);
                            let dt = t1 - t0;
                            if dt.abs() < 1e-6 {
                                continue;
                            }
                            let w0 = sample_f32_track(ks, t0);
                            let w1 = sample_f32_track(ks, t1);
                            let dw = w1 - w0;
                            if dw.abs() < 1e-6 {
                                continue;
                            }
                            for &th in &spec.keyframe_weights {
                                if (w0 < th && w1 > th) || (w0 > th && w1 < th) {
                                    let frac = (th - w0) / dw;
                                    extra_times.push(t0 + frac * dt);
                                }
                            }
                        }
                    }
                    if !extra_times.is_empty() {
                        all_times.extend(extra_times);
                        all_times.sort_by(|a, b| a.total_cmp(b));
                        all_times.dedup_by(|a, b| (*a - *b).abs() < 1e-5);
                    }
                    if !all_times.is_empty() && *total_targets > 0 {
                        let (t_bytes, min_t, max_t) = pack_times(&all_times);
                        let mut w_vals = Vec::with_capacity(all_times.len() * (*total_targets));
                        for &t in &all_times {
                            let mut row = vec![0.0f32; *total_targets];
                            for spec in specs {
                                let Some(ks) = tr.blend_shapes.get(&spec.name) else {
                                    continue;
                                };
                                let raw_w = sample_f32_track(ks, t);
                                evaluate_progressive_morph_weights(
                                    raw_w,
                                    &spec.keyframe_weights,
                                    &spec.target_indices,
                                    &mut row,
                                );
                            }
                            w_vals.extend_from_slice(&row);
                        }
                        let w_bytes: Vec<u8> = w_vals.iter().flat_map(|f| f.to_le_bytes()).collect();
                        let t_bv = push_view(&mut bin, &mut buffer_views, &t_bytes, None);
                        let t_acc = accessors.len();
                        accessors.push(serde_json::json!({
                            "bufferView": t_bv, "componentType": 5126, "count": all_times.len(),
                            "type": "SCALAR", "min": [min_t], "max": [max_t]
                        }));
                        let w_bv = push_view(&mut bin, &mut buffer_views, &w_bytes, None);
                        let w_acc = accessors.len();
                        accessors.push(serde_json::json!({
                            "bufferView": w_bv, "componentType": 5126, "count": w_vals.len(),
                            "type": "SCALAR"
                        }));
                        let s_idx = samplers.len();
                        samplers.push(serde_json::json!({ "input": t_acc, "interpolation": "LINEAR", "output": w_acc }));
                        channels.push(serde_json::json!({ "sampler": s_idx, "target": { "node": *morph_g_node, "path": "weights" } }));
                    }
                }
            }
        }

        if !channels.is_empty() {
            animations_json.push(serde_json::json!({
                "name": anim.name,
                "samplers": samplers,
                "channels": channels
            }));
        }
    }

    while bin.len() % 4 != 0 {
        bin.push(0);
    }

    let mut gltf = serde_json::json!({
        "asset": { "version": "2.0", "generator": "AssetStudioRust" },
        "scene": 0,
        "scenes": [{ "name": model.root_frame.name, "nodes": [root_gltf_idx] }],
        "nodes": nodes_json
    });
    if !meshes_json.is_empty() {
        gltf["meshes"] = serde_json::json!(meshes_json);
    }
    if !bin.is_empty() {
        gltf["buffers"] = serde_json::json!([{ "byteLength": bin.len() }]);
        if !buffer_views.is_empty() {
            gltf["bufferViews"] = serde_json::json!(buffer_views);
        }
        if !accessors.is_empty() {
            gltf["accessors"] = serde_json::json!(accessors);
        }
    }
    if !materials_json.is_empty() {
        gltf["materials"] = serde_json::json!(materials_json);
    }
    if !textures_json.is_empty() {
        gltf["samplers"] = serde_json::json!([{
            "magFilter": 9729,
            "minFilter": 9987,
            "wrapS": 10497,
            "wrapT": 10497
        }]);
        gltf["textures"] = serde_json::json!(textures_json);
        gltf["images"] = serde_json::json!(images_json);
    }
    if !skins_json.is_empty() {
        gltf["skins"] = serde_json::json!(skins_json);
    }
    if !animations_json.is_empty() {
        gltf["animations"] = serde_json::json!(animations_json);
    }

    let mut json_bytes = serde_json::to_vec(&gltf)?;
    while json_bytes.len() % 4 != 0 {
        json_bytes.push(b' ');
    }

    let bin_chunk_len = if bin.is_empty() { 0 } else { 8 + bin.len() };
    let total_len = 12 + 8 + json_bytes.len() + bin_chunk_len;
    let mut glb = Vec::with_capacity(total_len);
    glb.extend_from_slice(b"glTF");
    glb.extend_from_slice(&2u32.to_le_bytes());
    glb.extend_from_slice(&(total_len as u32).to_le_bytes());
    glb.extend_from_slice(&(json_bytes.len() as u32).to_le_bytes());
    glb.extend_from_slice(b"JSON");
    glb.extend_from_slice(&json_bytes);
    if !bin.is_empty() {
        glb.extend_from_slice(&(bin.len() as u32).to_le_bytes());
        glb.extend_from_slice(b"BIN\0");
        glb.extend_from_slice(&bin);
    }
    if overwrite_existing {
        write_contained_file(root_dir, output_path, &glb, sink)?;
    } else if !write_contained_file_exclusive(root_dir, output_path, &glb, sink)? {
        return Err(AssetStudioError::Io(std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            format!("Refusing to overwrite existing GLB file: {}", output_path.display()),
        )));
    }
    Ok(())
}

fn evaluate_progressive_morph_weights(
    raw_w: f32,
    keyframe_weights: &[f32],
    target_indices: &[usize],
    out_row: &mut [f32],
) {
    if keyframe_weights.is_empty() || keyframe_weights.len() != target_indices.len() {
        return;
    }
    if keyframe_weights.len() == 1 {
        let fw = keyframe_weights[0];
        let denom = if fw.abs() > 1e-6 { fw } else { 100.0 };
        out_row[target_indices[0]] = raw_w / denom;
        return;
    }
    let w0 = keyframe_weights[0];
    if raw_w <= w0 {
        let denom = if w0.abs() > 1e-6 { w0 } else { 100.0 };
        out_row[target_indices[0]] = (raw_w / denom).max(0.0);
        return;
    }
    for i in 1..keyframe_weights.len() {
        let prev_w = keyframe_weights[i - 1];
        let curr_w = keyframe_weights[i];
        if raw_w <= curr_w {
            let span = curr_w - prev_w;
            let frac = if span.abs() > 1e-6 {
                ((raw_w - prev_w) / span).clamp(0.0, 1.0)
            } else {
                1.0
            };
            out_row[target_indices[i - 1]] = 1.0 - frac;
            out_row[target_indices[i]] = frac;
            return;
        }
    }
    let last_i = keyframe_weights.len() - 1;
    let last_w = keyframe_weights[last_i];
    out_row[target_indices[last_i]] = if last_w.abs() > 1e-6 {
        raw_w / last_w
    } else {
        1.0
    };
}

fn normalize_quat(q: Quaternion) -> Quaternion {
    let len = (q.x * q.x + q.y * q.y + q.z * q.z + q.w * q.w).sqrt();
    if len > 1e-8 {
        Quaternion::new(q.x / len, q.y / len, q.z / len, q.w / len)
    } else {
        Quaternion::IDENTITY
    }
}

fn euler_xyz_degrees_to_quat(euler_deg: Vector3) -> Quaternion {
    let d2r = std::f64::consts::PI / 180.0;
    let hx = (euler_deg.x as f64) * d2r * 0.5;
    let hy = (euler_deg.y as f64) * d2r * 0.5;
    let hz = (euler_deg.z as f64) * d2r * 0.5;
    let (sx, cx) = hx.sin_cos();
    let (sy, cy) = hy.sin_cos();
    let (sz, cz) = hz.sin_cos();
    // Matches `R = Rz * Ry * Rx` from `Quaternion::to_euler_xyz_degrees`
    let qx = sx * cy * cz - cx * sy * sz;
    let qy = cx * sy * cz + sx * cy * sz;
    let qz = cx * cy * sz - sx * sy * cz;
    let qw = cx * cy * cz + sx * sy * sz;
    normalize_quat(Quaternion::new(qx as f32, qy as f32, qz as f32, qw as f32))
}

fn pack_times(times: &[f32]) -> (Vec<u8>, f32, f32) {
    let mut min_t = f32::INFINITY;
    let mut max_t = f32::NEG_INFINITY;
    let mut bytes = Vec::with_capacity(times.len() * 4);
    for &t in times {
        min_t = min_t.min(t);
        max_t = max_t.max(t);
        bytes.extend_from_slice(&t.to_le_bytes());
    }
    if !min_t.is_finite() {
        min_t = 0.0;
        max_t = 0.0;
    }
    (bytes, min_t, max_t)
}

fn sample_f32_track(keys: &[crate::model::AnimKeyF32], time: f32) -> f32 {
    if keys.is_empty() {
        return 0.0;
    }
    if time <= keys[0].time {
        return keys[0].value;
    }
    for w in keys.windows(2) {
        if time >= w[0].time && time <= w[1].time {
            let dt = w[1].time - w[0].time;
            if dt.abs() < 1e-6 {
                return w[1].value;
            }
            let frac = (time - w[0].time) / dt;
            return w[0].value + (w[1].value - w[0].value) * frac;
        }
    }
    keys.last().map(|k| k.value).unwrap_or(0.0)
}

// ============================================================================
// FBX 7.4 / 7.5 AST + Binary & ASCII Serializers
// ============================================================================

#[allow(dead_code)]
#[derive(Debug, Clone)]
enum FbxProp {
    Bool(bool),
    I16(i16),
    I32(i32),
    I64(i64),
    F32(f32),
    F64(f64),
    Str(String),
    Raw(Vec<u8>),
    ArrI32(Vec<i32>),
    ArrI64(Vec<i64>),
    ArrF64(Vec<f64>),
}

#[derive(Debug, Clone)]
struct FbxNode {
    name: String,
    props: Vec<FbxProp>,
    children: Vec<FbxNode>,
}

impl FbxNode {
    fn new(name: impl Into<String>, props: Vec<FbxProp>) -> Self {
        Self {
            name: name.into(),
            props,
            children: Vec::new(),
        }
    }

    fn with_children(name: impl Into<String>, props: Vec<FbxProp>, children: Vec<FbxNode>) -> Self {
        Self {
            name: name.into(),
            props,
            children,
        }
    }

    fn push(&mut self, child: FbxNode) {
        self.children.push(child);
    }
}

fn p_prop(name: &str, ty1: &str, ty2: &str, flags: &str, vals: Vec<FbxProp>) -> FbxNode {
    let mut props = vec![
        FbxProp::Str(name.into()),
        FbxProp::Str(ty1.into()),
        FbxProp::Str(ty2.into()),
        FbxProp::Str(flags.into()),
    ];
    props.extend(vals);
    FbxNode::new("P", props)
}

struct IdGen(i64);
impl IdGen {
    fn next(&mut self) -> i64 {
        self.0 += 1;
        self.0
    }
}

fn add_conn_oo(connections: &mut FbxNode, child: i64, parent: i64) {
    connections.push(FbxNode::new(
        "C",
        vec![
            FbxProp::Str("OO".into()),
            FbxProp::I64(child),
            FbxProp::I64(parent),
        ],
    ));
}

fn add_conn_op(connections: &mut FbxNode, child: i64, parent: i64, prop: &str) {
    connections.push(FbxNode::new(
        "C",
        vec![
            FbxProp::Str("OP".into()),
            FbxProp::I64(child),
            FbxProp::I64(parent),
            FbxProp::Str(prop.into()),
        ],
    ));
}

fn compute_kept_node_ids(
    frame: &ImportedFrame,
    required_ids: &HashSet<usize>,
    kept: &mut HashSet<usize>,
) -> bool {
    let mut any = required_ids.contains(&frame.node_id);
    for ch in &frame.children {
        if compute_kept_node_ids(ch, required_ids, kept) {
            any = true;
        }
    }
    if any {
        kept.insert(frame.node_id);
    }
    any
}

fn local_trs_matrix(frame: &ImportedFrame) -> Matrix4x4 {
    let q = normalize_quat(frame.local_rotation);
    let (x, y, z, w) = (q.x, q.y, q.z, q.w);
    let r00 = 1.0 - 2.0 * (y * y + z * z);
    let r01 = 2.0 * (x * y - z * w);
    let r02 = 2.0 * (x * z + y * w);
    let r10 = 2.0 * (x * y + z * w);
    let r11 = 1.0 - 2.0 * (x * x + z * z);
    let r12 = 2.0 * (y * z - x * w);
    let r20 = 2.0 * (x * z - y * w);
    let r21 = 2.0 * (y * z + x * w);
    let r22 = 1.0 - 2.0 * (x * x + y * y);
    let sx = frame.local_scale.x;
    let sy = frame.local_scale.y;
    let sz = frame.local_scale.z;
    let t = frame.local_position;
    Matrix4x4::from_slice([
        r00 * sx, r01 * sy, r02 * sz, t.x,
        r10 * sx, r11 * sy, r12 * sz, t.y,
        r20 * sx, r21 * sy, r22 * sz, t.z,
        0.0,      0.0,      0.0,      1.0,
    ])
}

fn compute_global_matrices(
    frame: &ImportedFrame,
    parent: Matrix4x4,
    out: &mut HashMap<usize, Matrix4x4>,
) {
    let global = parent.mul(local_trs_matrix(frame));
    out.insert(frame.node_id, global);
    for ch in &frame.children {
        compute_global_matrices(ch, global, out);
    }
}

fn build_fbx_document(
    model: &ImportedModel,
    settings: &FbxSettings,
    fbx_version: u32,
    resolved_tex_names: &[String],
) -> Vec<FbxNode> {
    let mut ids = IdGen(1_000_000);
    let mut objects = FbxNode::new("Objects", vec![]);
    let mut connections = FbxNode::new("Connections", vec![]);
    let mut global_mats: HashMap<usize, Matrix4x4> = HashMap::new();
    compute_global_matrices(&model.root_frame, Matrix4x4::IDENTITY, &mut global_mats);

    // Identify mesh & bone nodes strictly by unique `node_id` (plus fallback path set)
    let mesh_node_ids: HashSet<usize> = model.meshes.iter().map(|m| m.node_id).collect();
    let mut bone_node_ids: HashSet<usize> = HashSet::new();
    let mut bone_paths_fallback: HashSet<&str> = HashSet::new();
    for m in &model.meshes {
        for b in &m.bones {
            if let Some(nid) = b.node_id {
                bone_node_ids.insert(nid);
            } else {
                bone_paths_fallback.insert(b.path.as_str());
            }
        }
    }

    // Determine which nodes to keep when `export_all_nodes == false`
    let kept_nodes: Option<HashSet<usize>> = if settings.export_all_nodes {
        None
    } else {
        let mut required: HashSet<usize> = HashSet::new();
        required.insert(model.root_frame.node_id);
        required.extend(mesh_node_ids.iter().copied());
        required.extend(bone_node_ids.iter().copied());
        if settings.export_animations {
            for anim in &model.animations {
                for tr in &anim.tracks {
                    if let Some(nid) = tr.node_id {
                        required.insert(nid);
                    }
                }
            }
        }
        let mut kept = HashSet::new();
        compute_kept_node_ids(&model.root_frame, &required, &mut kept);
        kept.insert(model.root_frame.node_id);
        Some(kept)
    };

    // 1. Export Hierarchy Models keyed by unique `frame.node_id`!
    let mut frame_ids_by_node: HashMap<usize, i64> = HashMap::new();
    let mut frame_ids_by_path_fallback: HashMap<String, i64> = HashMap::new();
    let mut count_models = 0i32;

    #[allow(clippy::too_many_arguments)]
    fn emit_frame(
        frame: &ImportedFrame,
        parent_id: i64,
        ids: &mut IdGen,
        objects: &mut FbxNode,
        connections: &mut FbxNode,
        frame_ids_by_node: &mut HashMap<usize, i64>,
        frame_ids_by_path_fallback: &mut HashMap<String, i64>,
        mesh_node_ids: &HashSet<usize>,
        bone_node_ids: &HashSet<usize>,
        bone_paths_fallback: &HashSet<&str>,
        kept_nodes: Option<&HashSet<usize>>,
        settings: &FbxSettings,
        count_models: &mut i32,
    ) {
        if let Some(kept) = kept_nodes {
            if !kept.contains(&frame.node_id) {
                return;
            }
        }

        let model_id = ids.next();
        *count_models += 1;
        frame_ids_by_node.insert(frame.node_id, model_id);
        frame_ids_by_path_fallback
            .entry(frame.path.clone())
            .or_insert(model_id);

        let is_mesh = mesh_node_ids.contains(&frame.node_id);
        let is_bone = settings.cast_to_bone
            || bone_node_ids.contains(&frame.node_id)
            || bone_paths_fallback.contains(frame.path.as_str());
        let subtype = if is_mesh {
            "Mesh"
        } else if is_bone {
            "LimbNode"
        } else {
            "Null"
        };

        let euler = frame.local_rotation.to_euler_xyz_degrees();
        let props70 = FbxNode::with_children(
            "Properties70",
            vec![],
            vec![
                p_prop(
                    "Lcl Translation",
                    "Lcl Translation",
                    "",
                    "A",
                    vec![
                        FbxProp::F64(frame.local_position.x as f64),
                        FbxProp::F64(frame.local_position.y as f64),
                        FbxProp::F64(frame.local_position.z as f64),
                    ],
                ),
                p_prop(
                    "Lcl Rotation",
                    "Lcl Rotation",
                    "",
                    "A",
                    vec![
                        FbxProp::F64(euler.x as f64),
                        FbxProp::F64(euler.y as f64),
                        FbxProp::F64(euler.z as f64),
                    ],
                ),
                p_prop(
                    "Lcl Scaling",
                    "Lcl Scaling",
                    "",
                    "A",
                    vec![
                        FbxProp::F64(frame.local_scale.x as f64),
                        FbxProp::F64(frame.local_scale.y as f64),
                        FbxProp::F64(frame.local_scale.z as f64),
                    ],
                ),
            ],
        );

        let model_node = FbxNode::with_children(
            "Model",
            vec![
                FbxProp::I64(model_id),
                FbxProp::Str(format!("{}\x00\x01Model", frame.name)),
                FbxProp::Str(subtype.into()),
            ],
            vec![
                FbxNode::new("Version", vec![FbxProp::I32(232)]),
                props70,
                FbxNode::new("Shading", vec![FbxProp::Bool(true)]),
                FbxNode::new("Culling", vec![FbxProp::Str("CullingOff".into())]),
            ],
        );
        objects.push(model_node);
        add_conn_oo(connections, model_id, parent_id);

        if is_bone && !is_mesh {
            let attr_id = ids.next();
            let attr_node = FbxNode::with_children(
                "NodeAttribute",
                vec![
                    FbxProp::I64(attr_id),
                    FbxProp::Str(format!("{}\x00\x01NodeAttribute", frame.name)),
                    FbxProp::Str("LimbNode".into()),
                ],
                vec![
                    FbxNode::with_children(
                        "Properties70",
                        vec![],
                        vec![p_prop(
                            "Size",
                            "double",
                            "Number",
                            "",
                            vec![FbxProp::F64(settings.bone_size as f64)],
                        )],
                    ),
                    FbxNode::new("TypeFlags", vec![FbxProp::Str("Skeleton".into())]),
                ],
            );
            objects.push(attr_node);
            add_conn_oo(connections, attr_id, model_id);
        }

        for ch in &frame.children {
            emit_frame(
                ch,
                model_id,
                ids,
                objects,
                connections,
                frame_ids_by_node,
                frame_ids_by_path_fallback,
                mesh_node_ids,
                bone_node_ids,
                bone_paths_fallback,
                kept_nodes,
                settings,
                count_models,
            );
        }
    }

    emit_frame(
        &model.root_frame,
        0,
        &mut ids,
        &mut objects,
        &mut connections,
        &mut frame_ids_by_node,
        &mut frame_ids_by_path_fallback,
        &mesh_node_ids,
        &bone_node_ids,
        &bone_paths_fallback,
        kept_nodes.as_ref(),
        settings,
        &mut count_models,
    );

    // 2. Materials & Textures indexed strictly by unique index (no name collision!)
    let mut texture_ids: Vec<i64> = Vec::with_capacity(model.textures.len());
    for (ti, tex) in model.textures.iter().enumerate() {
        let vid_id = ids.next();
        let tex_id = ids.next();
        texture_ids.push(tex_id);
        let safe_name = resolved_tex_names
            .get(ti)
            .cloned()
            .unwrap_or_else(|| sanitize_filename_component(&tex.name));

        objects.push(FbxNode::with_children(
            "Video",
            vec![
                FbxProp::I64(vid_id),
                FbxProp::Str(format!("{safe_name}\x00\x01Video")),
                FbxProp::Str("Clip".into()),
            ],
            vec![
                FbxNode::new("Type", vec![FbxProp::Str("Clip".into())]),
                FbxNode::new("Filename", vec![FbxProp::Str(safe_name.clone())]),
                FbxNode::new("RelativeFilename", vec![FbxProp::Str(safe_name.clone())]),
            ],
        ));

        objects.push(FbxNode::with_children(
            "Texture",
            vec![
                FbxProp::I64(tex_id),
                FbxProp::Str(format!("{safe_name}\x00\x01Texture")),
                FbxProp::Str("".into()),
            ],
            vec![
                FbxNode::new("Type", vec![FbxProp::Str("TextureVideoClip".into())]),
                FbxNode::new("Version", vec![FbxProp::I32(202)]),
                FbxNode::new(
                    "TextureName",
                    vec![FbxProp::Str(format!("{safe_name}\x00\x01Texture"))],
                ),
                FbxNode::new("FileName", vec![FbxProp::Str(safe_name.clone())]),
                FbxNode::new("RelativeFilename", vec![FbxProp::Str(safe_name)]),
            ],
        ));
        add_conn_oo(&mut connections, vid_id, tex_id);
    }

    let mut material_ids: Vec<i64> = Vec::with_capacity(model.materials.len());
    for mat in &model.materials {
        let mat_id = ids.next();
        material_ids.push(mat_id);
        objects.push(build_material_node(mat_id, mat));
        for mt in &mat.textures {
            if let Some(&tid) = texture_ids.get(mt.texture_index) {
                let prop_name = match mt.dest {
                    0 => "DiffuseColor",
                    1 => "NormalMap",
                    2 => "SpecularColor",
                    3 => "Bump",
                    _ => "DiffuseColor",
                };
                add_conn_op(&mut connections, tid, mat_id, prop_name);
            }
        }
    }

    // 3. Geometries, Skins & BlendShapes keyed strictly by unique `mesh.node_id`!
    let mut count_geoms = 0i32;
    let mut bind_pose_entries: Vec<(i64, [f64; 16])> = Vec::new();
    let mut blendshape_channel_ids: HashMap<(usize, String), i64> = HashMap::new();
    let mut blendshape_channel_by_path: HashMap<(String, String), i64> = HashMap::new();

    for mesh in &model.meshes {
        let Some(&model_id) = frame_ids_by_node
            .get(&mesh.node_id)
            .or_else(|| frame_ids_by_path_fallback.get(&mesh.path))
        else {
            continue;
        };
        let geom_id = ids.next();
        count_geoms += 1;
        objects.push(build_geometry_node(geom_id, mesh, settings));
        add_conn_oo(&mut connections, geom_id, model_id);

        // Attach each submesh's material by unique `material_index` (avoiding name collisions)
        for sm in &mesh.submeshes {
            if let Some(mat_idx) = sm.material_index {
                if let Some(&mid) = material_ids.get(mat_idx) {
                    add_conn_oo(&mut connections, mid, model_id);
                }
            }
        }

        // Skin clusters (FBX row-vector convention: Transform = mesh_global^T,
        // TransformLink = (mesh_global * bone_bind_pose^-1)^T, matching AssetStudioFBXNative)
        if settings.export_skins && !mesh.bones.is_empty() {
            let skin_id = ids.next();
            objects.push(FbxNode::with_children(
                "Deformer",
                vec![
                    FbxProp::I64(skin_id),
                    FbxProp::Str(format!("{}_Skin\x00\x01Deformer", mesh.path)),
                    FbxProp::Str("Skin".into()),
                ],
                vec![
                    FbxNode::new("Version", vec![FbxProp::I32(101)]),
                    FbxNode::new("Link_DeformAcuracy", vec![FbxProp::F64(50.0)]),
                ],
            ));
            add_conn_oo(&mut connections, skin_id, geom_id);

            let mesh_global = global_mats
                .get(&mesh.node_id)
                .copied()
                .unwrap_or(Matrix4x4::IDENTITY);
            let mesh_fbx_arr: [f64; 16] = mesh_global.transpose().m.map(|x| x as f64);
            bind_pose_entries.push((model_id, mesh_fbx_arr));

            for (bone_idx, bone) in mesh.bones.iter().enumerate() {
                let bone_model_id = bone
                    .node_id
                    .and_then(|nid| frame_ids_by_node.get(&nid).copied())
                    .or_else(|| frame_ids_by_path_fallback.get(&bone.path).copied());
                let Some(bone_model_id) = bone_model_id else {
                    continue;
                };
                let mut indices = Vec::new();
                let mut weights = Vec::new();
                for (vi, v) in mesh.vertices.iter().enumerate() {
                    for k in 0..4 {
                        if v.bone_indices[k] as usize == bone_idx && v.weights[k] > 0.0 {
                            indices.push(vi as i32);
                            weights.push(v.weights[k] as f64);
                        }
                    }
                }
                let cluster_id = ids.next();
                let bone_inv = bone.matrix.inverse().unwrap_or(Matrix4x4::IDENTITY);
                let link_global = mesh_global.mul(bone_inv);
                let link_fbx_arr: [f64; 16] = link_global.transpose().m.map(|x| x as f64);
                bind_pose_entries.push((bone_model_id, link_fbx_arr));

                let mut c_children = vec![
                    FbxNode::new("Version", vec![FbxProp::I32(100)]),
                    FbxNode::new("Transform", vec![FbxProp::ArrF64(mesh_fbx_arr.to_vec())]),
                    FbxNode::new(
                        "TransformLink",
                        vec![FbxProp::ArrF64(link_fbx_arr.to_vec())],
                    ),
                ];
                if !indices.is_empty() {
                    c_children.push(FbxNode::new("Indexes", vec![FbxProp::ArrI32(indices)]));
                    c_children.push(FbxNode::new("Weights", vec![FbxProp::ArrF64(weights)]));
                }
                objects.push(FbxNode::with_children(
                    "Deformer",
                    vec![
                        FbxProp::I64(cluster_id),
                        FbxProp::Str(format!("{}_Cluster\x00\x01SubDeformer", bone.path)),
                        FbxProp::Str("Cluster".into()),
                    ],
                    c_children,
                ));
                add_conn_oo(&mut connections, cluster_id, skin_id);
                add_conn_oo(&mut connections, bone_model_id, cluster_id);
            }
        }

        // BlendShapes
        if settings.export_blend_shape && !mesh.morphs.is_empty() {
            let bs_id = ids.next();
            objects.push(FbxNode::with_children(
                "Deformer",
                vec![
                    FbxProp::I64(bs_id),
                    FbxProp::Str(format!("{}_BlendShape\x00\x01Deformer", mesh.path)),
                    FbxProp::Str("BlendShape".into()),
                ],
                vec![FbxNode::new("Version", vec![FbxProp::I32(100)])],
            ));
            add_conn_oo(&mut connections, bs_id, geom_id);

            for ch in &mesh.morphs {
                let ch_id = ids.next();
                blendshape_channel_ids.insert((mesh.node_id, ch.name.clone()), ch_id);
                blendshape_channel_by_path
                    .entry((mesh.path.clone(), ch.name.clone()))
                    .or_insert(ch_id);
                let full_weights: Vec<f64> = ch.keyframes.iter().map(|k| k.weight as f64).collect();
                objects.push(FbxNode::with_children(
                    "Deformer",
                    vec![
                        FbxProp::I64(ch_id),
                        FbxProp::Str(format!("{}\x00\x01SubDeformer", ch.name)),
                        FbxProp::Str("BlendShapeChannel".into()),
                    ],
                    vec![
                        FbxNode::new("Version", vec![FbxProp::I32(100)]),
                        FbxNode::new("DeformPercent", vec![FbxProp::F64(0.0)]),
                        FbxNode::new("FullWeights", vec![FbxProp::ArrF64(full_weights)]),
                    ],
                ));
                add_conn_oo(&mut connections, ch_id, bs_id);

                for (ki, kf) in ch.keyframes.iter().enumerate() {
                    let shape_id = ids.next();
                    let sname = if ki == 0 {
                        ch.name.clone()
                    } else {
                        format!("{}_{}", ch.name, ki + 1)
                    };
                    let mut s_indices = Vec::with_capacity(kf.vertices.len());
                    let mut s_verts = Vec::with_capacity(kf.vertices.len() * 3);
                    for mv in &kf.vertices {
                        if let Some(bv) = mesh.vertices.get(mv.index as usize) {
                            s_indices.push(mv.index as i32);
                            s_verts.push((mv.position.x - bv.position.x) as f64);
                            s_verts.push((mv.position.y - bv.position.y) as f64);
                            s_verts.push((mv.position.z - bv.position.z) as f64);
                        }
                    }
                    objects.push(FbxNode::with_children(
                        "Geometry",
                        vec![
                            FbxProp::I64(shape_id),
                            FbxProp::Str(format!("{sname}\x00\x01Geometry")),
                            FbxProp::Str("Shape".into()),
                        ],
                        vec![
                            FbxNode::new("Version", vec![FbxProp::I32(100)]),
                            FbxNode::new("Indexes", vec![FbxProp::ArrI32(s_indices)]),
                            FbxNode::new("Vertices", vec![FbxProp::ArrF64(s_verts)]),
                        ],
                    ));
                    add_conn_oo(&mut connections, shape_id, ch_id);
                }
            }
        }
    }

    // BindPose
    if !bind_pose_entries.is_empty() {
        let pose_id = ids.next();
        let mut seen = HashSet::new();
        let mut p_children = vec![
            FbxNode::new("Type", vec![FbxProp::Str("BindPose".into())]),
            FbxNode::new("Version", vec![FbxProp::I32(100)]),
        ];
        let mut pose_nodes = Vec::new();
        for (mid, mat) in bind_pose_entries {
            if seen.insert(mid) {
                pose_nodes.push(FbxNode::with_children(
                    "PoseNode",
                    vec![],
                    vec![
                        FbxNode::new("Node", vec![FbxProp::I64(mid)]),
                        FbxNode::new("Matrix", vec![FbxProp::ArrF64(mat.to_vec())]),
                    ],
                ));
            }
        }
        p_children.push(FbxNode::new(
            "NbPoseNodes",
            vec![FbxProp::I32(pose_nodes.len() as i32)],
        ));
        p_children.extend(pose_nodes);
        objects.push(FbxNode::with_children(
            "Pose",
            vec![
                FbxProp::I64(pose_id),
                FbxProp::Str("BindPose\x00\x01Pose".into()),
                FbxProp::Str("BindPose".into()),
            ],
            p_children,
        ));
    }

    // 4. Animations
    if settings.export_animations {
        for anim in &model.animations {
            emit_animation(
                anim,
                &mut ids,
                &mut objects,
                &mut connections,
                &frame_ids_by_node,
                &frame_ids_by_path_fallback,
                &blendshape_channel_ids,
                &blendshape_channel_by_path,
                settings,
            );
        }
    }

    let unit_scale = if settings.scale_factor > 0.0 {
        settings.scale_factor as f64
    } else {
        1.0
    };

    let header_ext = FbxNode::with_children(
        "FBXHeaderExtension",
        vec![],
        vec![
            FbxNode::new("FBXHeaderVersion", vec![FbxProp::I32(1003)]),
            FbxNode::new("FBXVersion", vec![FbxProp::I32(fbx_version as i32)]),
            FbxNode::new("Creator", vec![FbxProp::Str("AssetStudioRust".into())]),
        ],
    );

    let global_settings = FbxNode::with_children(
        "GlobalSettings",
        vec![],
        vec![
            FbxNode::new("Version", vec![FbxProp::I32(1000)]),
            FbxNode::with_children(
                "Properties70",
                vec![],
                vec![
                    p_prop("UpAxis", "int", "Integer", "", vec![FbxProp::I32(1)]),
                    p_prop("UpAxisSign", "int", "Integer", "", vec![FbxProp::I32(1)]),
                    p_prop("FrontAxis", "int", "Integer", "", vec![FbxProp::I32(2)]),
                    p_prop("FrontAxisSign", "int", "Integer", "", vec![FbxProp::I32(1)]),
                    p_prop("CoordAxis", "int", "Integer", "", vec![FbxProp::I32(0)]),
                    p_prop("CoordAxisSign", "int", "Integer", "", vec![FbxProp::I32(1)]),
                    p_prop(
                        "UnitScaleFactor",
                        "double",
                        "Number",
                        "",
                        vec![FbxProp::F64(unit_scale)],
                    ),
                ],
            ),
        ],
    );

    let definitions = FbxNode::with_children(
        "Definitions",
        vec![],
        vec![
            FbxNode::new("Version", vec![FbxProp::I32(100)]),
            FbxNode::new(
                "Count",
                vec![FbxProp::I32(
                    count_models + count_geoms + model.materials.len() as i32,
                )],
            ),
        ],
    );

    vec![header_ext, global_settings, definitions, objects, connections]
}

fn build_material_node(mat_id: i64, mat: &ImportedMaterial) -> FbxNode {
    let props70 = FbxNode::with_children(
        "Properties70",
        vec![],
        vec![
            p_prop(
                "DiffuseColor",
                "Color",
                "",
                "A",
                vec![
                    FbxProp::F64(mat.diffuse.r as f64),
                    FbxProp::F64(mat.diffuse.g as f64),
                    FbxProp::F64(mat.diffuse.b as f64),
                ],
            ),
            p_prop(
                "AmbientColor",
                "Color",
                "",
                "A",
                vec![
                    FbxProp::F64(mat.ambient.r as f64),
                    FbxProp::F64(mat.ambient.g as f64),
                    FbxProp::F64(mat.ambient.b as f64),
                ],
            ),
            p_prop(
                "SpecularColor",
                "Color",
                "",
                "A",
                vec![
                    FbxProp::F64(mat.specular.r as f64),
                    FbxProp::F64(mat.specular.g as f64),
                    FbxProp::F64(mat.specular.b as f64),
                ],
            ),
            p_prop(
                "EmissiveColor",
                "Color",
                "",
                "A",
                vec![
                    FbxProp::F64(mat.emissive.r as f64),
                    FbxProp::F64(mat.emissive.g as f64),
                    FbxProp::F64(mat.emissive.b as f64),
                ],
            ),
            p_prop(
                "Shininess",
                "Number",
                "",
                "A",
                vec![FbxProp::F64(mat.shininess as f64)],
            ),
            p_prop(
                "TransparencyFactor",
                "Number",
                "",
                "A",
                vec![FbxProp::F64(mat.transparency as f64)],
            ),
        ],
    );
    FbxNode::with_children(
        "Material",
        vec![
            FbxProp::I64(mat_id),
            FbxProp::Str(format!("{}\x00\x01Material", mat.name)),
            FbxProp::Str("".into()),
        ],
        vec![
            FbxNode::new("Version", vec![FbxProp::I32(102)]),
            FbxNode::new("ShadingModel", vec![FbxProp::Str("phong".into())]),
            props70,
        ],
    )
}

fn build_geometry_node(geom_id: i64, mesh: &ImportedMesh, settings: &FbxSettings) -> FbxNode {
    let mut verts = Vec::with_capacity(mesh.vertices.len() * 3);
    for v in &mesh.vertices {
        verts.push(v.position.x as f64);
        verts.push(v.position.y as f64);
        verts.push(v.position.z as f64);
    }

    let mut poly_indices = Vec::new();
    let mut mat_indices = Vec::new();
    for (sm_i, sm) in mesh.submeshes.iter().enumerate() {
        for tri in sm.indices.chunks_exact(3) {
            poly_indices.push(tri[0] as i32);
            poly_indices.push(tri[1] as i32);
            // FBX marks last vertex of each polygon with bitwise NOT (~idx == -(idx + 1))
            poly_indices.push(!(tri[2] as i32));
            mat_indices.push(sm_i as i32);
        }
    }

    let mut children = vec![
        FbxNode::new("Vertices", vec![FbxProp::ArrF64(verts)]),
        FbxNode::new("PolygonVertexIndex", vec![FbxProp::ArrI32(poly_indices)]),
        FbxNode::new("GeometryVersion", vec![FbxProp::I32(124)]),
    ];

    let mut layer0_elements = Vec::new();
    let mut extra_layers: Vec<(i32, Vec<FbxNode>)> = Vec::new();

    if mesh.has_normal {
        let mut norms = Vec::with_capacity(mesh.vertices.len() * 3);
        for v in &mesh.vertices {
            norms.push(v.normal.x as f64);
            norms.push(v.normal.y as f64);
            norms.push(v.normal.z as f64);
        }
        children.push(FbxNode::with_children(
            "LayerElementNormal",
            vec![FbxProp::I32(0)],
            vec![
                FbxNode::new("Version", vec![FbxProp::I32(101)]),
                FbxNode::new("MappingInformationType", vec![FbxProp::Str("ByVertice".into())]),
                FbxNode::new("ReferenceInformationType", vec![FbxProp::Str("Direct".into())]),
                FbxNode::new("Normals", vec![FbxProp::ArrF64(norms)]),
            ],
        ));
        layer0_elements.push(FbxNode::with_children(
            "LayerElement",
            vec![],
            vec![
                FbxNode::new("Type", vec![FbxProp::Str("LayerElementNormal".into())]),
                FbxNode::new("TypedIndex", vec![FbxProp::I32(0)]),
            ],
        ));
    }

    if mesh.has_color {
        let mut cols = Vec::with_capacity(mesh.vertices.len() * 4);
        for v in &mesh.vertices {
            cols.push(v.color.r as f64);
            cols.push(v.color.g as f64);
            cols.push(v.color.b as f64);
            cols.push(v.color.a as f64);
        }
        children.push(FbxNode::with_children(
            "LayerElementColor",
            vec![FbxProp::I32(0)],
            vec![
                FbxNode::new("Version", vec![FbxProp::I32(101)]),
                FbxNode::new("MappingInformationType", vec![FbxProp::Str("ByVertice".into())]),
                FbxNode::new("ReferenceInformationType", vec![FbxProp::Str("Direct".into())]),
                FbxNode::new("Colors", vec![FbxProp::ArrF64(cols)]),
            ],
        ));
        layer0_elements.push(FbxNode::with_children(
            "LayerElement",
            vec![],
            vec![
                FbxNode::new("Type", vec![FbxProp::Str("LayerElementColor".into())]),
                FbxNode::new("TypedIndex", vec![FbxProp::I32(0)]),
            ],
        ));
    }

    // Emit active UV channels honoring `export_all_uvs_as_diffuse_maps` + `uv_bindings`
    // (channels bound to `<= 0` are omitted, matching AssetStudioMod `FbxExporterContext.cs:376`)
    let mut uv_slot = 0usize;
    let mut emitted_uv_idx = 0i32;
    for ch in 0..8 {
        if mesh.has_uv[ch] {
            let bound_type = if settings.export_all_uvs_as_diffuse_maps {
                1 // Diffuse
            } else {
                settings
                    .uv_bindings
                    .get(&(ch as i32))
                    .copied()
                    .unwrap_or_else(|| {
                        if settings.uv_bindings.is_empty() {
                            (ch as i32) + 1
                        } else {
                            0
                        }
                    })
            };
            if bound_type <= 0 {
                uv_slot += 1;
                continue;
            }
            let mut uv_vals = Vec::with_capacity(mesh.vertices.len() * 2);
            for v in &mesh.vertices {
                let uv = v.uvs.get(uv_slot).copied().unwrap_or_default();
                uv_vals.push(uv.x as f64);
                uv_vals.push(uv.y as f64);
            }
            let uv_name = if settings.export_all_uvs_as_diffuse_maps {
                format!("DiffuseUV{ch}")
            } else {
                format!("UV{ch}_Type{bound_type}")
            };
            children.push(FbxNode::with_children(
                "LayerElementUV",
                vec![FbxProp::I32(emitted_uv_idx)],
                vec![
                    FbxNode::new("Version", vec![FbxProp::I32(101)]),
                    FbxNode::new("Name", vec![FbxProp::Str(uv_name)]),
                    FbxNode::new("MappingInformationType", vec![FbxProp::Str("ByVertice".into())]),
                    FbxNode::new("ReferenceInformationType", vec![FbxProp::Str("Direct".into())]),
                    FbxNode::new("UV", vec![FbxProp::ArrF64(uv_vals)]),
                ],
            ));
            let layer_elem = FbxNode::with_children(
                "LayerElement",
                vec![],
                vec![
                    FbxNode::new("Type", vec![FbxProp::Str("LayerElementUV".into())]),
                    FbxNode::new("TypedIndex", vec![FbxProp::I32(emitted_uv_idx)]),
                ],
            );
            if emitted_uv_idx == 0 {
                layer0_elements.push(layer_elem);
            } else {
                extra_layers.push((emitted_uv_idx, vec![layer_elem]));
            }
            uv_slot += 1;
            emitted_uv_idx += 1;
        }
    }

    children.push(FbxNode::with_children(
        "LayerElementMaterial",
        vec![FbxProp::I32(0)],
        vec![
            FbxNode::new("Version", vec![FbxProp::I32(101)]),
            FbxNode::new("MappingInformationType", vec![FbxProp::Str("ByPolygon".into())]),
            FbxNode::new(
                "ReferenceInformationType",
                vec![FbxProp::Str("IndexToDirect".into())],
            ),
            FbxNode::new("Materials", vec![FbxProp::ArrI32(mat_indices)]),
        ],
    ));
    layer0_elements.push(FbxNode::with_children(
        "LayerElement",
        vec![],
        vec![
            FbxNode::new("Type", vec![FbxProp::Str("LayerElementMaterial".into())]),
            FbxNode::new("TypedIndex", vec![FbxProp::I32(0)]),
        ],
    ));

    let mut layer0 = vec![FbxNode::new("Version", vec![FbxProp::I32(100)])];
    layer0.extend(layer0_elements);
    children.push(FbxNode::with_children("Layer", vec![FbxProp::I32(0)], layer0));

    for (layer_idx, elems) in extra_layers {
        let mut layer_n = vec![FbxNode::new("Version", vec![FbxProp::I32(100)])];
        layer_n.extend(elems);
        children.push(FbxNode::with_children(
            "Layer",
            vec![FbxProp::I32(layer_idx)],
            layer_n,
        ));
    }

    FbxNode::with_children(
        "Geometry",
        vec![
            FbxProp::I64(geom_id),
            FbxProp::Str(format!("{}\x00\x01Geometry", mesh.path)),
            FbxProp::Str("Mesh".into()),
        ],
        children,
    )
}

#[allow(clippy::too_many_arguments)]
fn emit_animation(
    anim: &ImportedAnimation,
    ids: &mut IdGen,
    objects: &mut FbxNode,
    connections: &mut FbxNode,
    frame_ids_by_node: &HashMap<usize, i64>,
    frame_ids_by_path: &HashMap<String, i64>,
    bs_ids_by_node: &HashMap<(usize, String), i64>,
    bs_ids_by_path: &HashMap<(String, String), i64>,
    settings: &FbxSettings,
) {
    let stack_id = ids.next();
    let layer_id = ids.next();

    objects.push(FbxNode::with_children(
        "AnimationStack",
        vec![
            FbxProp::I64(stack_id),
            FbxProp::Str(format!("{}\x00\x01AnimStack", anim.name)),
            FbxProp::Str("".into()),
        ],
        vec![],
    ));
    objects.push(FbxNode::with_children(
        "AnimationLayer",
        vec![
            FbxProp::I64(layer_id),
            FbxProp::Str("BaseLayer\x00\x01AnimLayer".into()),
            FbxProp::Str("".into()),
        ],
        vec![],
    ));
    add_conn_oo(connections, layer_id, stack_id);

    let emit_vec3_curve = |target_id: i64,
                           prop_name: &str,
                           keys: &[(f32, [f32; 3])],
                           ids: &mut IdGen,
                           objects: &mut FbxNode,
                           connections: &mut FbxNode| {
        if keys.is_empty() {
            return;
        }
        let cn_id = ids.next();
        objects.push(FbxNode::with_children(
            "AnimationCurveNode",
            vec![
                FbxProp::I64(cn_id),
                FbxProp::Str(format!("{prop_name}\x00\x01AnimCurveNode")),
                FbxProp::Str("".into()),
            ],
            vec![FbxNode::with_children(
                "Properties70",
                vec![],
                vec![
                    p_prop("d|X", "Number", "", "A", vec![FbxProp::F64(keys[0].1[0] as f64)]),
                    p_prop("d|Y", "Number", "", "A", vec![FbxProp::F64(keys[0].1[1] as f64)]),
                    p_prop("d|Z", "Number", "", "A", vec![FbxProp::F64(keys[0].1[2] as f64)]),
                ],
            )],
        ));
        add_conn_oo(connections, cn_id, layer_id);
        add_conn_op(connections, cn_id, target_id, prop_name);

        let times: Vec<i64> = keys
            .iter()
            .map(|(t, _)| (*t as f64 * FBX_TIME_UNIT as f64) as i64)
            .collect();
        for (axis, axis_name) in ["d|X", "d|Y", "d|Z"].into_iter().enumerate() {
            let c_id = ids.next();
            let vals: Vec<f64> = keys.iter().map(|(_, v)| v[axis] as f64).collect();
            objects.push(FbxNode::with_children(
                "AnimationCurve",
                vec![
                    FbxProp::I64(c_id),
                    FbxProp::Str("\x00\x01AnimCurve".into()),
                    FbxProp::Str("".into()),
                ],
                vec![
                    FbxNode::new("Default", vec![FbxProp::F64(vals[0])]),
                    FbxNode::new("KeyVer", vec![FbxProp::I32(4008)]),
                    FbxNode::new("KeyTime", vec![FbxProp::ArrI64(times.clone())]),
                    FbxNode::new("KeyValueFloat", vec![FbxProp::ArrF64(vals)]),
                ],
            ));
            add_conn_op(connections, c_id, cn_id, axis_name);
        }
    };

    for tr in &anim.tracks {
        let target_id = tr
            .node_id
            .and_then(|nid| frame_ids_by_node.get(&nid).copied())
            .or_else(|| frame_ids_by_path.get(&tr.path).copied());
        if let Some(target_id) = target_id {
            let t_keys: Vec<(f32, [f32; 3])> = tr
                .translations
                .iter()
                .map(|k| (k.time, [k.value.x, k.value.y, k.value.z]))
                .collect();
            emit_vec3_curve(
                target_id,
                "Lcl Translation",
                &t_keys,
                ids,
                objects,
                connections,
            );

            let mut r_keys: Vec<(f32, [f32; 3])> = tr
                .rotations
                .iter()
                .map(|k| (k.time, [k.value.x, k.value.y, k.value.z]))
                .collect();
            if settings.euler_filter && r_keys.len() > 1 {
                unroll_and_filter_euler_keys(&mut r_keys, settings.filter_precision);
            }
            emit_vec3_curve(
                target_id,
                "Lcl Rotation",
                &r_keys,
                ids,
                objects,
                connections,
            );

            let s_keys: Vec<(f32, [f32; 3])> = tr
                .scalings
                .iter()
                .map(|k| (k.time, [k.value.x, k.value.y, k.value.z]))
                .collect();
            emit_vec3_curve(
                target_id,
                "Lcl Scaling",
                &s_keys,
                ids,
                objects,
                connections,
            );
        }

        for (ch_name, keys) in &tr.blend_shapes {
            if keys.is_empty() {
                continue;
            }
            let ch_id = tr
                .node_id
                .and_then(|nid| bs_ids_by_node.get(&(nid, ch_name.clone())).copied())
                .or_else(|| {
                    bs_ids_by_path
                        .get(&(tr.path.clone(), ch_name.clone()))
                        .copied()
                });
            if let Some(ch_id) = ch_id {
                let cn_id = ids.next();
                objects.push(FbxNode::with_children(
                    "AnimationCurveNode",
                    vec![
                        FbxProp::I64(cn_id),
                        FbxProp::Str("DeformPercent\x00\x01AnimCurveNode".into()),
                        FbxProp::Str("".into()),
                    ],
                    vec![FbxNode::with_children(
                        "Properties70",
                        vec![],
                        vec![p_prop(
                            "d|DeformPercent",
                            "Number",
                            "",
                            "A",
                            vec![FbxProp::F64(keys[0].value as f64)],
                        )],
                    )],
                ));
                add_conn_oo(connections, cn_id, layer_id);
                add_conn_op(connections, cn_id, ch_id, "DeformPercent");

                let c_id = ids.next();
                let times: Vec<i64> = keys
                    .iter()
                    .map(|k| (k.time as f64 * FBX_TIME_UNIT as f64) as i64)
                    .collect();
                let vals: Vec<f64> = keys.iter().map(|k| k.value as f64).collect();
                objects.push(FbxNode::with_children(
                    "AnimationCurve",
                    vec![
                        FbxProp::I64(c_id),
                        FbxProp::Str("\x00\x01AnimCurve".into()),
                        FbxProp::Str("".into()),
                    ],
                    vec![
                        FbxNode::new("Default", vec![FbxProp::F64(vals[0])]),
                        FbxNode::new("KeyVer", vec![FbxProp::I32(4008)]),
                        FbxNode::new("KeyTime", vec![FbxProp::ArrI64(times)]),
                        FbxNode::new("KeyValueFloat", vec![FbxProp::ArrF64(vals)]),
                    ],
                ));
                add_conn_op(connections, c_id, cn_id, "d|DeformPercent");
            }
        }
    }
}

/// Unrolls Euler rotation curves across ±180° wrap discontinuities and applies `filter_precision`
/// tolerance pruning of redundant intermediate keys (aligned with `FbxAnimCurveFilterUnroll`).
fn unroll_and_filter_euler_keys(keys: &mut Vec<(f32, [f32; 3])>, filter_precision: f32) {
    let tol = filter_precision.max(0.0);
    for i in 1..keys.len() {
        let prev = keys[i - 1].1;
        let mut direct = keys[i].1;
        for axis in 0..3 {
            while direct[axis] - prev[axis] > 180.0 {
                direct[axis] -= 360.0;
            }
            while direct[axis] - prev[axis] < -180.0 {
                direct[axis] += 360.0;
            }
        }
        // Check equivalent Euler gimbal-flip representation `(x + 180, 180 - y, z + 180)`
        let mut flipped = [
            keys[i].1[0] + 180.0,
            180.0 - keys[i].1[1],
            keys[i].1[2] + 180.0,
        ];
        for axis in 0..3 {
            while flipped[axis] - prev[axis] > 180.0 {
                flipped[axis] -= 360.0;
            }
            while flipped[axis] - prev[axis] < -180.0 {
                flipped[axis] += 360.0;
            }
        }
        let direct_dist: f32 = (0..3).map(|a| (direct[a] - prev[a]).abs()).sum();
        let flipped_dist: f32 = (0..3).map(|a| (flipped[a] - prev[a]).abs()).sum();
        keys[i].1 = if flipped_dist + tol < direct_dist {
            flipped
        } else {
            direct
        };
    }

    // Redundant intermediate key pruning within `filter_precision` degrees
    if tol > 0.0 && keys.len() > 2 {
        let mut filtered = Vec::with_capacity(keys.len());
        filtered.push(keys[0]);
        for i in 1..keys.len() - 1 {
            let prev = *filtered.last().unwrap();
            let cur = keys[i];
            let next = keys[i + 1];
            let dt = next.0 - prev.0;
            let t_frac = if dt.abs() > 1e-6 {
                ((cur.0 - prev.0) / dt).clamp(0.0, 1.0)
            } else {
                0.5
            };
            let max_err = (0..3)
                .map(|a| {
                    let interp = prev.1[a] + (next.1[a] - prev.1[a]) * t_frac;
                    (cur.1[a] - interp).abs()
                })
                .fold(0.0f32, f32::max);
            if max_err > tol {
                filtered.push(cur);
            }
        }
        filtered.push(*keys.last().unwrap());
        *keys = filtered;
    }
}

// ---------- FBX 7.4 / 7.5 ASCII Writer ----------

fn serialize_fbx_ascii(roots: &[FbxNode], ver_label: &str) -> String {
    let mut out = format!("; FBX {ver_label} project file\n; Created by AssetStudioRust\n\n");
    for n in roots {
        write_ascii_node(&mut out, n, 0);
    }
    out
}

fn write_ascii_node(out: &mut String, node: &FbxNode, indent: usize) {
    for _ in 0..indent {
        out.push('\t');
    }
    let _ = write!(out, "{}: ", node.name);
    for (i, prop) in node.props.iter().enumerate() {
        if i > 0 {
            out.push_str(", ");
        }
        match prop {
            FbxProp::Bool(b) => out.push(if *b { '1' } else { '0' }),
            FbxProp::I16(v) => {
                let _ = write!(out, "{v}");
            }
            FbxProp::I32(v) => {
                let _ = write!(out, "{v}");
            }
            FbxProp::I64(v) => {
                let _ = write!(out, "{v}");
            }
            FbxProp::F32(v) => {
                let _ = write!(out, "{v}");
            }
            FbxProp::F64(v) => {
                let _ = write!(out, "{v}");
            }
            FbxProp::Str(s) => {
                let ascii = if let Some((name, class)) = s.split_once("\x00\x01") {
                    format!("{class}::{name}")
                } else {
                    s.clone()
                };
                let escaped = ascii.replace('"', "'");
                let _ = write!(out, "\"{escaped}\"");
            }
            FbxProp::Raw(_) => out.push_str("\"\""),
            FbxProp::ArrI32(arr) => {
                let _ = write!(out, "*{} {{\n", arr.len());
                for _ in 0..=indent {
                    out.push('\t');
                }
                out.push_str("a: ");
                for (j, v) in arr.iter().enumerate() {
                    if j > 0 {
                        out.push(',');
                    }
                    let _ = write!(out, "{v}");
                }
                out.push('\n');
                for _ in 0..indent {
                    out.push('\t');
                }
                out.push('}');
            }
            FbxProp::ArrI64(arr) => {
                let _ = write!(out, "*{} {{\n", arr.len());
                for _ in 0..=indent {
                    out.push('\t');
                }
                out.push_str("a: ");
                for (j, v) in arr.iter().enumerate() {
                    if j > 0 {
                        out.push(',');
                    }
                    let _ = write!(out, "{v}");
                }
                out.push('\n');
                for _ in 0..indent {
                    out.push('\t');
                }
                out.push('}');
            }
            FbxProp::ArrF64(arr) => {
                let _ = write!(out, "*{} {{\n", arr.len());
                for _ in 0..=indent {
                    out.push('\t');
                }
                out.push_str("a: ");
                for (j, v) in arr.iter().enumerate() {
                    if j > 0 {
                        out.push(',');
                    }
                    let _ = write!(out, "{v}");
                }
                out.push('\n');
                for _ in 0..indent {
                    out.push('\t');
                }
                out.push('}');
            }
        }
    }
    if !node.children.is_empty() {
        out.push_str(" {\n");
        for c in &node.children {
            write_ascii_node(out, c, indent + 1);
        }
        for _ in 0..indent {
            out.push('\t');
        }
        out.push('}');
    }
    out.push('\n');
}

// ---------- FBX 7.4 (32-bit) & 7.5 (64-bit) Binary Writer ----------

fn serialize_fbx_binary(roots: &[FbxNode], fbx_version: u32) -> Vec<u8> {
    let is_64bit = fbx_version >= 7500;
    let null_len = if is_64bit { 25 } else { 13 };
    let mut out = Vec::with_capacity(16384);
    out.extend_from_slice(b"Kaydara FBX Binary  \x00\x1a\x00");
    out.extend_from_slice(&fbx_version.to_le_bytes());

    for n in roots {
        write_binary_node(&mut out, n, is_64bit);
    }
    // Top-level null record (13 bytes for 7.4, 25 bytes for 7.5+)
    out.resize(out.len() + null_len, 0);
    // Standard FBX binary footer padding
    out.extend_from_slice(&[
        0xFA, 0xBC, 0xAB, 0x09, 0xD0, 0xC8, 0xD4, 0x66, 0xB1, 0x76, 0xFB, 0x83, 0x1C, 0xF7, 0x26,
        0x7E,
    ]);
    while out.len() % 16 != 0 {
        out.push(0);
    }
    out.extend_from_slice(&[0u8; 4]);
    out.extend_from_slice(&fbx_version.to_le_bytes());
    out.extend_from_slice(&[0u8; 120]);
    out.extend_from_slice(&[
        0xF8, 0x5A, 0x8C, 0x6A, 0xDE, 0xF5, 0xD9, 0x7E, 0xEC, 0xE9, 0x0C, 0xE3, 0x75, 0x8F, 0x29,
        0x0B,
    ]);
    out
}

fn write_binary_node(out: &mut Vec<u8>, node: &FbxNode, is_64bit: bool) {
    let start_pos = out.len();
    if is_64bit {
        out.extend_from_slice(&[0u8; 24]); // end_offset(u64), num_props(u64), prop_list_len(u64)
    } else {
        out.extend_from_slice(&[0u8; 12]); // end_offset(u32), num_props(u32), prop_list_len(u32)
    }
    let name_bytes = node.name.as_bytes();
    out.push(name_bytes.len() as u8);
    out.extend_from_slice(name_bytes);

    let prop_start = out.len();
    for p in &node.props {
        write_binary_prop(out, p);
    }
    let prop_len = out.len() - prop_start;

    if !node.children.is_empty() {
        for c in &node.children {
            write_binary_node(out, c, is_64bit);
        }
        let null_len = if is_64bit { 25 } else { 13 };
        out.resize(out.len() + null_len, 0);
    }

    let end_offset = out.len();
    if is_64bit {
        out[start_pos..start_pos + 8].copy_from_slice(&(end_offset as u64).to_le_bytes());
        out[start_pos + 8..start_pos + 16]
            .copy_from_slice(&(node.props.len() as u64).to_le_bytes());
        out[start_pos + 16..start_pos + 24].copy_from_slice(&(prop_len as u64).to_le_bytes());
    } else {
        out[start_pos..start_pos + 4].copy_from_slice(&(end_offset as u32).to_le_bytes());
        out[start_pos + 4..start_pos + 8]
            .copy_from_slice(&(node.props.len() as u32).to_le_bytes());
        out[start_pos + 8..start_pos + 12].copy_from_slice(&(prop_len as u32).to_le_bytes());
    }
}

fn write_binary_prop(out: &mut Vec<u8>, prop: &FbxProp) {
    match prop {
        FbxProp::Bool(b) => {
            out.push(b'C');
            out.push(if *b { 1 } else { 0 });
        }
        FbxProp::I16(v) => {
            out.push(b'Y');
            out.extend_from_slice(&v.to_le_bytes());
        }
        FbxProp::I32(v) => {
            out.push(b'I');
            out.extend_from_slice(&v.to_le_bytes());
        }
        FbxProp::I64(v) => {
            out.push(b'L');
            out.extend_from_slice(&v.to_le_bytes());
        }
        FbxProp::F32(v) => {
            out.push(b'F');
            out.extend_from_slice(&v.to_le_bytes());
        }
        FbxProp::F64(v) => {
            out.push(b'D');
            out.extend_from_slice(&v.to_le_bytes());
        }
        FbxProp::Str(s) => {
            out.push(b'S');
            let b = s.as_bytes();
            out.extend_from_slice(&(b.len() as u32).to_le_bytes());
            out.extend_from_slice(b);
        }
        FbxProp::Raw(b) => {
            out.push(b'R');
            out.extend_from_slice(&(b.len() as u32).to_le_bytes());
            out.extend_from_slice(b);
        }
        FbxProp::ArrI32(arr) => {
            out.push(b'i');
            out.extend_from_slice(&(arr.len() as u32).to_le_bytes());
            out.extend_from_slice(&0u32.to_le_bytes()); // encoding = uncompressed
            out.extend_from_slice(&((arr.len() * 4) as u32).to_le_bytes());
            for &v in arr {
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
        FbxProp::ArrI64(arr) => {
            out.push(b'l');
            out.extend_from_slice(&(arr.len() as u32).to_le_bytes());
            out.extend_from_slice(&0u32.to_le_bytes());
            out.extend_from_slice(&((arr.len() * 8) as u32).to_le_bytes());
            for &v in arr {
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
        FbxProp::ArrF64(arr) => {
            out.push(b'd');
            out.extend_from_slice(&(arr.len() as u32).to_le_bytes());
            out.extend_from_slice(&0u32.to_le_bytes());
            out.extend_from_slice(&((arr.len() * 8) as u32).to_le_bytes());
            for &v in arr {
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
    }
}
