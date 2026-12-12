use crate::classes::base::{ComponentBase, NamedObjectBase};
use crate::classes::PPtr;
use crate::error::Result;
use crate::math::{Color, Vector2};
use crate::serialized::ObjectReader;
use crate::typetree::helper::read_type_value;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub struct StaticBatchInfo {
    pub first_sub_mesh: u16,
    pub sub_mesh_count: u16,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MeshFilter {
    pub game_object: PPtr,
    pub mesh: PPtr,
}

impl MeshFilter {
    pub fn read(reader: &mut ObjectReader) -> Result<Self> {
        let base = ComponentBase::read(reader)?;
        let mesh = PPtr::read(reader)?;
        Ok(Self {
            game_object: base.game_object,
            mesh,
        })
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RendererData {
    pub game_object: PPtr,
    pub materials: Vec<PPtr>,
    pub static_batch_info: StaticBatchInfo,
    pub subset_indices: Vec<u32>,
}

impl RendererData {
    pub fn read(reader: &mut ObjectReader) -> Result<Self> {
        let base = ComponentBase::read(reader)?;
        if reader.version.lt_major(5) {
            if reader.version.ge_tuple2(1, 5) {
                let _enabled = reader.read_bool()?;
                if reader.version.ge_tuple2(2, 0) {
                    let _cast = reader.read_bool()?;
                    let _recv = reader.read_bool()?;
                    if reader.version.ge_tuple2(2, 1) {
                        let _lm_idx = reader.read_u8()?;
                    }
                }
            }
        } else {
            if reader.version.ge_tuple2(5, 4) {
                let _enabled = reader.read_bool()?;
                let _cast = reader.read_u8()?;
                let _recv = reader.read_u8()?;
                if reader.version.ge_tuple2(2017, 2) {
                    let _dyn_occ = reader.read_u8()?;
                }
                if reader.version.ge_major(2021) {
                    let _static_shadow = reader.read_u8()?;
                }
                let _motion = reader.read_u8()?;
                let _light_probe = reader.read_u8()?;
                let _refl_probe = reader.read_u8()?;
                if reader.version.ge_tuple2(2019, 3) {
                    let _rt_mode = reader.read_u8()?;
                }
                if reader.version.ge_major(2020) {
                    let _rt_proc = reader.read_u8()?;
                }
                if reader.version.is_tuanjie() {
                    let _vg = reader.read_u8()?;
                    if reader.version.lt_tuple4(2022, 3, 62, 2) {
                        let _vg_shadow = reader.read_u8()?;
                    }
                    if reader.version.ge_tuple4(2022, 3, 48, 3) {
                        reader.align4();
                        let _sr = reader.read_u8()?;
                        if reader.version.ge_tuple3(2022, 3, 61) {
                            let _grd = reader.read_u8()?;
                        }
                        if reader.version.ge_tuple4(2022, 3, 62, 12) {
                            let _smc = reader.read_u8()?;
                        }
                    }
                }
                if reader.version.ge_tuple2(2023, 2) {
                    let _ = reader.read_u8()?;
                    let _ = reader.read_u8()?;
                }
                if reader.version.ge_tuple2(2023, 3) {
                    let _ = reader.read_u8()?;
                }
                reader.align4();
                if reader.version.ge_tuple2(6000, 2) {
                    let _force_lod = reader.read_i16()?;
                    reader.align4();
                    let _lod_bias = reader.read_f32()?;
                }
            } else {
                let _enabled = reader.read_bool()?;
                reader.align4();
                let _cast = reader.read_u8()?;
                let _recv = reader.read_bool()?;
                reader.align4();
            }
            if reader.version.ge_major(2018) {
                let _render_layer = reader.read_u32()?;
            }
            if reader.version.ge_tuple2(2018, 3) {
                let _prio = reader.read_i32()?;
            }
            let _lm_idx = reader.read_u16()?;
            let _lm_idx_dyn = reader.read_u16()?;
        }

        if reader.version.ge_major(3) {
            let _lm_tiling = reader.read_vec4()?;
        }
        if reader.version.ge_major(5) {
            let _lm_tiling_dyn = reader.read_vec4()?;
        }

        let mat_cnt = reader.read_checked_count(4)?;
        let mut materials = Vec::with_capacity(mat_cnt);
        for _ in 0..mat_cnt {
            materials.push(PPtr::read(reader)?);
        }

        let mut static_batch_info = StaticBatchInfo::default();
        let mut subset_indices = Vec::new();
        if reader.version.lt_tuple2(2, 1) {
            return Ok(Self {
                game_object: base.game_object,
                materials,
                static_batch_info,
                subset_indices,
            });
        }

        if reader.version.lt_major(3) {
            let lm_tiling = reader.read_vec4()?;
            if lm_tiling.w > 0.0 && reader.remaining() >= 12 {
                let _extra = reader.read_vec3()?;
            }
        } else {
            if reader.version.ge_tuple2(5, 5) {
                static_batch_info = StaticBatchInfo {
                    first_sub_mesh: reader.read_u16()?,
                    sub_mesh_count: reader.read_u16()?,
                };
            } else {
                subset_indices = reader.read_u32_array()?;
            }
            let _static_batch_root = PPtr::read(reader)?;
        }

        if reader.version.ge_tuple2(5, 4) {
            let _probe_anchor = PPtr::read(reader)?;
            let _light_probe_vol = PPtr::read(reader)?;
        } else if reader.version.ge_tuple2(3, 5) {
            let _use_light_probes = reader.read_bool()?;
            reader.align4();
            if reader.version.ge_major(5) {
                let _refl = reader.read_i32()?;
            }
            let _light_probe_anchor = PPtr::read(reader)?;
        }

        if reader.version.ge_tuple2(4, 3) {
            if reader.version.eq_tuple2(4, 3)
                || (reader.version.eq_tuple3(5, 6, 0) && reader.version.is_beta())
                || (reader.version.eq_tuple3(5, 6, 0) && reader.version.build < 3)
            {
                let _sorting_layer = reader.read_i16()?;
            } else {
                let _sorting_layer_id = reader.read_i32()?;
            }
            if reader.version.gt_tuple3(5, 6, 0)
                || (reader.version.ge_tuple4(5, 6, 0, 3) && !reader.version.is_beta())
            {
                let _sorting_layer = reader.read_i16()?;
            }
            let _sorting_order = reader.read_i16()?;
            reader.align4();
        }
        if reader.version.ge_tuple2(6000, 3) {
            let _mask_interaction = reader.read_i32()?;
        }

        Ok(Self {
            game_object: base.game_object,
            materials,
            static_batch_info,
            subset_indices,
        })
    }

    pub fn from_json(v: &serde_json::Value) -> Self {
        let game_object = v.get("m_GameObject").map(PPtr::from_json).unwrap_or_default();
        let materials = v
            .get("m_Materials")
            .and_then(|x| x.as_array())
            .map(|a| a.iter().map(PPtr::from_json).collect())
            .unwrap_or_default();
        let static_batch_info = v
            .get("m_StaticBatchInfo")
            .map(|sb| StaticBatchInfo {
                first_sub_mesh: sb.get("firstSubMesh").and_then(|x| x.as_u64()).unwrap_or(0) as u16,
                sub_mesh_count: sb.get("subMeshCount").and_then(|x| x.as_u64()).unwrap_or(0) as u16,
            })
            .unwrap_or_default();
        let subset_indices = v
            .get("m_SubsetIndices")
            .and_then(|x| x.as_array())
            .map(|a| a.iter().filter_map(|x| x.as_u64().map(|n| n as u32)).collect())
            .unwrap_or_default();
        Self {
            game_object,
            materials,
            static_batch_info,
            subset_indices,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MeshRenderer {
    pub renderer: RendererData,
}

impl MeshRenderer {
    pub fn read(reader: &mut ObjectReader, parse_by_typetree: bool) -> Result<Self> {
        if parse_by_typetree {
            if let Some(tt) = reader
                .serialized_type
                .as_ref()
                .and_then(|s| s.type_tree.clone())
            {
                reader.reset();
                if let Ok(val) = read_type_value(&tt, &mut reader.reader, &reader.version) {
                    return Ok(Self {
                        renderer: RendererData::from_json(&val),
                    });
                }
            }
        }
        Ok(Self {
            renderer: RendererData::read(reader)?,
        })
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SkinnedMeshRenderer {
    pub renderer: RendererData,
    pub mesh: PPtr,
    pub bones: Vec<PPtr>,
    pub blend_shape_weights: Vec<f32>,
}

impl SkinnedMeshRenderer {
    pub fn read(reader: &mut ObjectReader, parse_by_typetree: bool) -> Result<Self> {
        if parse_by_typetree {
            if let Some(tt) = reader
                .serialized_type
                .as_ref()
                .and_then(|s| s.type_tree.clone())
            {
                reader.reset();
                if let Ok(val) = read_type_value(&tt, &mut reader.reader, &reader.version) {
                    let renderer = RendererData::from_json(&val);
                    let mesh = val
                        .get("m_Mesh")
                        .or_else(|| val.get("m_LodMesh"))
                        .map(PPtr::from_json)
                        .unwrap_or_default();
                    let bones = val
                        .get("m_Bones")
                        .and_then(|x| x.as_array())
                        .map(|a| a.iter().map(PPtr::from_json).collect())
                        .unwrap_or_default();
                    let blend_shape_weights = val
                        .get("m_BlendShapeWeights")
                        .and_then(|x| x.as_array())
                        .map(|a| a.iter().filter_map(|x| x.as_f64().map(|f| f as f32)).collect())
                        .unwrap_or_default();
                    return Ok(Self {
                        renderer,
                        mesh,
                        bones,
                        blend_shape_weights,
                    });
                }
            }
        }

        if reader.version.lt_tuple2(2, 1) {
            // SkinnedMeshFilter legacy layout
            reader.reset();
            let game_object = PPtr::read(reader)?;
            let mut materials = Vec::new();
            if reader.version.eq_tuple2(2, 0) {
                let _ = reader.read_bool()?;
                let _ = reader.read_bool()?;
                let _ = reader.read_bool()?;
                let mat_cnt = reader.read_checked_count(4)?;
                for _ in 0..mat_cnt {
                    materials.push(PPtr::read(reader)?);
                }
            }
            if reader.version.ge_tuple2(1, 5) {
                let _ = reader.read_bool()?;
                let _ = reader.read_i32()?;
                let _ = reader.read_bool()?;
                let _anim = PPtr::read(reader)?;
            }
            let bone_cnt = reader.read_checked_count(4)?;
            let mut bones = Vec::with_capacity(bone_cnt);
            for _ in 0..bone_cnt {
                bones.push(PPtr::read(reader)?);
            }
            let mesh = PPtr::read(reader)?;
            return Ok(Self {
                renderer: RendererData {
                    game_object,
                    materials,
                    ..Default::default()
                },
                mesh,
                bones,
                blend_shape_weights: Vec::new(),
            });
        }

        let renderer = RendererData::read(reader)?;
        let _quality = reader.read_i32()?;
        let _update_offscreen = reader.read_bool()?;
        let _skin_normals = reader.read_bool()?;
        reader.align4();
        if reader.version.lt_tuple2(2, 6) {
            let _disable_anim = PPtr::read(reader)?;
        }
        let mesh = PPtr::read(reader)?;
        let bone_cnt = reader.read_checked_count(4)?;
        let mut bones = Vec::with_capacity(bone_cnt);
        for _ in 0..bone_cnt {
            bones.push(PPtr::read(reader)?);
        }
        let blend_shape_weights = if reader.version.ge_tuple2(4, 3) {
            reader.read_f32_array()?
        } else {
            Vec::new()
        };
        Ok(Self {
            renderer,
            mesh,
            bones,
            blend_shape_weights,
        })
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UnityTexEnv {
    pub texture: PPtr,
    pub scale: Vector2,
    pub offset: Vector2,
}

impl UnityTexEnv {
    pub fn read(reader: &mut ObjectReader) -> Result<Self> {
        let texture = PPtr::read(reader)?;
        if reader.version.lt_tuple2(1, 5) {
            let off = reader.read_vec3()?;
            let scl = reader.read_vec3()?;
            reader.skip(20)?; // 3*i32 + f32 + i32
            Ok(Self {
                texture,
                scale: Vector2::new(scl.x, scl.y),
                offset: Vector2::new(off.x, off.y),
            })
        } else if reader.version.lt_tuple2(2, 1) {
            let scl = reader.read_vec3()?;
            let off = reader.read_vec3()?;
            Ok(Self {
                texture,
                scale: Vector2::new(scl.x, scl.y),
                offset: Vector2::new(off.x, off.y),
            })
        } else {
            let scale = reader.read_vec2()?;
            let offset = reader.read_vec2()?;
            Ok(Self {
                texture,
                scale,
                offset,
            })
        }
    }

    pub fn from_json(v: &serde_json::Value) -> Self {
        let texture = v.get("m_Texture").map(PPtr::from_json).unwrap_or_default();
        let read_v2 = |k: &str| {
            v.get(k)
                .map(|o| {
                    Vector2::new(
                        o.get("x").and_then(|n| n.as_f64()).unwrap_or(0.0) as f32,
                        o.get("y").and_then(|n| n.as_f64()).unwrap_or(0.0) as f32,
                    )
                })
                .unwrap_or(Vector2::ZERO)
        };
        Self {
            texture,
            scale: read_v2("m_Scale"),
            offset: read_v2("m_Offset"),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UnityPropertySheet {
    pub tex_envs: Vec<(String, UnityTexEnv)>,
    pub ints: Vec<(String, i32)>,
    pub floats: Vec<(String, f32)>,
    pub colors: Vec<(String, Color)>,
}

impl UnityPropertySheet {
    pub fn read(reader: &mut ObjectReader) -> Result<Self> {
        let tex_cnt = reader.read_checked_count(4)?;
        let mut tex_envs = Vec::with_capacity(tex_cnt);
        for _ in 0..tex_cnt {
            let k = reader.read_aligned_string()?;
            let v = UnityTexEnv::read(reader)?;
            tex_envs.push((k, v));
        }

        let mut ints = Vec::new();
        if reader.version.ge_major(2021) {
            let cnt = reader.read_checked_count(8)?;
            ints.reserve(cnt);
            for _ in 0..cnt {
                let k = reader.read_aligned_string()?;
                let v = reader.read_i32()?;
                ints.push((k, v));
            }
        }

        let flt_cnt = reader.read_checked_count(8)?;
        let mut floats = Vec::with_capacity(flt_cnt);
        for _ in 0..flt_cnt {
            let k = reader.read_aligned_string()?;
            let v = reader.read_f32()?;
            floats.push((k, v));
        }

        let col_cnt = reader.read_checked_count(20)?;
        let mut colors = Vec::with_capacity(col_cnt);
        for _ in 0..col_cnt {
            let k = reader.read_aligned_string()?;
            let v = reader.read_color4()?;
            colors.push((k, v));
        }

        Ok(Self {
            tex_envs,
            ints,
            floats,
            colors,
        })
    }

    pub fn from_json(v: &serde_json::Value) -> Self {
        let mut out = Self::default();
        if let Some(arr) = v.get("m_TexEnvs").and_then(|x| x.as_array()) {
            for entry in arr {
                if let (Some(k), Some(val)) = (
                    entry.get("Key").and_then(|x| x.as_str()),
                    entry.get("Value"),
                ) {
                    out.tex_envs.push((k.to_string(), UnityTexEnv::from_json(val)));
                }
            }
        }
        if let Some(arr) = v.get("m_Ints").and_then(|x| x.as_array()) {
            for entry in arr {
                if let (Some(k), Some(val)) = (
                    entry.get("Key").and_then(|x| x.as_str()),
                    entry.get("Value").and_then(|x| x.as_i64()),
                ) {
                    out.ints.push((k.to_string(), val as i32));
                }
            }
        }
        if let Some(arr) = v.get("m_Floats").and_then(|x| x.as_array()) {
            for entry in arr {
                if let (Some(k), Some(val)) = (
                    entry.get("Key").and_then(|x| x.as_str()),
                    entry.get("Value").and_then(|x| x.as_f64()),
                ) {
                    out.floats.push((k.to_string(), val as f32));
                }
            }
        }
        if let Some(arr) = v.get("m_Colors").and_then(|x| x.as_array()) {
            for entry in arr {
                if let (Some(k), Some(val)) = (
                    entry.get("Key").and_then(|x| x.as_str()),
                    entry.get("Value"),
                ) {
                    out.colors.push((
                        k.to_string(),
                        Color::new(
                            val.get("r").and_then(|n| n.as_f64()).unwrap_or(0.0) as f32,
                            val.get("g").and_then(|n| n.as_f64()).unwrap_or(0.0) as f32,
                            val.get("b").and_then(|n| n.as_f64()).unwrap_or(0.0) as f32,
                            val.get("a").and_then(|n| n.as_f64()).unwrap_or(1.0) as f32,
                        ),
                    ));
                }
            }
        }
        out
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Material {
    pub name: String,
    pub shader: PPtr,
    pub saved_properties: UnityPropertySheet,
}

impl Material {
    pub fn read(reader: &mut ObjectReader, parse_by_typetree: bool) -> Result<Self> {
        if parse_by_typetree {
            if let Some(tt) = reader
                .serialized_type
                .as_ref()
                .and_then(|s| s.type_tree.clone())
            {
                reader.reset();
                if let Ok(val) = read_type_value(&tt, &mut reader.reader, &reader.version) {
                    return Ok(Self {
                        name: val
                            .get("m_Name")
                            .and_then(|x| x.as_str())
                            .unwrap_or_default()
                            .to_string(),
                        shader: val.get("m_Shader").map(PPtr::from_json).unwrap_or_default(),
                        saved_properties: val
                            .get("m_SavedProperties")
                            .map(UnityPropertySheet::from_json)
                            .unwrap_or_default(),
                    });
                }
            }
        }

        let base = NamedObjectBase::read(reader)?;
        let shader = PPtr::read(reader)?;
        if reader.version.eq_major(4) && reader.version.minor >= 1 {
            let _kw = reader.read_string_array()?;
        }
        if reader.version.ge_tuple3(2021, 2, 18) {
            let _valid_kw = reader.read_string_array()?;
            let _invalid_kw = reader.read_string_array()?;
        } else if reader.version.ge_major(5) {
            let _kw = reader.read_aligned_string()?;
        }
        if reader.version.ge_major(5) {
            let _lightmap_flags = reader.read_u32()?;
        }
        if reader.version.ge_tuple2(5, 6) {
            let _instancing = reader.read_bool()?;
            reader.align4();
        }
        if reader.version.ge_tuple2(4, 3) {
            let _render_queue = reader.read_i32()?;
        }
        if reader.version.ge_tuple2(5, 1) {
            let cnt = reader.read_checked_count(8)?;
            for _ in 0..cnt {
                let _k = reader.read_aligned_string()?;
                let _v = reader.read_aligned_string()?;
            }
        }
        if reader.version.ge_tuple2(5, 6) {
            let _disabled_passes = reader.read_string_array()?;
        }
        let saved_properties = UnityPropertySheet::read(reader)?;

        Ok(Self {
            name: base.name,
            shader,
            saved_properties,
        })
    }
}
