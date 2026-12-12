use crate::model::{
    ImportedAnimation, ImportedFrame, ImportedMaterial, ImportedMesh, ImportedModel,
};
use crate::sink::{ExportSink, FsSink};
use assetstudio_core::Result;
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
    /// 0=6.1, 1=7.1, 2=7.2, 3=7.3, 4=7.4, 5=7.5
    pub fbx_version_index: i32,
    pub export_all_uvs_as_diffuse_maps: bool,
    pub uv_bindings: BTreeMap<i32, i32>,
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

/// Pure-Rust FBX 7.4 exporter supporting both Binary (`Kaydara FBX Binary`) and ASCII formats,
/// exporting complete hierarchy, meshes, normals, UVs, vertex colors, Phong materials, textures,
/// skin clusters + bind poses, blendshape morphs, and keyframed animations with Euler unroll!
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
    if let Some(parent) = output_path.parent() {
        sink.create_dir_all(parent)?;
        // Write textures beside the .fbx file (exact AssetStudio behavior)
        for tex in &model.textures {
            let tex_path = parent.join(&tex.name);
            if !sink.exists(&tex_path) {
                let _ = sink.write_file(&tex_path, &tex.data);
            }
        }
    }

    let doc = build_fbx_document(model, settings);
    let bytes = if settings.fbx_format == 1 {
        serialize_fbx_ascii(&doc).into_bytes()
    } else {
        serialize_fbx_binary(&doc)
    };
    sink.write_file(output_path, &bytes)?;
    Ok(())
}

/// Bonus modern glTF 2.0 Binary (`.glb`) exporter for direct web/Blender/Three.js workflows.
pub fn export_glb(model: &ImportedModel, output_path: &Path) -> Result<()> {
    export_glb_with_sink(model, output_path, &FsSink)
}

pub fn export_glb_with_sink(
    model: &ImportedModel,
    output_path: &Path,
    sink: &dyn ExportSink,
) -> Result<()> {
    if let Some(parent) = output_path.parent() {
        sink.create_dir_all(parent)?;
    }
    let mut bin = Vec::<u8>::new();
    let mut buffer_views = Vec::<serde_json::Value>::new();
    let mut accessors = Vec::<serde_json::Value>::new();
    let mut meshes_json = Vec::<serde_json::Value>::new();
    let mut nodes_json = Vec::<serde_json::Value>::new();

    let mut push_view = |bytes: &[u8], target: Option<u32>| -> usize {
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

    for m in &model.meshes {
        if m.vertices.is_empty() {
            continue;
        }
        let mut pos_bytes = Vec::with_capacity(m.vertices.len() * 12);
        let mut norm_bytes = Vec::with_capacity(m.vertices.len() * 12);
        let mut uv_bytes = Vec::with_capacity(m.vertices.len() * 8);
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
            if m.has_uv[0] {
                let uv = v.uvs.first().copied().unwrap_or_default();
                uv_bytes.extend_from_slice(&uv.x.to_le_bytes());
                uv_bytes.extend_from_slice(&(1.0 - uv.y).to_le_bytes());
            }
        }

        let pos_bv = push_view(&pos_bytes, Some(34962));
        let pos_acc = accessors.len();
        accessors.push(serde_json::json!({
            "bufferView": pos_bv,
            "componentType": 5126,
            "count": m.vertices.len(),
            "type": "VEC3",
            "min": min_p,
            "max": max_p
        }));

        let norm_bv = push_view(&norm_bytes, Some(34962));
        let norm_acc = accessors.len();
        accessors.push(serde_json::json!({
            "bufferView": norm_bv,
            "componentType": 5126,
            "count": m.vertices.len(),
            "type": "VEC3"
        }));

        let uv_acc = if m.has_uv[0] {
            let bv = push_view(&uv_bytes, Some(34962));
            let acc = accessors.len();
            accessors.push(serde_json::json!({
                "bufferView": bv,
                "componentType": 5126,
                "count": m.vertices.len(),
                "type": "VEC2"
            }));
            Some(acc)
        } else {
            None
        };

        let mut primitives = Vec::new();
        for sm in &m.submeshes {
            if sm.indices.is_empty() {
                continue;
            }
            let mut idx_bytes = Vec::with_capacity(sm.indices.len() * 4);
            for &ix in &sm.indices {
                idx_bytes.extend_from_slice(&ix.to_le_bytes());
            }
            let idx_bv = push_view(&idx_bytes, Some(34963));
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
            if let Some(ua) = uv_acc {
                attrs["TEXCOORD_0"] = serde_json::json!(ua);
            }
            primitives.push(serde_json::json!({
                "attributes": attrs,
                "indices": idx_acc
            }));
        }

        let mesh_idx = meshes_json.len();
        meshes_json.push(serde_json::json!({
            "name": m.path,
            "primitives": primitives
        }));
        nodes_json.push(serde_json::json!({
            "name": m.path,
            "mesh": mesh_idx
        }));
    }

    while bin.len() % 4 != 0 {
        bin.push(0);
    }
    let root_nodes: Vec<usize> = (0..nodes_json.len()).collect();
    let gltf = serde_json::json!({
        "asset": { "version": "2.0", "generator": "AssetStudioRust" },
        "scene": 0,
        "scenes": [{ "name": model.root_frame.name, "nodes": root_nodes }],
        "nodes": nodes_json,
        "meshes": meshes_json,
        "buffers": [{ "byteLength": bin.len() }],
        "bufferViews": buffer_views,
        "accessors": accessors
    });
    let mut json_bytes = serde_json::to_vec(&gltf)?;
    while json_bytes.len() % 4 != 0 {
        json_bytes.push(b' ');
    }

    let total_len = 12 + 8 + json_bytes.len() + 8 + bin.len();
    let mut glb = Vec::with_capacity(total_len);
    glb.extend_from_slice(b"glTF");
    glb.extend_from_slice(&2u32.to_le_bytes());
    glb.extend_from_slice(&(total_len as u32).to_le_bytes());
    glb.extend_from_slice(&(json_bytes.len() as u32).to_le_bytes());
    glb.extend_from_slice(b"JSON");
    glb.extend_from_slice(&json_bytes);
    glb.extend_from_slice(&(bin.len() as u32).to_le_bytes());
    glb.extend_from_slice(b"BIN\0");
    glb.extend_from_slice(&bin);
    sink.write_file(output_path, &glb)?;
    Ok(())
}

