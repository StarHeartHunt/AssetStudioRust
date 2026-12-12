use crate::classes::base::NamedObjectBase;
use crate::classes::PPtr;
use crate::error::Result;
use crate::serialized::ObjectReader;
use crate::unity_version::UnityVersion;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SerializedProperty {
    pub name: String,
    pub description: String,
    pub attributes: Vec<String>,
    pub prop_type: i32,
    pub flags: u32,
    pub def_value: [f32; 4],
    pub def_texture_name: String,
    pub def_texture_dim: i32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct FloatVal {
    pub val: f32,
    pub name: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct VecVal {
    pub x: FloatVal,
    pub y: FloatVal,
    pub z: FloatVal,
    pub w: FloatVal,
    pub name: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SerializedShaderRTBlendState {
    pub src_blend: FloatVal,
    pub dest_blend: FloatVal,
    pub src_blend_alpha: FloatVal,
    pub dest_blend_alpha: FloatVal,
    pub blend_op: FloatVal,
    pub blend_op_alpha: FloatVal,
    pub col_mask: FloatVal,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SerializedStencilOp {
    pub pass: FloatVal,
    pub fail: FloatVal,
    pub z_fail: FloatVal,
    pub comp: FloatVal,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SerializedShaderState {
    pub name: String,
    pub rt_blend: Vec<SerializedShaderRTBlendState>,
    pub rt_separate_blend: bool,
    pub z_clip: Option<FloatVal>,
    pub z_test: FloatVal,
    pub z_write: FloatVal,
    pub culling: FloatVal,
    pub conservative: Option<FloatVal>,
    pub offset_factor: FloatVal,
    pub offset_units: FloatVal,
    pub alpha_to_mask: FloatVal,
    pub stencil_op: SerializedStencilOp,
    pub stencil_op_front: SerializedStencilOp,
    pub stencil_op_back: SerializedStencilOp,
    pub stencil_read_mask: FloatVal,
    pub stencil_write_mask: FloatVal,
    pub stencil_ref: FloatVal,
    pub fog_start: FloatVal,
    pub fog_end: FloatVal,
    pub fog_density: FloatVal,
    pub fog_color: VecVal,
    pub fog_mode: i32,
    pub gpu_program_id: i32,
    pub tags: Vec<(String, String)>,
    pub lod: i32,
    pub lighting: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SerializedSubProgram {
    pub blob_index: u32,
    pub shader_hardware_tier: i8,
    pub gpu_program_type: i8,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SerializedProgram {
    pub sub_programs: Vec<SerializedSubProgram>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SerializedPass {
    pub name_indices: Vec<(String, i32)>,
    pub pass_type: i32,
    pub state: SerializedShaderState,
    pub program_mask: u32,
    pub prog_vertex: SerializedProgram,
    pub prog_fragment: SerializedProgram,
    pub prog_geometry: SerializedProgram,
    pub prog_hull: SerializedProgram,
    pub prog_domain: SerializedProgram,
    pub prog_ray_tracing: Option<SerializedProgram>,
    pub use_name: String,
    pub name: String,
    pub texture_name: String,
    pub tags: Vec<(String, String)>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SerializedSubShader {
    pub passes: Vec<SerializedPass>,
    pub tags: Vec<(String, String)>,
    pub lod: i32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SerializedShader {
    pub prop_info: Vec<SerializedProperty>,
    pub sub_shaders: Vec<SerializedSubShader>,
    pub keyword_names: Vec<String>,
    pub name: String,
    pub custom_editor_name: String,
    pub fallback_name: String,
    pub dependencies: Vec<(String, String)>,
    pub disable_no_subshaders_message: bool,
}

#[derive(Debug, Clone)]
pub struct Shader {
    pub name: String,
    pub script: Vec<u8>,
    pub path_name: String,
    pub decompressed_size: u32,
    pub sub_program_blob: Vec<u8>,
    pub parsed_form: Option<SerializedShader>,
    pub platforms: Vec<u32>,
    pub offsets: Vec<Vec<u32>>,
    pub compressed_lengths: Vec<Vec<u32>>,
    pub decompressed_lengths: Vec<Vec<u32>>,
    pub compressed_blob: Vec<u8>,
    pub version: UnityVersion,
}

fn read_float_val(r: &mut ObjectReader) -> Result<FloatVal> {
    Ok(FloatVal {
        val: r.read_f32()?,
        name: r.read_aligned_string()?,
    })
}

fn read_vec_val(r: &mut ObjectReader) -> Result<VecVal> {
    Ok(VecVal {
        x: read_float_val(r)?,
        y: read_float_val(r)?,
        z: read_float_val(r)?,
        w: read_float_val(r)?,
        name: r.read_aligned_string()?,
    })
}

fn read_stencil_op(r: &mut ObjectReader) -> Result<SerializedStencilOp> {
    Ok(SerializedStencilOp {
        pass: read_float_val(r)?,
        fail: read_float_val(r)?,
        z_fail: read_float_val(r)?,
        comp: read_float_val(r)?,
    })
}

fn read_tag_map(r: &mut ObjectReader) -> Result<Vec<(String, String)>> {
    let cnt = r.read_checked_count(8)?;
    let mut out = Vec::with_capacity(cnt);
    for _ in 0..cnt {
        out.push((r.read_aligned_string()?, r.read_aligned_string()?));
    }
    Ok(out)
}

fn skip_program_parameters(r: &mut ObjectReader) -> Result<()> {
    let vec_cnt = r.read_checked_count(16)?;
    r.skip((vec_cnt * 16) as u64)?;
    let mat_cnt = r.read_checked_count(16)?;
    r.skip((mat_cnt * 16) as u64)?;
    let tex_cnt = r.read_checked_count(12)?;
    for _ in 0..tex_cnt {
        r.skip(12)?; // 3*i32
        if r.version.ge_tuple2(2017, 3) {
            let _ms = r.read_bool()?;
        }
        let _dim = r.read_i8()?;
        r.align4();
    }
    let buf_cnt = r.read_checked_count(8)?;
    for _ in 0..buf_cnt {
        r.skip(8)?;
        if r.version.ge_major(2020) {
            let _arr_sz = r.read_i32()?;
        }
    }
    let cb_cnt = r.read_checked_count(16)?;
    for _ in 0..cb_cnt {
        let _name_idx = r.read_i32()?;
        let mp = r.read_checked_count(16)?;
        r.skip((mp * 16) as u64)?;
        let vp = r.read_checked_count(16)?;
        r.skip((vp * 16) as u64)?;
        if r.version.ge_tuple2(2017, 3) {
            let sp = r.read_checked_count(16)?;
            for _ in 0..sp {
                r.skip(16)?; // 4*i32
                let svp = r.read_checked_count(16)?;
                r.skip((svp * 16) as u64)?;
                let smp = r.read_checked_count(16)?;
                r.skip((smp * 16) as u64)?;
            }
        }
        let _sz = r.read_i32()?;
        if r.version.in_range_3_1((2020, 3, 2), 2021) || r.version.ge_tuple3(2021, 1, 4) {
            let _partial = r.read_bool()?;
            r.align4();
        }
    }
    let cbb_cnt = r.read_checked_count(8)?;
    for _ in 0..cbb_cnt {
        r.skip(8)?;
        if r.version.ge_major(2020) {
            let _arr_sz = r.read_i32()?;
        }
    }
    let uav_cnt = r.read_checked_count(12)?;
    r.skip((uav_cnt * 12) as u64)?;
    if r.version.ge_major(2017) {
        let samp_cnt = r.read_checked_count(8)?;
        r.skip((samp_cnt * 8) as u64)?;
    }
    Ok(())
}

fn read_serialized_program(r: &mut ObjectReader) -> Result<SerializedProgram> {
    let sp_cnt = r.read_checked_count(4)?;
    let mut sub_programs = Vec::with_capacity(sp_cnt);
    for _ in 0..sp_cnt {
        let blob_index = r.read_u32()?;
        // ParserBindChannels
        let ch_cnt = r.read_checked_count(2)?;
        r.skip((ch_cnt * 2) as u64)?;
        r.align4();
        let _src_map = r.read_u32()?;

        if r.version.ge_major(2019) && r.version.lt_tuple2(2021, 2) {
            let _gkw = r.read_u16_array()?;
            r.align4();
            let _lkw = r.read_u16_array()?;
            r.align4();
        } else {
            let _kw = r.read_u16_array()?;
            if r.version.ge_major(2017) {
                r.align4();
            }
        }

        let shader_hardware_tier = r.read_i8()?;
        let gpu_program_type = r.read_i8()?;
        r.align4();

        skip_program_parameters(r)?;
        if r.version.ge_tuple2(2017, 2) {
            if r.version.ge_major(2021) {
                let _req = r.read_i64()?;
            } else {
                let _req = r.read_i32()?;
            }
        }
        sub_programs.push(SerializedSubProgram {
            blob_index,
            shader_hardware_tier,
            gpu_program_type,
        });
    }
    if r.version.in_range_3_1((2020, 3, 2), 2021) || r.version.ge_tuple3(2021, 1, 1) {
        skip_program_parameters(r)?;
    }
    if r.version.ge_tuple2(2022, 1) {
        let _mask = r.read_u16_array()?;
        r.align4();
    }
    Ok(SerializedProgram { sub_programs })
}

fn read_serialized_pass(r: &mut ObjectReader) -> Result<SerializedPass> {
    if r.version.ge_tuple2(2020, 2) {
        let hash_cnt = r.read_checked_count(16)?;
        r.skip((hash_cnt * 16) as u64)?;
        r.align4();
        let _platforms = r.read_byte_array()?;
        r.align4();
        if r.version.le_tuple2(2021, 1) {
            let _lkm = r.read_u16_array()?;
            r.align4();
            let _gkm = r.read_u16_array()?;
            r.align4();
        }
    }
    let ni_cnt = r.read_checked_count(8)?;
    let mut name_indices = Vec::with_capacity(ni_cnt);
    for _ in 0..ni_cnt {
        name_indices.push((r.read_aligned_string()?, r.read_i32()?));
    }
    let pass_type = r.read_i32()?;

    let state_name = r.read_aligned_string()?;
    let mut rt_blend = Vec::with_capacity(8);
    for _ in 0..8 {
        rt_blend.push(SerializedShaderRTBlendState {
            src_blend: read_float_val(r)?,
            dest_blend: read_float_val(r)?,
            src_blend_alpha: read_float_val(r)?,
            dest_blend_alpha: read_float_val(r)?,
            blend_op: read_float_val(r)?,
            blend_op_alpha: read_float_val(r)?,
            col_mask: read_float_val(r)?,
        });
    }
    let rt_separate_blend = r.read_bool()?;
    r.align4();
    let z_clip = if r.version.ge_tuple2(2017, 2) {
        Some(read_float_val(r)?)
    } else {
        None
    };
    let z_test = read_float_val(r)?;
    let z_write = read_float_val(r)?;
    let culling = read_float_val(r)?;
    let conservative = if r.version.ge_major(2020) {
        Some(read_float_val(r)?)
    } else {
        None
    };
    let offset_factor = read_float_val(r)?;
    let offset_units = read_float_val(r)?;
    let alpha_to_mask = read_float_val(r)?;
    let stencil_op = read_stencil_op(r)?;
    let stencil_op_front = read_stencil_op(r)?;
    let stencil_op_back = read_stencil_op(r)?;
    let stencil_read_mask = read_float_val(r)?;
    let stencil_write_mask = read_float_val(r)?;
    let stencil_ref = read_float_val(r)?;
    let fog_start = read_float_val(r)?;
    let fog_end = read_float_val(r)?;
    let fog_density = read_float_val(r)?;
    let fog_color = read_vec_val(r)?;
    let fog_mode = r.read_i32()?;
    let gpu_program_id = r.read_i32()?;
    let state_tags = read_tag_map(r)?;
    let state_lod = r.read_i32()?;
    let lighting = r.read_bool()?;
    r.align4();

    let state = SerializedShaderState {
        name: state_name,
        rt_blend,
        rt_separate_blend,
        z_clip,
        z_test,
        z_write,
        culling,
        conservative,
        offset_factor,
        offset_units,
        alpha_to_mask,
        stencil_op,
        stencil_op_front,
        stencil_op_back,
        stencil_read_mask,
        stencil_write_mask,
        stencil_ref,
        fog_start,
        fog_end,
        fog_density,
        fog_color,
        fog_mode,
        gpu_program_id,
        tags: state_tags,
        lod: state_lod,
        lighting,
    };

    let program_mask = r.read_u32()?;
    let prog_vertex = read_serialized_program(r)?;
    let prog_fragment = read_serialized_program(r)?;
    let prog_geometry = read_serialized_program(r)?;
    let prog_hull = read_serialized_program(r)?;
    let prog_domain = read_serialized_program(r)?;
    let prog_ray_tracing = if r.version.ge_tuple2(2019, 3) {
        Some(read_serialized_program(r)?)
    } else {
        None
    };

    let _has_inst = r.read_bool()?;
    if r.version.ge_major(2018) {
        let _has_proc = r.read_bool()?;
    }
    r.align4();
    let use_name = r.read_aligned_string()?;
    let name = r.read_aligned_string()?;
    let texture_name = r.read_aligned_string()?;
    let tags = read_tag_map(r)?;
    if r.version.eq_major(2021) && r.version.minor >= 2 {
        let _mask = r.read_u16_array()?;
        r.align4();
    }

    Ok(SerializedPass {
        name_indices,
        pass_type,
        state,
        program_mask,
        prog_vertex,
        prog_fragment,
        prog_geometry,
        prog_hull,
        prog_domain,
        prog_ray_tracing,
        use_name,
        name,
        texture_name,
        tags,
    })
}

impl Shader {
    pub fn read(reader: &mut ObjectReader) -> Result<Self> {
        let base = NamedObjectBase::read(reader)?;
        if reader.version.lt_tuple2(5, 5) {
            let script = reader.read_byte_array()?;
            reader.align4();
            let path_name = reader.read_aligned_string()?;
            let (decompressed_size, sub_program_blob) =
                if reader.version.eq_major(5) && reader.version.minor >= 3 {
                    (reader.read_u32()?, reader.read_byte_array()?)
                } else {
                    (0, Vec::new())
                };
            return Ok(Self {
                name: base.name,
                script,
                path_name,
                decompressed_size,
                sub_program_blob,
                parsed_form: None,
                platforms: Vec::new(),
                offsets: Vec::new(),
                compressed_lengths: Vec::new(),
                decompressed_lengths: Vec::new(),
                compressed_blob: Vec::new(),
                version: reader.version.clone(),
            });
        }

        // 5.5+ SerializedShader
        let prop_cnt = reader.read_checked_count(4)?;
        let mut prop_info = Vec::with_capacity(prop_cnt);
        for _ in 0..prop_cnt {
            let name = reader.read_aligned_string()?;
            let description = reader.read_aligned_string()?;
            let attributes = reader.read_string_array()?;
            let prop_type = reader.read_i32()?;
            let flags = reader.read_u32()?;
            let def_value = [
                reader.read_f32()?,
                reader.read_f32()?,
                reader.read_f32()?,
                reader.read_f32()?,
            ];
            let def_texture_name = reader.read_aligned_string()?;
            let def_texture_dim = reader.read_i32()?;
            prop_info.push(SerializedProperty {
                name,
                description,
                attributes,
                prop_type,
                flags,
                def_value,
                def_texture_name,
                def_texture_dim,
            });
        }

        let ss_cnt = reader.read_checked_count(4)?;
        let mut sub_shaders = Vec::with_capacity(ss_cnt);
        for _ in 0..ss_cnt {
            let p_cnt = reader.read_checked_count(4)?;
            let mut passes = Vec::with_capacity(p_cnt);
            for _ in 0..p_cnt {
                passes.push(read_serialized_pass(reader)?);
            }
            let tags = read_tag_map(reader)?;
            let lod = reader.read_i32()?;
            sub_shaders.push(SerializedSubShader { passes, tags, lod });
        }

        let mut keyword_names = Vec::new();
        if reader.version.ge_tuple2(2021, 2) {
            keyword_names = reader.read_string_array()?;
            let _kw_flags = reader.read_byte_array()?;
            reader.align4();
        }

        let pf_name = reader.read_aligned_string()?;
        let custom_editor_name = reader.read_aligned_string()?;
        let fallback_name = reader.read_aligned_string()?;
        let dep_cnt = reader.read_checked_count(8)?;
        let mut dependencies = Vec::with_capacity(dep_cnt);
        for _ in 0..dep_cnt {
            dependencies.push((reader.read_aligned_string()?, reader.read_aligned_string()?));
        }
        if reader.version.ge_major(2021) {
            let ce_cnt = reader.read_checked_count(8)?;
            for _ in 0..ce_cnt {
                let _ = reader.read_aligned_string()?;
                let _ = reader.read_aligned_string()?;
            }
        }
        let disable_no_subshaders_message = reader.read_bool()?;
        reader.align4();

        let platforms = reader.read_u32_array()?;
        let (offsets, compressed_lengths, decompressed_lengths) =
            if reader.version.ge_tuple2(2019, 3) {
                (
                    reader.read_u32_array_array()?,
                    reader.read_u32_array_array()?,
                    reader.read_u32_array_array()?,
                )
            } else {
                (
                    reader.read_u32_array()?.into_iter().map(|x| vec![x]).collect(),
                    reader.read_u32_array()?.into_iter().map(|x| vec![x]).collect(),
                    reader.read_u32_array()?.into_iter().map(|x| vec![x]).collect(),
                )
            };

        let compressed_blob = reader.read_byte_array()?;
        reader.align4();

        // Skip trailing dependencies/non-modifiable textures if present
        if reader.remaining() >= 4 {
            if let Ok(d_cnt) = reader.read_checked_count(4) {
                for _ in 0..d_cnt {
                    let _ = PPtr::read(reader);
                }
            }
        }

        let parsed_form = SerializedShader {
            prop_info,
            sub_shaders,
            keyword_names,
            name: pf_name,
            custom_editor_name,
            fallback_name,
            dependencies,
            disable_no_subshaders_message,
        };

        Ok(Self {
            name: base.name,
            script: Vec::new(),
            path_name: String::new(),
            decompressed_size: 0,
            sub_program_blob: Vec::new(),
            parsed_form: Some(parsed_form),
            platforms,
            offsets,
            compressed_lengths,
            decompressed_lengths,
            compressed_blob,
            version: reader.version.clone(),
        })
    }

    pub fn display_name(&self) -> &str {
        if let Some(pf) = &self.parsed_form {
            if !pf.name.is_empty() {
                return &pf.name;
            }
        }
        &self.name
    }
}
