use crate::class_id::ClassIDType;
use crate::classes::base::NamedObjectBase;
use crate::classes::container::StreamingInfo;
use crate::classes::packed::{PackedFloatVector, PackedIntVector};
use crate::error::{AssetStudioError, Result};
use crate::io::EndianType;
use crate::io::resource_reader::{ResourceData, ResourceRegistry};
use crate::math::{AABB, Matrix4x4, Vector3};
use crate::options::TuanjieMeshParsingMode;
use crate::serialized::ObjectReader;
use crate::unity_version::UnityVersion;
use half::f16;
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[repr(i32)]
pub enum GfxPrimitiveType {
    Triangles = 0,
    TriangleStrip = 1,
    Quads = 2,
    Lines = 3,
    LineStrip = 4,
    Points = 5,
}

impl GfxPrimitiveType {
    pub fn from_i32(v: i32) -> Self {
        match v {
            0 => Self::Triangles,
            1 => Self::TriangleStrip,
            2 => Self::Quads,
            3 => Self::Lines,
            4 => Self::LineStrip,
            5 => Self::Points,
            _ => Self::Triangles,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SubMesh {
    pub first_byte: u32,
    pub index_count: u32,
    pub topology: i32,
    pub triangle_count: u32,
    pub base_vertex: u32,
    pub first_vertex: u32,
    pub vertex_count: u32,
    pub local_aabb: AABB,
}

impl SubMesh {
    pub fn read(reader: &mut ObjectReader) -> Result<Self> {
        let first_byte = reader.read_u32()?;
        let index_count = reader.read_u32()?;
        let topology = reader.read_i32()?;
        let triangle_count = if reader.version.lt_major(4) {
            reader.read_u32()?
        } else {
            0
        };
        let base_vertex = if reader.version.ge_tuple2(2017, 3) {
            reader.read_u32()?
        } else {
            0
        };
        let (first_vertex, vertex_count, local_aabb) = if reader.version.ge_major(3) {
            (reader.read_u32()?, reader.read_u32()?, reader.read_aabb()?)
        } else {
            (0, 0, AABB::default())
        };
        Ok(Self {
            first_byte,
            index_count,
            topology,
            triangle_count,
            base_vertex,
            first_vertex,
            vertex_count,
            local_aabb,
        })
    }
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub struct BoneWeights4 {
    pub weight: [f32; 4],
    pub bone_index: [i32; 4],
}

impl BoneWeights4 {
    pub fn read(reader: &mut ObjectReader) -> Result<Self> {
        let weight = [
            reader.read_f32()?,
            reader.read_f32()?,
            reader.read_f32()?,
            reader.read_f32()?,
        ];
        let bone_index = [
            reader.read_i32()?,
            reader.read_i32()?,
            reader.read_i32()?,
            reader.read_i32()?,
        ];
        Ok(Self { weight, bone_index })
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BlendShapeVertex {
    pub vertex: Vector3,
    pub normal: Vector3,
    pub tangent: Vector3,
    pub index: u32,
}

impl BlendShapeVertex {
    pub fn read(reader: &mut ObjectReader) -> Result<Self> {
        Ok(Self {
            vertex: reader.read_vec3()?,
            normal: reader.read_vec3()?,
            tangent: reader.read_vec3()?,
            index: reader.read_u32()?,
        })
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MeshBlendShape {
    pub name: String,
    pub first_vertex: u32,
    pub vertex_count: u32,
    pub has_normals: bool,
    pub has_tangents: bool,
}

impl MeshBlendShape {
    pub fn read(reader: &mut ObjectReader) -> Result<Self> {
        let name = if reader.version.lt_tuple2(4, 3) {
            reader.read_aligned_string()?
        } else {
            String::new()
        };
        let first_vertex = reader.read_u32()?;
        let vertex_count = reader.read_u32()?;
        if reader.version.lt_tuple2(4, 3) {
            let _aabb_min_delta = reader.read_vec3()?;
            let _aabb_max_delta = reader.read_vec3()?;
        }
        let has_normals = reader.read_bool()?;
        let has_tangents = reader.read_bool()?;
        if reader.version.ge_tuple2(4, 3) {
            reader.align4();
        }
        Ok(Self {
            name,
            first_vertex,
            vertex_count,
            has_normals,
            has_tangents,
        })
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MeshBlendShapeChannel {
    pub name: String,
    pub name_hash: u32,
    pub frame_index: i32,
    pub frame_count: i32,
}

impl MeshBlendShapeChannel {
    pub fn read(reader: &mut ObjectReader) -> Result<Self> {
        Ok(Self {
            name: reader.read_aligned_string()?,
            name_hash: reader.read_u32()?,
            frame_index: reader.read_i32()?,
            frame_count: reader.read_i32()?,
        })
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BlendShapeData {
    pub vertices: Vec<BlendShapeVertex>,
    pub shapes: Vec<MeshBlendShape>,
    pub channels: Vec<MeshBlendShapeChannel>,
    pub full_weights: Vec<f32>,
}

impl BlendShapeData {
    pub fn read(reader: &mut ObjectReader) -> Result<Self> {
        if reader.version.ge_tuple2(4, 3) {
            let v_cnt = reader.read_checked_count(40)?;
            let mut vertices = Vec::with_capacity(v_cnt);
            for _ in 0..v_cnt {
                vertices.push(BlendShapeVertex::read(reader)?);
            }
            let s_cnt = reader.read_checked_count(12)?;
            let mut shapes = Vec::with_capacity(s_cnt);
            for _ in 0..s_cnt {
                shapes.push(MeshBlendShape::read(reader)?);
            }
            let c_cnt = reader.read_checked_count(16)?;
            let mut channels = Vec::with_capacity(c_cnt);
            for _ in 0..c_cnt {
                channels.push(MeshBlendShapeChannel::read(reader)?);
            }
            let full_weights = reader.read_f32_array()?;
            Ok(Self {
                vertices,
                shapes,
                channels,
                full_weights,
            })
        } else {
            let s_cnt = reader.read_checked_count(16)?;
            let mut shapes = Vec::with_capacity(s_cnt);
            for _ in 0..s_cnt {
                shapes.push(MeshBlendShape::read(reader)?);
            }
            reader.align4();
            let v_cnt = reader.read_checked_count(40)?;
            let mut vertices = Vec::with_capacity(v_cnt);
            for _ in 0..v_cnt {
                vertices.push(BlendShapeVertex::read(reader)?);
            }
            Ok(Self {
                vertices,
                shapes,
                channels: Vec::new(),
                full_weights: Vec::new(),
            })
        }
    }
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub struct ChannelInfo {
    pub stream: u8,
    pub offset: u8,
    pub format: u8,
    pub dimension: u8,
}

impl ChannelInfo {
    pub fn read(reader: &mut ObjectReader) -> Result<Self> {
        let stream = reader.read_u8()?;
        let offset = reader.read_u8()?;
        let format = reader.read_u8()?;
        let dimension = reader.read_u8()? & 0x0F;
        Ok(Self {
            stream,
            offset,
            format,
            dimension,
        })
    }
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub struct StreamInfo {
    pub channel_mask: u32,
    pub offset: u32,
    pub stride: u32,
    pub align: u32,
    pub divider_op: u8,
    pub frequency: u16,
}

impl StreamInfo {
    pub fn read(reader: &mut ObjectReader) -> Result<Self> {
        let channel_mask = reader.read_u32()?;
        let offset = reader.read_u32()?;
        if reader.version.lt_major(4) {
            let stride = reader.read_u32()?;
            let align = reader.read_u32()?;
            Ok(Self {
                channel_mask,
                offset,
                stride,
                align,
                divider_op: 0,
                frequency: 0,
            })
        } else {
            let stride = reader.read_u8()? as u32;
            let divider_op = reader.read_u8()?;
            let frequency = reader.read_u16()?;
            Ok(Self {
                channel_mask,
                offset,
                stride,
                align: 0,
                divider_op,
                frequency,
            })
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct VertexData {
    pub current_channels: u32,
    pub vertex_count: u32,
    pub channels: Vec<ChannelInfo>,
    pub streams: Vec<StreamInfo>,
    #[serde(skip)]
    pub data_size: Vec<u8>,
}

impl VertexData {
    pub fn read(reader: &mut ObjectReader) -> Result<Self> {
        let current_channels = if reader.version.lt_major(2018) {
            reader.read_u32()?
        } else {
            0
        };
        let vertex_count = reader.read_u32()?;
        let mut channels = Vec::new();
        let mut streams = Vec::new();

        if reader.version.ge_major(4) {
            let ch_cnt = reader.read_checked_count(4)?;
            if ch_cnt > u32::BITS as usize {
                return Err(AssetStudioError::InvalidData(
                    "vertex channels exceed 32-bit mask".into(),
                ));
            }
            channels.reserve(ch_cnt);
            for _ in 0..ch_cnt {
                channels.push(ChannelInfo::read(reader)?);
            }
        }

        if reader.version.lt_major(5) {
            let stream_cnt = if reader.version.lt_major(4) {
                4
            } else {
                reader.read_checked_count(12)?
            };
            streams.reserve(stream_cnt);
            for _ in 0..stream_cnt {
                streams.push(StreamInfo::read(reader)?);
            }
            if reader.version.lt_major(4) {
                channels = derive_channels_v3(&streams);
            }
        } else {
            streams = derive_streams_v5(&channels, vertex_count, &reader.version)?;
        }

        let data_size = reader.read_byte_array()?;
        reader.align4();

        Ok(Self {
            current_channels,
            vertex_count,
            channels,
            streams,
            data_size,
        })
    }
}

fn derive_channels_v3(streams: &[StreamInfo]) -> Vec<ChannelInfo> {
    let mut channels = vec![ChannelInfo::default(); 6];
    for (s, stream) in streams.iter().enumerate() {
        let mask = stream.channel_mask;
        let mut offset = 0u8;
        for i in 0..6 {
            if (mask & (1 << i)) != 0 {
                let (format, dimension, size) = match i {
                    0 | 1 => (0u8, 3u8, 12u8),
                    2 => (2u8, 4u8, 4u8),
                    3 | 4 => (0u8, 2u8, 8u8),
                    5 => (0u8, 4u8, 16u8),
                    _ => (0, 0, 0),
                };
                channels[i] = ChannelInfo {
                    stream: s as u8,
                    offset,
                    format,
                    dimension,
                };
                offset += size;
            }
        }
    }
    channels
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VertexFormat {
    Float,
    Float16,
    UNorm8,
    SNorm8,
    UNorm16,
    SNorm16,
    UInt8,
    SInt8,
    UInt16,
    SInt16,
    UInt32,
    SInt32,
}

impl VertexFormat {
    pub fn from_channel(format: u8, version: &UnityVersion) -> Self {
        if version.lt_major(2017) {
            match format {
                0 => Self::Float,
                1 => Self::Float16,
                2 => Self::UNorm8, // Color
                3 => Self::UInt8,
                4 => Self::UInt32,
                _ => Self::Float,
            }
        } else if version.lt_major(2019) {
            match format {
                0 => Self::Float,
                1 => Self::Float16,
                2 => Self::UNorm8, // Color
                3 => Self::UNorm8,
                4 => Self::SNorm8,
                5 => Self::UNorm16,
                6 => Self::SNorm16,
                7 => Self::UInt8,
                8 => Self::SInt8,
                9 => Self::UInt16,
                10 => Self::SInt16,
                11 => Self::UInt32,
                12 => Self::SInt32,
                _ => Self::Float,
            }
        } else {
            match format {
                0 => Self::Float,
                1 => Self::Float16,
                2 => Self::UNorm8,
                3 => Self::SNorm8,
                4 => Self::UNorm16,
                5 => Self::SNorm16,
                6 => Self::UInt8,
                7 => Self::SInt8,
                8 => Self::UInt16,
                9 => Self::SInt16,
                10 => Self::UInt32,
                11 => Self::SInt32,
                _ => Self::Float,
            }
        }
    }

    pub fn byte_size(self) -> u32 {
        match self {
            Self::Float | Self::UInt32 | Self::SInt32 => 4,
            Self::Float16 | Self::UNorm16 | Self::SNorm16 | Self::UInt16 | Self::SInt16 => 2,
            Self::UNorm8 | Self::SNorm8 | Self::UInt8 | Self::SInt8 => 1,
        }
    }

    pub fn is_int(self) -> bool {
        matches!(
            self,
            Self::UInt8 | Self::SInt8 | Self::UInt16 | Self::SInt16 | Self::UInt32 | Self::SInt32
        )
    }
}

fn derive_streams_v5(
    channels: &[ChannelInfo],
    vertex_count: u32,
    version: &UnityVersion,
) -> Result<Vec<StreamInfo>> {
    let stream_count = channels
        .iter()
        .map(|c| c.stream as usize + 1)
        .max()
        .unwrap_or(0);
    let mut streams = vec![StreamInfo::default(); stream_count];
    let mut offset = 0u32;
    for s in 0..stream_count {
        let mut chn_mask = 0u32;
        let mut stride = 0u32;
        for (chn, info) in channels.iter().enumerate() {
            if info.stream as usize == s && info.dimension > 0 {
                chn_mask |= 1u32 << chn;
                let vf = VertexFormat::from_channel(info.format, version);
                let sz = vf.byte_size() * (info.dimension as u32);
                stride = stride.max(info.offset as u32 + sz);
            }
        }
        streams[s] = StreamInfo {
            channel_mask: chn_mask,
            offset,
            stride,
            align: 0,
            divider_op: 0,
            frequency: 0,
        };
        offset = vertex_count
            .checked_mul(stride)
            .and_then(|len| offset.checked_add(len))
            .and_then(|end| end.checked_next_multiple_of(16))
            .ok_or_else(|| AssetStudioError::InvalidData("vertex stream size overflow".into()))?;
    }
    Ok(streams)
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CompressedMesh {
    pub vertices: PackedFloatVector,
    pub uv: PackedFloatVector,
    pub bind_poses: PackedFloatVector,
    pub normals: PackedFloatVector,
    pub tangents: PackedFloatVector,
    pub weights: PackedIntVector,
    pub normal_signs: PackedIntVector,
    pub tangent_signs: PackedIntVector,
    pub float_colors: PackedFloatVector,
    pub bone_indices: PackedIntVector,
    pub triangles: PackedIntVector,
    pub colors: PackedIntVector,
    pub uv_info: u32,
}

impl CompressedMesh {
    pub fn read(reader: &mut ObjectReader) -> Result<Self> {
        let vertices = PackedFloatVector::read(reader)?;
        let uv = PackedFloatVector::read(reader)?;
        let bind_poses = if reader.version.lt_major(5) {
            PackedFloatVector::read(reader)?
        } else {
            PackedFloatVector::default()
        };
        let normals = PackedFloatVector::read(reader)?;
        let tangents = PackedFloatVector::read(reader)?;
        let weights = PackedIntVector::read(reader)?;
        let normal_signs = PackedIntVector::read(reader)?;
        let tangent_signs = PackedIntVector::read(reader)?;
        let float_colors = if reader.version.ge_major(5) {
            PackedFloatVector::read(reader)?
        } else {
            PackedFloatVector::default()
        };
        let bone_indices = PackedIntVector::read(reader)?;
        let triangles = PackedIntVector::read(reader)?;
        let mut colors = PackedIntVector::default();
        let mut uv_info = 0;
        if reader.version.ge_tuple2(3, 5) {
            if reader.version.lt_major(5) {
                colors = PackedIntVector::read(reader)?;
            } else {
                uv_info = reader.read_u32()?;
            }
        }
        Ok(Self {
            vertices,
            uv,
            bind_poses,
            normals,
            tangents,
            weights,
            normal_signs,
            tangent_signs,
            float_colors,
            bone_indices,
            triangles,
            colors,
            uv_info,
        })
    }
}

#[derive(Debug, Clone)]
pub struct Mesh {
    pub name: String,
    pub sub_meshes: Vec<SubMesh>,
    pub shapes: BlendShapeData,
    pub bind_pose: Vec<Matrix4x4>,
    pub bone_name_hashes: Vec<u32>,
    pub root_bone_name_hash: u32,
    pub mesh_compression: u8,
    pub use_16bit_indices: bool,
    pub index_buffer: Vec<u32>,
    pub vertex_count: i32,
    pub vertices: Vec<f32>,
    pub skin: Vec<BoneWeights4>,
    pub normals: Vec<f32>,
    pub colors: Vec<f32>,
    pub uvs: [Vec<f32>; 8],
    pub tangents: Vec<f32>,
    pub vertex_data: VertexData,
    pub compressed_mesh: CompressedMesh,
    pub local_aabb: AABB,
    pub stream_data: StreamingInfo,
    pub external_vertex_data: Option<ResourceData>,
    pub version: UnityVersion,
    pub endian: EndianType,
    pub processed: bool,
}

impl Mesh {
    pub fn read(
        reader: &mut ObjectReader,
        source_scope: &str,
        assets_dir: &Path,
        registry: &Arc<ResourceRegistry>,
        tuanjie_mode: TuanjieMeshParsingMode,
        pre_process: bool,
    ) -> Result<Self> {
        let base = NamedObjectBase::read(reader)?;
        let mut use_16bit_indices = true;
        let mut sub_meshes = Vec::new();
        let mut index_buffer = Vec::new();

        if reader.version.lt_major(2) {
            let lod_cnt = reader.read_checked_count(4)?;
            if lod_cnt <= 0 {
                return Ok(Self::empty(
                    base.name,
                    reader.version.clone(),
                    reader.reader.endian,
                ));
            }
            for lod_i in 0..lod_cnt {
                let md_cnt = reader.read_checked_count(4)?;
                for _ in 0..md_cnt {
                    let faces_cnt = reader.read_checked_count(6)?;
                    let mut faces = Vec::with_capacity(faces_cnt * 3);
                    for _ in 0..(faces_cnt * 3) {
                        faces.push(reader.read_u16()? as u32);
                    }
                    let strips_cnt = reader.read_checked_count(2)?;
                    let mut strips = Vec::with_capacity(strips_cnt);
                    for _ in 0..strips_cnt {
                        strips.push(reader.read_u16()? as u32);
                    }
                    if lod_i == 0 {
                        if !faces.is_empty() {
                            sub_meshes.push(SubMesh {
                                first_byte: (index_buffer.len() * 2) as u32,
                                index_count: faces.len() as u32,
                                topology: GfxPrimitiveType::Triangles as i32,
                                ..Default::default()
                            });
                            index_buffer.extend(faces);
                        } else if !strips.is_empty() {
                            sub_meshes.push(SubMesh {
                                first_byte: (index_buffer.len() * 2) as u32,
                                index_count: strips.len() as u32,
                                topology: GfxPrimitiveType::TriangleStrip as i32,
                                ..Default::default()
                            });
                            index_buffer.extend(strips);
                        }
                    }
                }
                if reader.version.lt_tuple2(1, 5) {
                    let _vc = reader.read_i32()?;
                    let _nvs = reader.read_i32()?;
                    let _err = reader.read_f32()?;
                    let _morph = reader.read_u16_array()?;
                }
            }
        } else {
            if reader.version.lt_tuple2(3, 5) {
                use_16bit_indices = reader.read_i32()? > 0;
            }
            if reader.version.lt_tuple2(2, 6) {
                index_buffer = read_index_buffer(reader, use_16bit_indices)?;
            }
            let sm_cnt = reader.read_checked_count(12)?;
            sub_meshes.reserve(sm_cnt);
            for _ in 0..sm_cnt {
                sub_meshes.push(SubMesh::read(reader)?);
            }
        }

        let shapes = if reader.version.ge_tuple2(4, 1) {
            BlendShapeData::read(reader)?
        } else {
            BlendShapeData::default()
        };

        let mut bind_pose = Vec::new();
        let mut bone_name_hashes = Vec::new();
        let mut root_bone_name_hash = 0;
        if reader.version.ge_tuple2(4, 3) {
            bind_pose = reader.read_matrix4x4_array()?;
            bone_name_hashes = reader.read_u32_array()?;
            root_bone_name_hash = reader.read_u32()?;
        }

        let mut mesh_compression = 0u8;
        if reader.version.ge_tuple2(2, 6) {
            if reader.version.ge_major(2019) {
                let bones_aabb_cnt = reader.read_checked_count(24)?;
                reader.skip((bones_aabb_cnt * 24) as u64)?;
                let var_weights_cnt = reader.read_checked_count(4)?;
                reader.skip((var_weights_cnt * 4) as u64)?;
            }
            mesh_compression = reader.read_u8()?;
            if reader.version.ge_major(4) {
                if reader.version.lt_major(5) {
                    let _stream_comp = reader.read_u8()?;
                }
                let _is_readable = reader.read_bool()?;
                let _keep_vertices = reader.read_bool()?;
                let _keep_indices = reader.read_bool()?;
            }
            reader.align4();

            // Tuanjie virtual geometry / GI mesh fields
            if reader.version.is_tuanjie() {
                let use_tuanjie = match tuanjie_mode {
                    TuanjieMeshParsingMode::Tuanjie => true,
                    TuanjieMeshParsingMode::Unity => false,
                    TuanjieMeshParsingMode::Auto => {
                        reader.version.lt_tuple4(2022, 3, 61, 2)
                            || !reader.serialized_type.as_ref().is_some_and(|st| {
                                st.match_hashes(&[6165448184371784201, 16777665667907586384])
                            })
                    }
                };
                if use_tuanjie {
                    skip_tuanjie_mesh_fields(reader)?;
                }
            }

            if reader.version.ge_tuple2(2017, 4)
                || (reader.version.eq_tuple3(2017, 3, 1) && reader.version.is_patch())
                || (reader.version.eq_tuple2(2017, 3) && mesh_compression == 0)
            {
                let index_format = reader.read_i32()?;
                use_16bit_indices = index_format == 0;
            }
            index_buffer = read_index_buffer(reader, use_16bit_indices)?;
        }

        let vertex_count;
        let mut vertices = Vec::new();
        let mut skin = Vec::new();
        let mut uvs: [Vec<f32>; 8] = Default::default();
        let mut normals = Vec::new();
        let mut tangents = Vec::new();
        let mut colors = Vec::new();
        let mut vertex_data = VertexData::default();

        if reader.version.lt_tuple2(3, 5) {
            vertex_count = reader.read_checked_count(12)? as i32;
            vertices = Vec::with_capacity(vertex_count as usize * 3);
            for _ in 0..vertex_count as usize * 3 {
                vertices.push(reader.read_f32()?);
            }
            if reader.version.ge_tuple2(1, 5) {
                let skin_cnt = reader.read_checked_count(32)?;
                skin.reserve(skin_cnt);
                for _ in 0..skin_cnt {
                    skin.push(BoneWeights4::read(reader)?);
                }
                if reader.version.ge_tuple2(2, 1) {
                    bind_pose = reader.read_matrix4x4_array()?;
                }
            }
            let uv0_cnt = reader.read_checked_count(8)?;
            uvs[0].reserve(uv0_cnt * 2);
            for _ in 0..uv0_cnt {
                uvs[0].push(reader.read_f32()?);
                uvs[0].push(reader.read_f32()?);
            }
            if reader.version.ge_tuple2(1, 5) {
                let uv1_cnt = reader.read_checked_count(8)?;
                uvs[1].reserve(uv1_cnt * 2);
                for _ in 0..uv1_cnt {
                    uvs[1].push(reader.read_f32()?);
                    uvs[1].push(reader.read_f32()?);
                }
            }
            if reader.version.lt_tuple2(2, 6) {
                let ts_cnt = reader.read_checked_count(28)?;
                normals.reserve(ts_cnt * 3);
                tangents.reserve(ts_cnt * 4);
                for _ in 0..ts_cnt {
                    let n = reader.read_vec3()?;
                    let t = reader.read_vec4()?;
                    normals.extend_from_slice(&[n.x, n.y, n.z]);
                    tangents.extend_from_slice(&[t.x, t.y, t.z, t.w]);
                }
            } else {
                let t_cnt = reader.read_checked_count(16)?;
                tangents.reserve(t_cnt * 4);
                for _ in 0..t_cnt {
                    let t = reader.read_vec4()?;
                    tangents.extend_from_slice(&[t.x, t.y, t.z, t.w]);
                }
                let n_cnt = reader.read_checked_count(12)?;
                normals.reserve(n_cnt * 3);
                for _ in 0..n_cnt {
                    let n = reader.read_vec3()?;
                    normals.extend_from_slice(&[n.x, n.y, n.z]);
                }
            }
        } else {
            if reader.version.lt_tuple2(2018, 2) {
                let skin_cnt = reader.read_checked_count(32)?;
                skin.reserve(skin_cnt);
                for _ in 0..skin_cnt {
                    skin.push(BoneWeights4::read(reader)?);
                }
            }
            if reader.version.le_tuple2(4, 2) {
                bind_pose = reader.read_matrix4x4_array()?;
            }
            vertex_data = VertexData::read(reader)?;
            vertex_count = vertex_data.vertex_count as i32;
        }

        let compressed_mesh = if reader.version.ge_tuple2(2, 6) {
            CompressedMesh::read(reader)?
        } else {
            CompressedMesh::default()
        };

        let local_aabb = reader.read_aabb()?;

        if reader.version.le_tuple2(3, 4) {
            let color_cnt = reader.read_checked_count(4)?;
            colors.reserve(color_cnt * 4);
            for _ in 0..color_cnt {
                colors.push(reader.read_u8()? as f32 / 255.0);
                colors.push(reader.read_u8()? as f32 / 255.0);
                colors.push(reader.read_u8()? as f32 / 255.0);
                colors.push(reader.read_u8()? as f32 / 255.0);
            }
            if reader.version.ge_tuple2(1, 5) {
                let col_tri_cnt = reader.read_checked_count(4)?;
                reader.skip((col_tri_cnt * 4) as u64)?;
                let _col_vert_cnt = reader.read_i32()?;
            }
        }

        if reader.version.ge_tuple2(2, 5) && reader.version.lt_tuple2(6000, 6) {
            let _mesh_usage_flags = reader.read_i32()?;
        }
        if reader.version.ge_tuple2(2022, 1) {
            let _cooking_options = reader.read_i32()?;
        }
        if reader.version.ge_tuple2(6000, 6) {
            let _ = reader.read_bool()?;
            let _ = reader.read_bool()?;
            reader.align4();
        }
        if reader.version.ge_major(5) {
            let convex_len = reader.read_checked_count(1)?;
            reader.skip(convex_len as u64)?;
            reader.align4();
            let tri_len = reader.read_checked_count(1)?;
            reader.skip(tri_len as u64)?;
            reader.align4();
        }
        if reader.version.ge_tuple2(2018, 2) {
            let _m0 = reader.read_f32()?;
            let _m1 = reader.read_f32()?;
        }

        let mut stream_data = StreamingInfo::default();
        let mut external_vertex_data = None;
        if reader.version.ge_tuple2(2018, 3) && reader.remaining() >= 12 {
            reader.align4();
            stream_data = StreamingInfo::read(reader)?;
            if !stream_data.path.is_empty() {
                external_vertex_data = Some(ResourceData::external_scoped(
                    stream_data.path.clone(),
                    assets_dir.to_path_buf(),
                    source_scope.to_string(),
                    stream_data.offset,
                    stream_data.size as u64,
                    ClassIDType::Mesh,
                    reader.version.clone(),
                    Arc::clone(registry),
                    reader.reader.endian,
                ));
            }
        }

        let mut mesh = Self {
            name: base.name,
            sub_meshes,
            shapes,
            bind_pose,
            bone_name_hashes,
            root_bone_name_hash,
            mesh_compression,
            use_16bit_indices,
            index_buffer,
            vertex_count,
            vertices,
            skin,
            normals,
            colors,
            uvs,
            tangents,
            vertex_data,
            compressed_mesh,
            local_aabb,
            stream_data,
            external_vertex_data,
            version: reader.version.clone(),
            endian: reader.reader.endian,
            processed: false,
        };

        if pre_process {
            let _ = mesh.process_data();
        }

        Ok(mesh)
    }

    fn empty(name: String, version: UnityVersion, endian: EndianType) -> Self {
        Self {
            name,
            sub_meshes: Vec::new(),
            shapes: BlendShapeData::default(),
            bind_pose: Vec::new(),
            bone_name_hashes: Vec::new(),
            root_bone_name_hash: 0,
            mesh_compression: 0,
            use_16bit_indices: true,
            index_buffer: Vec::new(),
            vertex_count: 0,
            vertices: Vec::new(),
            skin: Vec::new(),
            normals: Vec::new(),
            colors: Vec::new(),
            uvs: Default::default(),
            tangents: Vec::new(),
            vertex_data: VertexData::default(),
            compressed_mesh: CompressedMesh::default(),
            local_aabb: AABB::default(),
            stream_data: StreamingInfo::default(),
            external_vertex_data: None,
            version,
            endian,
            processed: true,
        }
    }

    /// Unpacks `VertexData` and `CompressedMesh` into flat vertex attribute arrays (idempotent).
    pub fn process_data(&mut self) -> Result<()> {
        if self.processed {
            return Ok(());
        }
        if let Some(ext) = &self.external_vertex_data {
            if self.vertex_data.data_size.is_empty() && ext.size() > 0 {
                self.vertex_data.data_size = ext.get_data()?;
            }
        }
        if self.version.ge_tuple2(3, 5) {
            self.read_vertex_data();
        }
        if self.version.ge_tuple2(2, 6) {
            self.decompress_compressed_mesh();
        }
        self.processed = true;
        Ok(())
    }

    fn read_vertex_data(&mut self) {
        let vcount = self.vertex_data.vertex_count as usize;
        if vcount == 0 || self.vertex_data.data_size.is_empty() {
            return;
        }
        self.vertex_count = vcount as i32;
        let data = &self.vertex_data.data_size;

        for (chn, info) in self.vertex_data.channels.iter().enumerate() {
            if info.dimension == 0 {
                continue;
            }
            let Some(stream) = self.vertex_data.streams.get(info.stream as usize) else {
                continue;
            };
            if (stream.channel_mask & (1u32 << chn)) == 0 {
                continue;
            }

            let vf = VertexFormat::from_channel(info.format, &self.version);
            let mut dim = info.dimension as usize;
            if self.version.lt_major(2018) && chn == 2 && info.format == 2 {
                dim = 4;
            }
            let comp_size = vf.byte_size() as usize;
            let elem_bytes = dim * comp_size;

            if vcount * elem_bytes > data.len() {
                continue;
            }
            // Gather contiguous attribute bytes
            let mut raw = vec![0u8; vcount * elem_bytes];
            for v in 0..vcount {
                let src_off =
                    stream.offset as usize + v * (stream.stride as usize) + info.offset as usize;
                let dst_off = v * elem_bytes;
                if src_off + elem_bytes <= data.len() {
                    raw[dst_off..dst_off + elem_bytes]
                        .copy_from_slice(&data[src_off..src_off + elem_bytes]);
                }
            }

            if self.endian == EndianType::BigEndian && comp_size > 1 {
                for chunk in raw.chunks_exact_mut(comp_size) {
                    chunk.reverse();
                }
            }

            let is_2018_plus = self.version.ge_major(2018);
            if vf.is_int() {
                let ints = bytes_to_int_array(&raw, vf);
                if is_2018_plus && chn == 13 {
                    if self.skin.len() != vcount {
                        self.skin.resize(vcount, BoneWeights4::default());
                    }
                    for v in 0..vcount {
                        for j in 0..dim.min(4) {
                            self.skin[v].bone_index[j] = ints[v * dim + j];
                        }
                        if dim == 1 && self.skin[v].weight.iter().all(|&w| w == 0.0) {
                            self.skin[v].weight[0] = 1.0;
                        }
                    }
                }
            } else {
                let floats = bytes_to_float_array(&raw, vf);
                if is_2018_plus {
                    match chn {
                        0 => self.vertices = floats,
                        1 => self.normals = floats,
                        2 => self.tangents = floats,
                        3 => self.colors = floats,
                        4..=11 => self.uvs[chn - 4] = floats,
                        12 => {
                            if self.skin.len() != vcount {
                                self.skin.resize(vcount, BoneWeights4::default());
                            }
                            for v in 0..vcount {
                                for j in 0..dim.min(4) {
                                    self.skin[v].weight[j] = floats[v * dim + j];
                                }
                            }
                        }
                        _ => {}
                    }
                } else {
                    match chn {
                        0 => self.vertices = floats,
                        1 => self.normals = floats,
                        2 => self.colors = floats,
                        3 => self.uvs[0] = floats,
                        4 => self.uvs[1] = floats,
                        5 => {
                            if self.version.ge_major(5) {
                                self.uvs[2] = floats;
                            } else {
                                self.tangents = floats;
                            }
                        }
                        6 => self.uvs[3] = floats,
                        7 => self.tangents = floats,
                        _ => {}
                    }
                }
            }
        }
    }

    fn decompress_compressed_mesh(&mut self) {
        let cm = &self.compressed_mesh;
        if cm.vertices.num_items > 0 {
            self.vertices = cm.vertices.unpack_floats(3, 12);
            self.vertex_count = (self.vertices.len() / 3) as i32;
        }
        if cm.uv.num_items > 0 {
            let vcount = self.vertex_count.max(0) as usize;
            if cm.uv_info != 0 {
                let mut offset = 0usize;
                for ch in 0..8 {
                    let bits = (cm.uv_info >> (ch * 4)) & 0xF;
                    if (bits & 4) != 0 {
                        let dim = ((bits & 3) + 1) as usize;
                        self.uvs[ch] = cm.uv.unpack_floats_range(dim, dim * 4, offset, vcount);
                        offset += vcount * dim;
                    }
                }
            } else if vcount > 0 {
                self.uvs[0] = cm.uv.unpack_floats_range(2, 8, 0, vcount);
                if cm.uv.num_items as usize >= vcount * 4 {
                    self.uvs[1] = cm.uv.unpack_floats_range(2, 8, vcount * 2, vcount);
                }
            }
        }
        if self.version.lt_major(5) && cm.bind_poses.num_items > 0 {
            let floats = cm.bind_poses.unpack_floats(16, 64);
            self.bind_pose = floats
                .chunks_exact(16)
                .map(|c| Matrix4x4::from_slice(c.try_into().unwrap()))
                .collect();
        }
        if cm.normals.num_items > 0 {
            let normal_data = cm.normals.unpack_floats(2, 8);
            let signs = cm.normal_signs.unpack_ints();
            let count = normal_data.len() / 2;
            self.normals = vec![0.0; count * 3];
            for i in 0..count {
                let x = normal_data[i * 2];
                let y = normal_data[i * 2 + 1];
                let zsqr = 1.0 - x * x - y * y;
                let (nx, ny, mut nz) = if zsqr >= 0.0 {
                    (x, y, zsqr.sqrt())
                } else {
                    let len = (x * x + y * y).sqrt().max(1e-8);
                    (x / len, y / len, 0.0)
                };
                if signs.get(i).copied().unwrap_or(1) == 0 {
                    nz = -nz;
                }
                self.normals[i * 3] = nx;
                self.normals[i * 3 + 1] = ny;
                self.normals[i * 3 + 2] = nz;
            }
        }
        if cm.tangents.num_items > 0 {
            let tangent_data = cm.tangents.unpack_floats(2, 8);
            let signs = cm.tangent_signs.unpack_ints();
            let count = tangent_data.len() / 2;
            self.tangents = vec![0.0; count * 4];
            for i in 0..count {
                let x = tangent_data[i * 2];
                let y = tangent_data[i * 2 + 1];
                let zsqr = 1.0 - x * x - y * y;
                let (tx, ty, mut tz) = if zsqr >= 0.0 {
                    (x, y, zsqr.sqrt())
                } else {
                    let len = (x * x + y * y).sqrt().max(1e-8);
                    (x / len, y / len, 0.0)
                };
                if signs.get(i * 2).copied().unwrap_or(1) == 0 {
                    tz = -tz;
                }
                let tw = if signs.get(i * 2 + 1).copied().unwrap_or(1) > 0 {
                    1.0
                } else {
                    -1.0
                };
                self.tangents[i * 4] = tx;
                self.tangents[i * 4 + 1] = ty;
                self.tangents[i * 4 + 2] = tz;
                self.tangents[i * 4 + 3] = tw;
            }
        }
        if self.version.ge_major(5) && cm.float_colors.num_items > 0 {
            self.colors = cm.float_colors.unpack_floats(1, 4);
        }
        if cm.weights.num_items > 0 {
            let weights = cm.weights.unpack_ints();
            let bone_indices = cm.bone_indices.unpack_ints();
            let vcount = self.vertex_count.max(0) as usize;
            self.skin = vec![BoneWeights4::default(); vcount];
            let mut w_idx = 0usize;
            let mut b_idx = 0usize;
            for v in 0..vcount {
                let mut sum = 0u32;
                let mut j = 0usize;
                while j < 4 && w_idx < weights.len() && b_idx < bone_indices.len() {
                    let w = weights[w_idx];
                    w_idx += 1;
                    self.skin[v].weight[j] = w as f32 / 31.0;
                    self.skin[v].bone_index[j] = bone_indices[b_idx] as i32;
                    b_idx += 1;
                    sum += w;
                    j += 1;
                    if sum >= 31 {
                        break;
                    }
                    if j == 3 && sum < 31 && b_idx < bone_indices.len() {
                        self.skin[v].weight[3] = (31 - sum) as f32 / 31.0;
                        self.skin[v].bone_index[3] = bone_indices[b_idx] as i32;
                        b_idx += 1;
                        break;
                    }
                }
            }
        }
        if cm.triangles.num_items > 0 {
            self.index_buffer = cm.triangles.unpack_ints();
        }
        if self.version.lt_major(5) && cm.colors.num_items > 0 {
            // Pre-5 colors store R first in the least significant bits.
            let bits = cm.colors.bit_size / 4;
            if (1..=8).contains(&bits) {
                let mask = (1 << bits) - 1;
                self.colors = cm
                    .colors
                    .unpack_ints()
                    .into_iter()
                    .flat_map(|pixel| {
                        [0, 1, 2, 3].map(|i| ((pixel >> (bits * i)) & mask) as f32 / 255.0)
                    })
                    .collect();
            }
        }
    }

    /// Extracts triangle indices per submesh (matching `Mesh.GetTriangles()`).
    pub fn get_submesh_triangles(&self, submesh_idx: usize) -> Vec<u32> {
        let Some(sm) = self.sub_meshes.get(submesh_idx) else {
            return Vec::new();
        };
        let index_stride = if self.use_16bit_indices { 2 } else { 4 };
        let first_idx = (sm.first_byte as usize) / index_stride;
        let count = sm.index_count as usize;
        if first_idx >= self.index_buffer.len() {
            return Vec::new();
        }
        let end = (first_idx + count).min(self.index_buffer.len());
        let slice = &self.index_buffer[first_idx..end];
        let base = sm.base_vertex;

        match GfxPrimitiveType::from_i32(sm.topology) {
            GfxPrimitiveType::Triangles => slice.iter().map(|&i| i + base).collect(),
            GfxPrimitiveType::TriangleStrip => {
                let mut out = Vec::new();
                if slice.len() >= 3 {
                    for i in 0..slice.len() - 2 {
                        let a = slice[i] + base;
                        let b = slice[i + 1] + base;
                        let c = slice[i + 2] + base;
                        if a == b || a == c || b == c {
                            continue;
                        }
                        if (i & 1) == 1 {
                            out.extend_from_slice(&[b, a, c]);
                        } else {
                            out.extend_from_slice(&[a, b, c]);
                        }
                    }
                }
                out
            }
            GfxPrimitiveType::Quads => {
                let mut out = Vec::new();
                for q in slice.chunks_exact(4) {
                    let (a, b, c, d) = (q[0] + base, q[1] + base, q[2] + base, q[3] + base);
                    out.extend_from_slice(&[a, b, c, a, c, d]);
                }
                out
            }
            _ => Vec::new(),
        }
    }
}

fn read_index_buffer(reader: &mut ObjectReader, use_16bit: bool) -> Result<Vec<u32>> {
    let byte_size = reader.read_checked_count(1)?;
    if use_16bit {
        let count = byte_size / 2;
        let mut out = Vec::with_capacity(count);
        for _ in 0..count {
            out.push(reader.read_u16()? as u32);
        }
        if reader.version.ge_tuple2(2, 1) {
            reader.align4();
        }
        Ok(out)
    } else {
        let count = byte_size / 4;
        let mut out = Vec::with_capacity(count);
        for _ in 0..count {
            out.push(reader.read_u32()?);
        }
        Ok(out)
    }
}

fn skip_tuanjie_mesh_fields(reader: &mut ObjectReader) -> Result<()> {
    if reader.version.ge_tuple3(2022, 3, 62) {
        // GIFacetMesh
        let _aabb = reader.read_min_max_aabb()?;
        let _ds = reader.read_bool()?;
        reader.align4();
        let cnt = reader.read_checked_count(52)?;
        reader.skip((cnt * 52) as u64)?;
        // GISDFMesh
        let _local = reader.read_aabb()?;
        let _bias = reader.read_f32()?;
        let _is2 = reader.read_bool()?;
        reader.align4();
        let lod_cnt = reader.read_checked_count(44)?;
        for _ in 0..lod_cnt {
            reader.skip(44)?; // 3*u32 + 2*vec3 + 2*f32
            let _ids = reader.read_u32_array()?;
            let _data = reader.read_byte_array()?;
            reader.align4();
        }
    }

    // SharedClusterData
    let rev = if reader.version.lt_tuple4(2022, 3, 48, 3) {
        1
    } else if reader.version.lt_tuple4(2022, 3, 61, 2) {
        2
    } else {
        3
    };
    let _lm_uv1 = reader.read_i32()?;
    if reader.version.lt_tuple3(2022, 3, 62) {
        let _file_scale = reader.read_f32()?;
    }
    if rev == 1 {
        reader.skip(16)?;
    }
    let _root_page = reader.read_byte_array()?;
    reader.align4();
    if rev == 1 {
        let _imp = reader.read_u16_array()?;
        reader.align4();
    }
    let h_cnt = reader.read_checked_count(416)?; // 8 * (16 + 12 + 4 + 12 + 4 + 4) = 8 * 52 = 416B
    reader.skip((h_cnt * 416) as u64)?;
    if rev == 1 {
        let _hro = reader.read_u32_array()?;
    }
    let ps_cnt = reader.read_checked_count(24)?;
    reader.skip((ps_cnt * 24) as u64)?;
    let _deps = reader.read_u32_array()?;
    if rev == 2 {
        reader.skip(16)?;
        let _imp = reader.read_u16_array()?;
        reader.align4();
        let _hro = reader.read_u32_array()?;
    }
    let _scps = reader.read_byte_array()?;
    reader.align4();
    Ok(())
}

fn bytes_to_float_array(raw: &[u8], fmt: VertexFormat) -> Vec<f32> {
    match fmt {
        VertexFormat::Float => raw
            .chunks_exact(4)
            .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
            .collect(),
        VertexFormat::Float16 => raw
            .chunks_exact(2)
            .map(|c| f16::from_le_bytes([c[0], c[1]]).to_f32())
            .collect(),
        VertexFormat::UNorm8 => raw.iter().map(|&b| b as f32 / 255.0).collect(),
        VertexFormat::SNorm8 => raw
            .iter()
            .map(|&b| ((b as i8) as f32 / 127.0).max(-1.0))
            .collect(),
        VertexFormat::UNorm16 => raw
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]) as f32 / 65535.0)
            .collect(),
        VertexFormat::SNorm16 => raw
            .chunks_exact(2)
            .map(|c| (i16::from_le_bytes([c[0], c[1]]) as f32 / 32767.0).max(-1.0))
            .collect(),
        _ => Vec::new(),
    }
}

fn bytes_to_int_array(raw: &[u8], fmt: VertexFormat) -> Vec<i32> {
    match fmt {
        VertexFormat::UInt8 => raw.iter().map(|&b| b as i32).collect(),
        VertexFormat::SInt8 => raw.iter().map(|&b| (b as i8) as i32).collect(),
        VertexFormat::UInt16 => raw
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]) as i32)
            .collect(),
        VertexFormat::SInt16 => raw
            .chunks_exact(2)
            .map(|c| i16::from_le_bytes([c[0], c[1]]) as i32)
            .collect(),
        VertexFormat::UInt32 => raw
            .chunks_exact(4)
            .map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]) as i32)
            .collect(),
        VertexFormat::SInt32 => raw
            .chunks_exact(4)
            .map(|c| i32::from_le_bytes([c[0], c[1], c[2], c[3]]))
            .collect(),
        _ => Vec::new(),
    }
}