// ============================================================================
// FBX 7.4 AST + Binary & ASCII Serializers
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

fn build_fbx_document(model: &ImportedModel, settings: &FbxSettings) -> Vec<FbxNode> {
    let mut ids = IdGen(1_000_000);
    let mut objects = FbxNode::new("Objects", vec![]);
    let mut connections = FbxNode::new("Connections", vec![]);

    // Identify bone paths & mesh paths
    let mesh_paths: HashSet<&str> = model.meshes.iter().map(|m| m.path.as_str()).collect();
    let mut bone_paths: HashSet<&str> = HashSet::new();
    for m in &model.meshes {
        for b in &m.bones {
            bone_paths.insert(b.path.as_str());
        }
    }

    // 1. Export Hierarchy Models
    let mut frame_ids: HashMap<String, i64> = HashMap::new();
    let mut count_models = 0i32;
    #[allow(clippy::too_many_arguments)]
    fn emit_frame(
        frame: &ImportedFrame,
        parent_id: i64,
        ids: &mut IdGen,
        objects: &mut FbxNode,
        connections: &mut FbxNode,
        frame_ids: &mut HashMap<String, i64>,
        mesh_paths: &HashSet<&str>,
        bone_paths: &HashSet<&str>,
        settings: &FbxSettings,
        count_models: &mut i32,
    ) {
        let model_id = ids.next();
        *count_models += 1;
        frame_ids.insert(frame.path.clone(), model_id);

        let is_mesh = mesh_paths.contains(frame.path.as_str());
        let is_bone = settings.cast_to_bone || bone_paths.contains(frame.path.as_str());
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
                frame_ids,
                mesh_paths,
                bone_paths,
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
        &mut frame_ids,
        &mesh_paths,
        &bone_paths,
        settings,
        &mut count_models,
    );

    // 2. Materials & Textures
    let mut material_ids: HashMap<String, i64> = HashMap::new();
    let mut texture_ids: HashMap<String, i64> = HashMap::new();
    for tex in &model.textures {
        let vid_id = ids.next();
        let tex_id = ids.next();
        texture_ids.insert(tex.name.clone(), tex_id);

        objects.push(FbxNode::with_children(
            "Video",
            vec![
                FbxProp::I64(vid_id),
                FbxProp::Str(format!("{}\x00\x01Video", tex.name)),
                FbxProp::Str("Clip".into()),
            ],
            vec![
                FbxNode::new("Type", vec![FbxProp::Str("Clip".into())]),
                FbxNode::new("Filename", vec![FbxProp::Str(tex.name.clone())]),
                FbxNode::new("RelativeFilename", vec![FbxProp::Str(tex.name.clone())]),
            ],
        ));

        objects.push(FbxNode::with_children(
            "Texture",
            vec![
                FbxProp::I64(tex_id),
                FbxProp::Str(format!("{}\x00\x01Texture", tex.name)),
                FbxProp::Str("".into()),
            ],
            vec![
                FbxNode::new("Type", vec![FbxProp::Str("TextureVideoClip".into())]),
                FbxNode::new("Version", vec![FbxProp::I32(202)]),
                FbxNode::new("TextureName", vec![FbxProp::Str(format!("{}\x00\x01Texture", tex.name))]),
                FbxNode::new("FileName", vec![FbxProp::Str(tex.name.clone())]),
                FbxNode::new("RelativeFilename", vec![FbxProp::Str(tex.name.clone())]),
            ],
        ));
        add_conn_oo(&mut connections, vid_id, tex_id);
    }

    for mat in &model.materials {
        let mat_id = ids.next();
        material_ids.insert(mat.name.clone(), mat_id);
        objects.push(build_material_node(mat_id, mat));
        for mt in &mat.textures {
            if let Some(&tid) = texture_ids.get(&mt.name) {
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

    // 3. Geometries, Skins & BlendShapes
    let mut count_geoms = 0i32;
    let mut bind_pose_entries: Vec<(i64, [f64; 16])> = Vec::new();
    let mut blendshape_channel_ids: HashMap<(String, String), i64> = HashMap::new();

    for mesh in &model.meshes {
        let Some(&model_id) = frame_ids.get(&mesh.path) else {
            continue;
        };
        let geom_id = ids.next();
        count_geoms += 1;
        objects.push(build_geometry_node(geom_id, mesh));
        add_conn_oo(&mut connections, geom_id, model_id);

        // Attach materials to Mesh model
        for sm in &mesh.submeshes {
            if let Some(mname) = &sm.material_name {
                if let Some(&mid) = material_ids.get(mname) {
                    add_conn_oo(&mut connections, mid, model_id);
                }
            }
        }

        // Skin clusters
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

            for (bone_idx, bone) in mesh.bones.iter().enumerate() {
                let Some(&bone_model_id) = frame_ids.get(&bone.path) else {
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
                let link_mat = bone.matrix.inverse().unwrap_or(bone.matrix);
                let link_arr: Vec<f64> = link_mat.m.iter().map(|&x| x as f64).collect();
                let ident: Vec<f64> = vec![
                    1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
                ];
                bind_pose_entries.push((bone_model_id, link_arr.clone().try_into().unwrap()));

                let mut c_children = vec![
                    FbxNode::new("Version", vec![FbxProp::I32(100)]),
                    FbxNode::new("Transform", vec![FbxProp::ArrF64(ident)]),
                    FbxNode::new("TransformLink", vec![FbxProp::ArrF64(link_arr)]),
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
                blendshape_channel_ids.insert((mesh.path.clone(), ch.name.clone()), ch_id);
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
                &frame_ids,
                &blendshape_channel_ids,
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
            FbxNode::new("FBXVersion", vec![FbxProp::I32(7400)]),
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
                vec![FbxProp::I32(count_models + count_geoms + model.materials.len() as i32)],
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

fn build_geometry_node(geom_id: i64, mesh: &ImportedMesh) -> FbxNode {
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

    let mut layer_elements = Vec::new();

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
        layer_elements.push(FbxNode::with_children(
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
        layer_elements.push(FbxNode::with_children(
            "LayerElement",
            vec![],
            vec![
                FbxNode::new("Type", vec![FbxProp::Str("LayerElementColor".into())]),
                FbxNode::new("TypedIndex", vec![FbxProp::I32(0)]),
            ],
        ));
    }

    let mut uv_slot = 0usize;
    for ch in 0..8 {
        if mesh.has_uv[ch] {
            let mut uv_vals = Vec::with_capacity(mesh.vertices.len() * 2);
            for v in &mesh.vertices {
                let uv = v.uvs.get(uv_slot).copied().unwrap_or_default();
                uv_vals.push(uv.x as f64);
                uv_vals.push(uv.y as f64);
            }
            children.push(FbxNode::with_children(
                "LayerElementUV",
                vec![FbxProp::I32(uv_slot as i32)],
                vec![
                    FbxNode::new("Version", vec![FbxProp::I32(101)]),
                    FbxNode::new("Name", vec![FbxProp::Str(format!("UV{ch}"))]),
                    FbxNode::new("MappingInformationType", vec![FbxProp::Str("ByVertice".into())]),
                    FbxNode::new("ReferenceInformationType", vec![FbxProp::Str("Direct".into())]),
                    FbxNode::new("UV", vec![FbxProp::ArrF64(uv_vals)]),
                ],
            ));
            if uv_slot == 0 {
                layer_elements.push(FbxNode::with_children(
                    "LayerElement",
                    vec![],
                    vec![
                        FbxNode::new("Type", vec![FbxProp::Str("LayerElementUV".into())]),
                        FbxNode::new("TypedIndex", vec![FbxProp::I32(0)]),
                    ],
                ));
            }
            uv_slot += 1;
        }
    }

    children.push(FbxNode::with_children(
        "LayerElementMaterial",
        vec![FbxProp::I32(0)],
        vec![
            FbxNode::new("Version", vec![FbxProp::I32(101)]),
            FbxNode::new("MappingInformationType", vec![FbxProp::Str("ByPolygon".into())]),
            FbxNode::new("ReferenceInformationType", vec![FbxProp::Str("IndexToDirect".into())]),
            FbxNode::new("Materials", vec![FbxProp::ArrI32(mat_indices)]),
        ],
    ));
    layer_elements.push(FbxNode::with_children(
        "LayerElement",
        vec![],
        vec![
            FbxNode::new("Type", vec![FbxProp::Str("LayerElementMaterial".into())]),
            FbxNode::new("TypedIndex", vec![FbxProp::I32(0)]),
        ],
    ));

    let mut layer0 = vec![FbxNode::new("Version", vec![FbxProp::I32(100)])];
    layer0.extend(layer_elements);
    children.push(FbxNode::with_children("Layer", vec![FbxProp::I32(0)], layer0));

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
    frame_ids: &HashMap<String, i64>,
    bs_ids: &HashMap<(String, String), i64>,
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
        if let Some(&target_id) = frame_ids.get(&tr.path) {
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
                unroll_euler_keys(&mut r_keys);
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
            if let Some(&ch_id) = bs_ids.get(&(tr.path.clone(), ch_name.clone())) {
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

/// Unrolls Euler rotation curves across ±180° wrap discontinuities (matches `FbxAnimCurveFilterUnroll`).
fn unroll_euler_keys(keys: &mut [(f32, [f32; 3])]) {
    for i in 1..keys.len() {
        for axis in 0..3 {
            let prev = keys[i - 1].1[axis];
            let mut cur = keys[i].1[axis];
            while cur - prev > 180.0 {
                cur -= 360.0;
            }
            while cur - prev < -180.0 {
                cur += 360.0;
            }
            keys[i].1[axis] = cur;
        }
    }
}

// ---------- FBX 7.4 ASCII Writer ----------

fn serialize_fbx_ascii(roots: &[FbxNode]) -> String {
    let mut out = String::from("; FBX 7.4.0 project file\n; Created by AssetStudioRust\n\n");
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
                let ascii = s.replace("\x00\x01", "::");
                let _ = write!(out, "\"{ascii}\"");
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

// ---------- FBX 7.4 Binary Writer ----------

fn serialize_fbx_binary(roots: &[FbxNode]) -> Vec<u8> {
    let mut out = Vec::with_capacity(16384);
    out.extend_from_slice(b"Kaydara FBX Binary  \x00\x1a\x00");
    out.extend_from_slice(&7400u32.to_le_bytes());

    for n in roots {
        write_binary_node(&mut out, n);
    }
    // Top-level null record (13 zero bytes)
    out.extend_from_slice(&[0u8; 13]);
    // Standard FBX binary footer padding
    out.extend_from_slice(&[0xFA, 0xBC, 0xAB, 0x09, 0xD0, 0xC8, 0xD4, 0x66, 0xB1, 0x76, 0xFB, 0x83, 0x1C, 0xF7, 0x26, 0x7E]);
    while out.len() % 16 != 0 {
        out.push(0);
    }
    out.extend_from_slice(&[0u8; 4]);
    out.extend_from_slice(&7400u32.to_le_bytes());
    out.extend_from_slice(&[0u8; 120]);
    out.extend_from_slice(&[0xF8, 0x5A, 0x8C, 0x6A, 0xDE, 0xF5, 0xD9, 0x7E, 0xEC, 0xE9, 0x0C, 0xE3, 0x75, 0x8F, 0x29, 0x0B]);
    out
}

fn write_binary_node(out: &mut Vec<u8>, node: &FbxNode) {
    let start_pos = out.len();
    out.extend_from_slice(&[0u8; 12]); // placeholder: end_offset, num_props, prop_list_len
    let name_bytes = node.name.as_bytes();
    out.push(name_bytes.len() as u8);
    out.extend_from_slice(name_bytes);

    let prop_start = out.len();
    for p in &node.props {
        write_binary_prop(out, p);
    }
    let prop_len = (out.len() - prop_start) as u32;

    if !node.children.is_empty() {
        for c in &node.children {
            write_binary_node(out, c);
        }
        out.extend_from_slice(&[0u8; 13]); // null sentinel for nested list
    }

    let end_offset = out.len() as u32;
    out[start_pos..start_pos + 4].copy_from_slice(&end_offset.to_le_bytes());
    out[start_pos + 4..start_pos + 8].copy_from_slice(&(node.props.len() as u32).to_le_bytes());
    out[start_pos + 8..start_pos + 12].copy_from_slice(&prop_len.to_le_bytes());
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
