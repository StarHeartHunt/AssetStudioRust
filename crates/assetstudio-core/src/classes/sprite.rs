use crate::classes::base::NamedObjectBase;
use crate::classes::mesh::{BlendShapeData, BoneWeights4, SubMesh, VertexData};
use crate::classes::PPtr;
use crate::error::Result;
use crate::math::{Matrix4x4, Rectf, Vector2, Vector3, Vector4};
use crate::serialized::ObjectReader;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SpritePackingMode {
    Tight = 0,
    Rectangle = 1,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SpritePackingRotation {
    None = 0,
    FlipHorizontal = 1,
    FlipVertical = 2,
    Rotate180 = 3,
    Rotate90 = 4,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SpriteMeshType {
    FullRect = 0,
    Tight = 1,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub struct SpriteSettings {
    pub raw: u32,
}

impl SpriteSettings {
    pub fn packed(self) -> bool {
        (self.raw & 1) != 0
    }
    pub fn packing_mode(self) -> SpritePackingMode {
        if ((self.raw >> 1) & 1) == 0 {
            SpritePackingMode::Tight
        } else {
            SpritePackingMode::Rectangle
        }
    }
    pub fn packing_rotation(self) -> SpritePackingRotation {
        match (self.raw >> 2) & 0xF {
            1 => SpritePackingRotation::FlipHorizontal,
            2 => SpritePackingRotation::FlipVertical,
            3 => SpritePackingRotation::Rotate180,
            4 => SpritePackingRotation::Rotate90,
            _ => SpritePackingRotation::None,
        }
    }
    pub fn mesh_type(self) -> SpriteMeshType {
        if ((self.raw >> 6) & 1) == 0 {
            SpriteMeshType::FullRect
        } else {
            SpriteMeshType::Tight
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SecondarySpriteTexture {
    pub texture: PPtr,
    pub name: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SpriteVertex {
    pub pos: Vector3,
    pub uv: Vector2,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SpriteRenderData {
    pub texture: PPtr,
    pub alpha_texture: PPtr,
    pub secondary_textures: Vec<SecondarySpriteTexture>,
    pub sub_meshes: Vec<SubMesh>,
    pub index_buffer: Vec<u8>,
    pub vertex_data: Option<VertexData>,
    pub vertices: Vec<SpriteVertex>,
    pub indices: Vec<u16>,
    pub bindpose: Vec<Matrix4x4>,
    pub source_skin: Vec<BoneWeights4>,
    pub texture_rect: Rectf,
    pub texture_rect_offset: Vector2,
    pub atlas_rect_offset: Vector2,
    pub settings: SpriteSettings,
    pub uv_transform: Vector4,
    pub downscale_multiplier: f32,
}

impl SpriteRenderData {
    pub fn read(reader: &mut ObjectReader) -> Result<Self> {
        let texture = PPtr::read(reader)?;
        let alpha_texture = if reader.version.ge_tuple2(5, 2) {
            PPtr::read(reader)?
        } else {
            PPtr::default()
        };

        let mut secondary_textures = Vec::new();
        if reader.version.ge_major(2019) {
            let cnt = reader.read_checked_count(8)?;
            secondary_textures.reserve(cnt);
            for _ in 0..cnt {
                let t = PPtr::read(reader)?;
                let n = reader.read_aligned_string()?;
                secondary_textures.push(SecondarySpriteTexture {
                    texture: t,
                    name: n,
                });
            }
        }

        let mut sub_meshes = Vec::new();
        let mut index_buffer = Vec::new();
        let mut vertex_data = None;
        let mut vertices = Vec::new();
        let mut indices = Vec::new();

        if reader.version.ge_tuple2(5, 6) {
            let sm_count = reader.read_checked_count(12)?;
            sub_meshes.reserve(sm_count);
            for _ in 0..sm_count {
                sub_meshes.push(SubMesh::read(reader)?);
            }
            index_buffer = reader.read_byte_array()?;
            reader.align4();
            vertex_data = Some(VertexData::read(reader)?);
        } else {
            let v_count = reader.read_checked_count(12)?;
            vertices.reserve(v_count);
            for _ in 0..v_count {
                let pos = reader.read_vec3()?;
                let uv = if reader.version.le_tuple2(4, 3) {
                    reader.read_vec2()?
                } else {
                    Vector2::ZERO
                };
                vertices.push(SpriteVertex { pos, uv });
            }
            indices = reader.read_u16_array()?;
            reader.align4();
        }

        let mut bindpose = Vec::new();
        let mut source_skin = Vec::new();
        if reader.version.ge_major(2018) {
            bindpose = reader.read_matrix4x4_array()?;
            if reader.version.lt_tuple2(2018, 2) {
                let skin_cnt = reader.read_checked_count(32)?;
                source_skin.reserve(skin_cnt);
                for _ in 0..skin_cnt {
                    source_skin.push(BoneWeights4::read(reader)?);
                }
            }
        }

        if reader.version.ge_tuple2(6000, 5) {
            let _blend_shapes = BlendShapeData::read(reader)?;
        }

        let texture_rect = reader.read_rectf()?;
        let texture_rect_offset = reader.read_vec2()?;
        let atlas_rect_offset = if reader.version.ge_tuple2(5, 6) {
            reader.read_vec2()?
        } else {
            Vector2::ZERO
        };
        let settings = SpriteSettings {
            raw: reader.read_u32()?,
        };
        let uv_transform = if reader.version.ge_tuple2(4, 5) {
            reader.read_vec4()?
        } else {
            Vector4::ZERO
        };
        let downscale_multiplier = if reader.version.ge_major(2017) {
            reader.read_f32()?
        } else {
            1.0
        };

        Ok(Self {
            texture,
            alpha_texture,
            secondary_textures,
            sub_meshes,
            index_buffer,
            vertex_data,
            vertices,
            indices,
            bindpose,
            source_skin,
            texture_rect,
            texture_rect_offset,
            atlas_rect_offset,
            settings,
            uv_transform,
            downscale_multiplier,
        })
    }
}

pub type RenderDataKey = ([u8; 16], i64);

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Sprite {
    pub name: String,
    pub rect: Rectf,
    pub offset: Vector2,
    pub border: Vector4,
    pub pixels_to_units: f32,
    pub pivot: Vector2,
    pub extrude: u32,
    pub is_polygon: bool,
    pub render_data_key: RenderDataKey,
    pub atlas_tags: Vec<String>,
    pub sprite_atlas: PPtr,
    pub rd: SpriteRenderData,
}

impl Sprite {
    pub fn read(reader: &mut ObjectReader) -> Result<Self> {
        let base = NamedObjectBase::read(reader)?;
        let rect = reader.read_rectf()?;
        let offset = reader.read_vec2()?;
        let border = if reader.version.ge_tuple2(4, 5) {
            reader.read_vec4()?
        } else {
            Vector4::ZERO
        };
        let pixels_to_units = reader.read_f32()?;
        let pivot = if reader.version.ge_tuple3(5, 4, 2)
            || (reader.version.eq_tuple3(5, 4, 1)
                && reader.version.is_patch()
                && reader.version.build >= 3)
        {
            reader.read_vec2()?
        } else {
            Vector2::new(0.5, 0.5)
        };
        let extrude = reader.read_u32()?;
        let is_polygon =
            if reader.version.ge_tuple2(5, 3) && reader.version.lt_tuple2(6000, 5) {
                let p = reader.read_bool()?;
                reader.align4();
                p
            } else {
                false
            };

        let mut render_data_key = ([0u8; 16], 0i64);
        let mut atlas_tags = Vec::new();
        let mut sprite_atlas = PPtr::default();
        if reader.version.ge_major(2017) {
            let guid = reader.read_guid16()?;
            let id = reader.read_i64()?;
            render_data_key = (guid, id);
            atlas_tags = reader.read_string_array()?;
            sprite_atlas = PPtr::read(reader)?;
        }

        let rd = SpriteRenderData::read(reader)?;

        Ok(Self {
            name: base.name,
            rect,
            offset,
            border,
            pixels_to_units,
            pivot,
            extrude,
            is_polygon,
            render_data_key,
            atlas_tags,
            sprite_atlas,
            rd,
        })
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SpriteAtlasData {
    pub texture: PPtr,
    pub alpha_texture: PPtr,
    pub texture_rect: Rectf,
    pub texture_rect_offset: Vector2,
    pub atlas_rect_offset: Vector2,
    pub uv_transform: Vector4,
    pub downscale_multiplier: f32,
    pub settings: SpriteSettings,
    pub secondary_textures: Vec<SecondarySpriteTexture>,
}

impl SpriteAtlasData {
    pub fn read(reader: &mut ObjectReader) -> Result<Self> {
        let texture = PPtr::read(reader)?;
        let alpha_texture = PPtr::read(reader)?;
        let texture_rect = reader.read_rectf()?;
        let texture_rect_offset = reader.read_vec2()?;
        let atlas_rect_offset = if reader.version.ge_tuple2(2017, 2) {
            reader.read_vec2()?
        } else {
            Vector2::ZERO
        };
        let uv_transform = reader.read_vec4()?;
        let downscale_multiplier = reader.read_f32()?;
        let settings = SpriteSettings {
            raw: reader.read_u32()?,
        };
        let mut secondary_textures = Vec::new();
        if reader.version.ge_tuple2(2020, 2) {
            let cnt = reader.read_checked_count(8)?;
            secondary_textures.reserve(cnt);
            for _ in 0..cnt {
                let t = PPtr::read(reader)?;
                let n = reader.read_aligned_string()?;
                secondary_textures.push(SecondarySpriteTexture {
                    texture: t,
                    name: n,
                });
            }
            reader.align4();
        }
        if reader.version.ge_tuple2(6000, 6) {
            // Skip SpriteInstanceData (6000.6+)
            let _sprite_name = reader.read_aligned_string()?;
            let _rect = reader.read_rectf()?;
            let _border = reader.read_vec4()?;
            let _pivot = reader.read_vec2()?;
            let _ppu = reader.read_f32()?;
            let _index_format = reader.read_i32()?;
            let sm_count = reader.read_checked_count(12)?;
            for _ in 0..sm_count {
                let _ = SubMesh::read(reader)?;
            }
            let _ib = reader.read_byte_array()?;
            reader.align4();
            let _vd = VertexData::read(reader)?;
            let _bp = reader.read_matrix4x4_array()?;
            let _bs = BlendShapeData::read(reader)?;
            let bone_cnt = reader.read_checked_count(8)?;
            for _ in 0..bone_cnt {
                let _bn = reader.read_aligned_string()?;
                let _bg = reader.read_aligned_string()?;
                let _pos = reader.read_vec3()?;
                let _rot = reader.read_quat()?;
                let _len = reader.read_f32()?;
                let _pid = reader.read_i32()?;
                let _col = reader.read_color4()?;
            }
            let phys_cnt = reader.read_checked_count(4)?;
            for _ in 0..phys_cnt {
                let _pts = reader.read_vec2_array()?;
            }
        }

        Ok(Self {
            texture,
            alpha_texture,
            texture_rect,
            texture_rect_offset,
            atlas_rect_offset,
            uv_transform,
            downscale_multiplier,
            settings,
            secondary_textures,
        })
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SpriteAtlas {
    pub name: String,
    pub packed_sprites: Vec<PPtr>,
    pub packed_sprite_names_to_index: Vec<String>,
    pub render_data_map: Vec<(RenderDataKey, SpriteAtlasData)>,
    pub tag: String,
    pub is_variant: bool,
}

impl SpriteAtlas {
    pub fn read(reader: &mut ObjectReader) -> Result<Self> {
        let base = NamedObjectBase::read(reader)?;
        let mut packed_sprites = Vec::new();
        let mut packed_sprite_names_to_index = Vec::new();
        if reader.version.lt_tuple2(6000, 6) {
            let cnt = reader.read_checked_count(4)?;
            packed_sprites.reserve(cnt);
            for _ in 0..cnt {
                packed_sprites.push(PPtr::read(reader)?);
            }
            packed_sprite_names_to_index = reader.read_string_array()?;
        }

        let map_cnt = reader.read_checked_count(24)?;
        let mut render_data_map = Vec::with_capacity(map_cnt);
        for _ in 0..map_cnt {
            let guid = reader.read_guid16()?;
            let id = reader.read_i64()?;
            let data = SpriteAtlasData::read(reader)?;
            render_data_map.push(((guid, id), data));
        }

        let tag = reader.read_aligned_string()?;
        let is_variant = reader.read_bool()?;
        reader.align4();

        if reader.version.ge_tuple2(6000, 5) {
            let _guid = reader.read_guid16()?;
        }

        Ok(Self {
            name: base.name,
            packed_sprites,
            packed_sprite_names_to_index,
            render_data_map,
            tag,
            is_variant,
        })
    }
}
