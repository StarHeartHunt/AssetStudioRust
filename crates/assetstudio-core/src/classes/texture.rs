use crate::class_id::ClassIDType;
use crate::classes::base::NamedObjectBase;
use crate::classes::container::StreamingInfo;
use crate::classes::graphics_format::GraphicsFormat;
use crate::error::{AssetStudioError, Result};
use crate::io::resource_reader::{ResourceData, ResourceRegistry};
use crate::serialized::ObjectReader;
use crate::typetree::helper::read_type_value;
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::Arc;

#[allow(non_camel_case_types)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(i32)]
pub enum TextureFormat {
    Unknown = 0,
    Alpha8 = 1,
    ARGB4444 = 2,
    RGB24 = 3,
    RGBA32 = 4,
    ARGB32 = 5,
    ARGBFloat = 6,
    RGB565 = 7,
    BGR24 = 8,
    R16 = 9,
    DXT1 = 10,
    DXT3 = 11,
    DXT5 = 12,
    RGBA4444 = 13,
    BGRA32 = 14,
    RHalf = 15,
    RGHalf = 16,
    RGBAHalf = 17,
    RFloat = 18,
    RGFloat = 19,
    RGBAFloat = 20,
    YUY2 = 21,
    RGB9e5Float = 22,
    RGBFloat = 23,
    BC6H = 24,
    BC7 = 25,
    BC4 = 26,
    BC5 = 27,
    DXT1Crunched = 28,
    DXT5Crunched = 29,
    PVRTC_RGB2 = 30,
    PVRTC_RGBA2 = 31,
    PVRTC_RGB4 = 32,
    PVRTC_RGBA4 = 33,
    ETC_RGB4 = 34,
    ATC_RGB4 = 35,
    ATC_RGBA8 = 36,
    EAC_R = 41,
    EAC_R_SIGNED = 42,
    EAC_RG = 43,
    EAC_RG_SIGNED = 44,
    ETC2_RGB = 45,
    ETC2_RGBA1 = 46,
    ETC2_RGBA8 = 47,
    ASTC_RGB_4x4 = 48,
    ASTC_RGB_5x5 = 49,
    ASTC_RGB_6x6 = 50,
    ASTC_RGB_8x8 = 51,
    ASTC_RGB_10x10 = 52,
    ASTC_RGB_12x12 = 53,
    ASTC_RGBA_4x4 = 54,
    ASTC_RGBA_5x5 = 55,
    ASTC_RGBA_6x6 = 56,
    ASTC_RGBA_8x8 = 57,
    ASTC_RGBA_10x10 = 58,
    ASTC_RGBA_12x12 = 59,
    ETC_RGB4_3DS = 60,
    ETC_RGBA8_3DS = 61,
    RG16 = 62,
    R8 = 63,
    ETC_RGB4Crunched = 64,
    ETC2_RGBA8Crunched = 65,
    ASTC_HDR_4x4 = 66,
    ASTC_HDR_5x5 = 67,
    ASTC_HDR_6x6 = 68,
    ASTC_HDR_8x8 = 69,
    ASTC_HDR_10x10 = 70,
    ASTC_HDR_12x12 = 71,
    RG32 = 72,
    RGB48 = 73,
    RGBA64 = 74,
    R8_SIGNED = 75,
    RG16_SIGNED = 76,
    RGB24_SIGNED = 77,
    RGBA32_SIGNED = 78,
    R16_SIGNED = 79,
    RG32_SIGNED = 80,
    RGB48_SIGNED = 81,
    RGBA64_SIGNED = 82,
    PNG_32_RGBA = 1075,
    PNG_24_RGB = 1076,
    PNG_8_RGBA = 1077,
    WebP_32 = 1078,
    WebP_24 = 1079,
}

impl TextureFormat {
    pub fn from_i32(v: i32) -> Self {
        match v {
            1 => Self::Alpha8,
            2 => Self::ARGB4444,
            3 => Self::RGB24,
            4 => Self::RGBA32,
            5 => Self::ARGB32,
            6 => Self::ARGBFloat,
            7 => Self::RGB565,
            8 => Self::BGR24,
            9 => Self::R16,
            10 => Self::DXT1,
            11 => Self::DXT3,
            12 => Self::DXT5,
            13 => Self::RGBA4444,
            14 => Self::BGRA32,
            15 => Self::RHalf,
            16 => Self::RGHalf,
            17 => Self::RGBAHalf,
            18 => Self::RFloat,
            19 => Self::RGFloat,
            20 => Self::RGBAFloat,
            21 => Self::YUY2,
            22 => Self::RGB9e5Float,
            23 => Self::RGBFloat,
            24 => Self::BC6H,
            25 => Self::BC7,
            26 => Self::BC4,
            27 => Self::BC5,
            28 => Self::DXT1Crunched,
            29 => Self::DXT5Crunched,
            30 => Self::PVRTC_RGB2,
            31 => Self::PVRTC_RGBA2,
            32 => Self::PVRTC_RGB4,
            33 => Self::PVRTC_RGBA4,
            34 => Self::ETC_RGB4,
            35 => Self::ATC_RGB4,
            36 => Self::ATC_RGBA8,
            41 => Self::EAC_R,
            42 => Self::EAC_R_SIGNED,
            43 => Self::EAC_RG,
            44 => Self::EAC_RG_SIGNED,
            45 => Self::ETC2_RGB,
            46 => Self::ETC2_RGBA1,
            47 => Self::ETC2_RGBA8,
            48 => Self::ASTC_RGB_4x4,
            49 => Self::ASTC_RGB_5x5,
            50 => Self::ASTC_RGB_6x6,
            51 => Self::ASTC_RGB_8x8,
            52 => Self::ASTC_RGB_10x10,
            53 => Self::ASTC_RGB_12x12,
            54 => Self::ASTC_RGBA_4x4,
            55 => Self::ASTC_RGBA_5x5,
            56 => Self::ASTC_RGBA_6x6,
            57 => Self::ASTC_RGBA_8x8,
            58 => Self::ASTC_RGBA_10x10,
            59 => Self::ASTC_RGBA_12x12,
            60 => Self::ETC_RGB4_3DS,
            61 => Self::ETC_RGBA8_3DS,
            62 => Self::RG16,
            63 => Self::R8,
            64 => Self::ETC_RGB4Crunched,
            65 => Self::ETC2_RGBA8Crunched,
            66 => Self::ASTC_HDR_4x4,
            67 => Self::ASTC_HDR_5x5,
            68 => Self::ASTC_HDR_6x6,
            69 => Self::ASTC_HDR_8x8,
            70 => Self::ASTC_HDR_10x10,
            71 => Self::ASTC_HDR_12x12,
            72 => Self::RG32,
            73 => Self::RGB48,
            74 => Self::RGBA64,
            75 => Self::R8_SIGNED,
            76 => Self::RG16_SIGNED,
            77 => Self::RGB24_SIGNED,
            78 => Self::RGBA32_SIGNED,
            79 => Self::R16_SIGNED,
            80 => Self::RG32_SIGNED,
            81 => Self::RGB48_SIGNED,
            82 => Self::RGBA64_SIGNED,
            1075 => Self::PNG_32_RGBA,
            1076 => Self::PNG_24_RGB,
            1077 => Self::PNG_8_RGBA,
            1078 => Self::WebP_32,
            1079 => Self::WebP_24,
            _ => Self::Unknown,
        }
    }

    pub fn to_tuanjie(self) -> Self {
        let raw = self as i32;
        if raw > Self::RGBA64 as i32 && raw < 1000 {
            Self::from_i32(raw + 1000)
        } else {
            self
        }
    }

    pub fn is_png(self) -> bool {
        matches!(
            self,
            Self::PNG_32_RGBA | Self::PNG_24_RGB | Self::PNG_8_RGBA
        )
    }

    pub fn is_webp(self) -> bool {
        matches!(self, Self::WebP_32 | Self::WebP_24)
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GLTextureSettings {
    pub filter_mode: i32,
    pub aniso: i32,
    pub mip_bias: f32,
    pub wrap_mode: i32,
    pub wrap_v: i32,
    pub wrap_w: i32,
}

impl GLTextureSettings {
    pub fn read(reader: &mut ObjectReader) -> Result<Self> {
        let filter_mode = reader.read_i32()?;
        let aniso = reader.read_i32()?;
        let mip_bias = reader.read_f32()?;
        let (wrap_mode, wrap_v, wrap_w) = if reader.version.ge_major(2017) {
            (reader.read_i32()?, reader.read_i32()?, reader.read_i32()?)
        } else {
            let wm = reader.read_i32()?;
            (wm, wm, wm)
        };
        Ok(Self {
            filter_mode,
            aniso,
            mip_bias,
            wrap_mode,
            wrap_v,
            wrap_w,
        })
    }

    pub fn from_json(v: &serde_json::Value) -> Self {
        let wrap_u = v
            .get("m_WrapU")
            .or_else(|| v.get("m_WrapMode"))
            .and_then(|x| x.as_i64())
            .unwrap_or(0) as i32;
        Self {
            filter_mode: v.get("m_FilterMode").and_then(|x| x.as_i64()).unwrap_or(0) as i32,
            aniso: v.get("m_Aniso").and_then(|x| x.as_i64()).unwrap_or(0) as i32,
            mip_bias: v.get("m_MipBias").and_then(|x| x.as_f64()).unwrap_or(0.0) as f32,
            wrap_mode: wrap_u,
            wrap_v: v
                .get("m_WrapV")
                .and_then(|x| x.as_i64())
                .unwrap_or(wrap_u as i64) as i32,
            wrap_w: v
                .get("m_WrapW")
                .and_then(|x| x.as_i64())
                .unwrap_or(wrap_u as i64) as i32,
        }
    }
}

fn read_texture_base(reader: &mut ObjectReader) -> Result<String> {
    let base = NamedObjectBase::read(reader)?;
    if reader.version.ge_tuple2(2017, 3) {
        if reader.version.lt_tuple2(2023, 2) {
            let _forced_fallback_format = reader.read_i32()?;
            let _downscale_fallback = reader.read_bool()?;
        }
        if reader.version.ge_tuple2(2020, 2) {
            let _is_alpha_channel_optional = reader.read_bool()?;
        }
        reader.align4();
    }
    Ok(base.name)
}

#[derive(Debug, Clone)]
pub struct Texture2D {
    pub name: String,
    pub width: i32,
    pub height: i32,
    pub complete_image_size: u32,
    pub texture_format: TextureFormat,
    pub mip_count: i32,
    pub is_readable: bool,
    pub image_count: i32,
    pub texture_dimension: i32,
    pub texture_settings: GLTextureSettings,
    pub lightmap_format: i32,
    pub color_space: i32,
    pub platform_blob: Vec<u8>,
    pub stream_data: StreamingInfo,
    pub image_data: ResourceData,
    pub platform: crate::build_target::BuildTarget,
    pub version: crate::unity_version::UnityVersion,
}

// Stripped trees can contain only the root or a subset of the fields.
// Returning an error here lets the caller use the versioned binary reader.
fn texture_fields(
    reader: &mut ObjectReader,
    tt: &crate::typetree::TypeTree,
    format_field: &str,
) -> Result<serde_json::Value> {
    reader.reset();
    let value = read_type_value(tt, &mut reader.reader, &reader.version)?;
    if value.get("m_Width").is_none()
        || value.get("m_Height").is_none()
        || value.get(format_field).is_none()
        || (value
            .get("image data")
            .and_then(|d| d.get("Size"))
            .is_none()
            && value
                .get("m_StreamData")
                .and_then(|s| s.get("path"))
                .and_then(|p| p.as_str())
                .is_none_or(str::is_empty))
    {
        return Err(AssetStudioError::InvalidData(
            "incomplete texture TypeTree".into(),
        ));
    }
    Ok(value)
}

fn legacy_mip_count(width: i32, height: i32, mip_map: bool) -> i32 {
    if mip_map {
        width.max(height).max(1).ilog2() as i32 + 1
    } else {
        1
    }
}

impl Texture2D {
    pub fn read(
        reader: &mut ObjectReader,
        source_scope: &str,
        assets_dir: &Path,
        registry: &Arc<ResourceRegistry>,
        parse_by_typetree: bool,
    ) -> Result<Self> {
        if parse_by_typetree {
            let st = reader.serialized_type.clone();
            if let Some(tt) = st.as_ref().and_then(|s| s.type_tree.as_ref()) {
                if let Ok(tex) =
                    Self::read_from_typetree(reader, tt, source_scope, assets_dir, registry)
                {
                    return Ok(tex);
                }
            }
        }
        Self::read_binary(reader, source_scope, assets_dir, registry)
    }

    fn read_from_typetree(
        reader: &mut ObjectReader,
        tt: &crate::typetree::TypeTree,
        source_scope: &str,
        assets_dir: &Path,
        registry: &Arc<ResourceRegistry>,
    ) -> Result<Self> {
        let val = texture_fields(reader, tt, "m_TextureFormat")?;
        let name = val
            .get("m_Name")
            .and_then(|x| x.as_str())
            .unwrap_or_default()
            .to_string();
        let width = val.get("m_Width").and_then(|x| x.as_i64()).unwrap_or(0) as i32;
        let height = val.get("m_Height").and_then(|x| x.as_i64()).unwrap_or(0) as i32;
        let complete_image_size = val
            .get("m_CompleteImageSize")
            .and_then(|x| x.as_u64())
            .unwrap_or(0) as u32;
        let raw_fmt = val
            .get("m_TextureFormat")
            .and_then(|x| x.as_i64())
            .unwrap_or(0) as i32;
        let mut texture_format = TextureFormat::from_i32(raw_fmt);
        if reader.version.is_tuanjie() && reader.version.ge_tuple4(2022, 3, 62, 8) {
            texture_format = texture_format.to_tuanjie();
        }
        let mip_count = val
            .get("m_MipCount")
            .and_then(|x| x.as_i64())
            .unwrap_or_else(|| {
                let enabled = val
                    .get("m_MipMap")
                    .and_then(|x| x.as_bool())
                    .unwrap_or(false);
                i64::from(legacy_mip_count(width, height, enabled))
            }) as i32;
        let is_readable = val
            .get("m_IsReadable")
            .and_then(|x| x.as_bool())
            .unwrap_or(false);
        let image_count = val
            .get("m_ImageCount")
            .and_then(|x| x.as_i64())
            .unwrap_or(1) as i32;
        let texture_dimension = val
            .get("m_TextureDimension")
            .and_then(|x| x.as_i64())
            .unwrap_or(2) as i32;
        let texture_settings = val
            .get("m_TextureSettings")
            .map(GLTextureSettings::from_json)
            .unwrap_or_default();
        let lightmap_format = val
            .get("m_LightmapFormat")
            .and_then(|x| x.as_i64())
            .unwrap_or(0) as i32;
        let color_space = val
            .get("m_ColorSpace")
            .and_then(|x| x.as_i64())
            .unwrap_or(0) as i32;

        let platform_blob = extract_byte_vec(val.get("m_PlatformBlob"));
        let stream_data = val
            .get("m_StreamData")
            .map(StreamingInfo::from_json)
            .unwrap_or_default();

        let (img_offset, img_size) = val
            .get("image data")
            .map(|d| {
                let off = d.get("Offset").and_then(|x| x.as_u64()).unwrap_or(0);
                let sz = d.get("Size").and_then(|x| x.as_u64()).unwrap_or(0);
                (off, sz)
            })
            .unwrap_or((0, 0));

        let image_data = if !stream_data.path.is_empty() {
            ResourceData::external_scoped(
                stream_data.path.clone(),
                assets_dir.to_path_buf(),
                source_scope.to_string(),
                stream_data.offset,
                stream_data.size as u64,
                ClassIDType::Texture2D,
                reader.version.clone(),
                Arc::clone(registry),
                reader.reader.endian,
            )
        } else {
            ResourceData::inline(
                reader.reader.source().clone(),
                img_offset,
                img_size,
                reader.reader.endian,
            )
        };

        Ok(Self {
            name,
            width,
            height,
            complete_image_size,
            texture_format,
            mip_count,
            is_readable,
            image_count,
            texture_dimension,
            texture_settings,
            lightmap_format,
            color_space,
            platform_blob,
            stream_data,
            image_data,
            platform: reader.platform,
            version: reader.version.clone(),
        })
    }

    fn read_binary(
        reader: &mut ObjectReader,
        source_scope: &str,
        assets_dir: &Path,
        registry: &Arc<ResourceRegistry>,
    ) -> Result<Self> {
        reader.reset();
        let name = read_texture_base(reader)?;
        let width = reader.read_i32()?;
        let height = reader.read_i32()?;
        let complete_image_size = reader.read_u32()?;

        if reader.version.ge_major(2020) {
            let _mips_stripped = reader.read_i32()?;
        }

        if reader.version.is_tuanjie() && reader.version.ge_tuple4(2022, 3, 2, 8) {
            let _web_streaming = reader.read_bool()?;
            reader.align4();
            let _priority_level = reader.read_i32()?;
            let _uploaded_mode = reader.read_i32()?;
            let _ds_size = reader.read_u32()?;
            let _ds_path = reader.read_aligned_string()?;
        }

        let raw_fmt = reader.read_i32()?;
        let mut texture_format = TextureFormat::from_i32(raw_fmt);

        if reader.version.is_tuanjie() && reader.version.ge_tuple3(2022, 3, 62) {
            let cnt = reader.read_checked_count(1)?;
            reader.skip(cnt as u64)?;
            reader.align4();
            if reader.version.ge_tuple4(2022, 3, 62, 8) {
                texture_format = texture_format.to_tuanjie();
            }
        }

        let mip_count = if reader.version.lt_tuple2(5, 2) {
            legacy_mip_count(width, height, reader.read_bool()?)
        } else {
            reader.read_i32()?
        };

        let is_readable = if reader.version.ge_tuple2(2, 6) {
            reader.read_bool()?
        } else {
            false
        };

        if reader.version.ge_major(2020) {
            let _is_pre_processed = reader.read_bool()?;
        }
        if reader.version.ge_tuple2(2019, 3) {
            if reader.version.ge_tuple2(2022, 2) {
                let _ignore_mipmap_limit = reader.read_bool()?;
                reader.align4();
            } else {
                let _ignore_master_texture_limit = reader.read_bool()?;
            }
        }
        if reader.version.ge_major(3) && reader.version.lt_tuple2(5, 5) {
            let _read_allowed = reader.read_bool()?;
        }
        if reader.version.ge_tuple2(2022, 2) {
            let _mipmap_limit_group_name = reader.read_aligned_string()?;
        }
        if reader.version.ge_tuple2(2018, 2) {
            let _streaming_mipmaps = reader.read_bool()?;
        }
        if reader.version.ge_tuple2(2, 1) {
            reader.align4();
        }
        if reader.version.ge_tuple2(2018, 2) {
            let _streaming_mipmaps_priority = reader.read_i32()?;
        }

        let image_count = reader.read_i32()?;
        let texture_dimension = reader.read_i32()?;
        let texture_settings = GLTextureSettings::read(reader)?;

        let lightmap_format = if reader.version.ge_major(3) {
            reader.read_i32()?
        } else {
            0
        };
        let color_space = if reader.version.ge_tuple2(3, 5) {
            reader.read_i32()?
        } else {
            0
        };

        let platform_blob = if reader.version.ge_tuple2(2020, 2) {
            let blob = reader.read_byte_array()?;
            reader.align4();
            blob
        } else {
            Vec::new()
        };

        let image_data_size = reader.read_checked_count(1)?;
        let data_pos = reader.position();
        let mut stream_data = StreamingInfo::default();
        if image_data_size == 0 && reader.version.ge_tuple2(5, 3) {
            stream_data = StreamingInfo::read(reader)?;
        }

        let image_data = if !stream_data.path.is_empty() {
            ResourceData::external_scoped(
                stream_data.path.clone(),
                assets_dir.to_path_buf(),
                source_scope.to_string(),
                stream_data.offset,
                stream_data.size as u64,
                ClassIDType::Texture2D,
                reader.version.clone(),
                Arc::clone(registry),
                reader.reader.endian,
            )
        } else {
            ResourceData::inline(
                reader.reader.source().clone(),
                data_pos,
                image_data_size as u64,
                reader.reader.endian,
            )
        };

        Ok(Self {
            name,
            width,
            height,
            complete_image_size,
            texture_format,
            mip_count,
            is_readable,
            image_count,
            texture_dimension,
            texture_settings,
            lightmap_format,
            color_space,
            platform_blob,
            stream_data,
            image_data,
            platform: reader.platform,
            version: reader.version.clone(),
        })
    }
}

#[derive(Debug, Clone)]
pub struct Texture2DArray {
    pub name: String,
    pub color_space: i32,
    pub graphics_format: GraphicsFormat,
    pub width: i32,
    pub height: i32,
    pub depth: i32,
    pub mip_count: i32,
    pub data_size: u32,
    pub texture_settings: GLTextureSettings,
    pub is_readable: bool,
    pub stream_data: StreamingInfo,
    pub image_data: ResourceData,
    pub platform: crate::build_target::BuildTarget,
    pub version: crate::unity_version::UnityVersion,
}

impl Texture2DArray {
    pub fn read(
        reader: &mut ObjectReader,
        source_scope: &str,
        assets_dir: &Path,
        registry: &Arc<ResourceRegistry>,
        parse_by_typetree: bool,
    ) -> Result<Self> {
        if parse_by_typetree {
            let st = reader.serialized_type.clone();
            if let Some(tt) = st.as_ref().and_then(|s| s.type_tree.as_ref()) {
                if let Ok(arr) =
                    Self::read_from_typetree(reader, tt, source_scope, assets_dir, registry)
                {
                    return Ok(arr);
                }
            }
        }
        Self::read_binary(reader, source_scope, assets_dir, registry)
    }

    fn read_from_typetree(
        reader: &mut ObjectReader,
        tt: &crate::typetree::TypeTree,
        source_scope: &str,
        assets_dir: &Path,
        registry: &Arc<ResourceRegistry>,
    ) -> Result<Self> {
        let val = texture_fields(reader, tt, "m_Format")?;
        let name = val
            .get("m_Name")
            .and_then(|x| x.as_str())
            .unwrap_or_default()
            .to_string();
        let color_space = val
            .get("m_ColorSpace")
            .and_then(|x| x.as_i64())
            .unwrap_or(0) as i32;
        let graphics_format = GraphicsFormat::from_i32(
            val.get("m_Format").and_then(|x| x.as_i64()).unwrap_or(0) as i32,
        );
        let width = val.get("m_Width").and_then(|x| x.as_i64()).unwrap_or(0) as i32;
        let height = val.get("m_Height").and_then(|x| x.as_i64()).unwrap_or(0) as i32;
        let depth = val.get("m_Depth").and_then(|x| x.as_i64()).unwrap_or(0) as i32;
        let mip_count = val.get("m_MipCount").and_then(|x| x.as_i64()).unwrap_or(1) as i32;
        let data_size = val.get("m_DataSize").and_then(|x| x.as_u64()).unwrap_or(0) as u32;
        let texture_settings = val
            .get("m_TextureSettings")
            .map(GLTextureSettings::from_json)
            .unwrap_or_default();
        let is_readable = val
            .get("m_IsReadable")
            .and_then(|x| x.as_bool())
            .unwrap_or(false);
        let stream_data = val
            .get("m_StreamData")
            .map(StreamingInfo::from_json)
            .unwrap_or_default();
        let (img_offset, img_size) = val
            .get("image data")
            .map(|d| {
                (
                    d.get("Offset").and_then(|x| x.as_u64()).unwrap_or(0),
                    d.get("Size").and_then(|x| x.as_u64()).unwrap_or(0),
                )
            })
            .unwrap_or((0, 0));

        let image_data = if !stream_data.path.is_empty() {
            ResourceData::external_scoped(
                stream_data.path.clone(),
                assets_dir.to_path_buf(),
                source_scope.to_string(),
                stream_data.offset,
                stream_data.size as u64,
                ClassIDType::Texture2DArray,
                reader.version.clone(),
                Arc::clone(registry),
                reader.reader.endian,
            )
        } else {
            ResourceData::inline(
                reader.reader.source().clone(),
                img_offset,
                img_size,
                reader.reader.endian,
            )
        };

        Ok(Self {
            name,
            color_space,
            graphics_format,
            width,
            height,
            depth,
            mip_count,
            data_size,
            texture_settings,
            is_readable,
            stream_data,
            image_data,
            platform: reader.platform,
            version: reader.version.clone(),
        })
    }

    fn read_binary(
        reader: &mut ObjectReader,
        source_scope: &str,
        assets_dir: &Path,
        registry: &Arc<ResourceRegistry>,
    ) -> Result<Self> {
        reader.reset();
        let name = read_texture_base(reader)?;
        let mut color_space = 0;
        let mut graphics_format = GraphicsFormat::None;
        if reader.version.ge_major(2019) {
            color_space = reader.read_i32()?;
            graphics_format = GraphicsFormat::from_i32(reader.read_i32()?);
        }
        let width = reader.read_i32()?;
        let height = reader.read_i32()?;
        let depth = reader.read_i32()?;
        if reader.version.lt_major(2019) {
            graphics_format = GraphicsFormat::from_i32(reader.read_i32()?);
        }
        let mip_count = reader.read_i32()?;
        if reader.version.ge_tuple2(2023, 2) {
            let _mips_stripped = reader.read_i32()?;
        }
        let data_size = reader.read_u32()?;
        let texture_settings = GLTextureSettings::read(reader)?;
        if reader.version.lt_major(2019) {
            color_space = reader.read_i32()?;
        }
        if reader.version.ge_tuple2(2020, 2) {
            let _usage_mode = reader.read_i32()?;
        }
        let is_readable = reader.read_bool()?;
        if reader.version.gt_tuple2(2023, 2) {
            let _ignore_mipmap_limit = reader.read_bool()?;
            reader.align4();
            let _mipmap_limit_group_name = reader.read_aligned_string()?;
        } else {
            reader.align4();
        }
        let image_data_size = reader.read_checked_count(1)?;
        let data_pos = reader.position();
        let mut stream_data = StreamingInfo::default();
        if image_data_size == 0 && reader.version.ge_tuple2(5, 6) {
            stream_data = StreamingInfo::read(reader)?;
        }
        let image_data = if !stream_data.path.is_empty() {
            ResourceData::external_scoped(
                stream_data.path.clone(),
                assets_dir.to_path_buf(),
                source_scope.to_string(),
                stream_data.offset,
                stream_data.size as u64,
                ClassIDType::Texture2DArray,
                reader.version.clone(),
                Arc::clone(registry),
                reader.reader.endian,
            )
        } else {
            ResourceData::inline(
                reader.reader.source().clone(),
                data_pos,
                image_data_size as u64,
                reader.reader.endian,
            )
        };

        Ok(Self {
            name,
            color_space,
            graphics_format,
            width,
            height,
            depth,
            mip_count,
            data_size,
            texture_settings,
            is_readable,
            stream_data,
            image_data,
            platform: reader.platform,
            version: reader.version.clone(),
        })
    }

    /// Synthesizes a `Texture2D` slice for layer `layer` (0..depth) matching AssetStudioMod's `Texture2DArrayImage`.
    pub fn slice_layer(&self, layer: usize) -> Option<Texture2D> {
        if self.depth <= 0 || layer >= self.depth as usize {
            return None;
        }
        let tex_fmt = self.graphics_format.to_texture_format()?;
        let slice_size = (self.data_size as u64) / (self.depth as u64);
        let slice_offset = (layer as u64) * slice_size;
        Some(Texture2D {
            name: format!("{}_{}", self.name, layer + 1),
            width: self.width,
            height: self.height,
            complete_image_size: slice_size as u32,
            texture_format: tex_fmt,
            mip_count: self.mip_count,
            is_readable: self.is_readable,
            image_count: 1,
            texture_dimension: 2,
            texture_settings: self.texture_settings.clone(),
            lightmap_format: 0,
            color_space: self.color_space,
            platform_blob: Vec::new(),
            stream_data: self.stream_data.clone(),
            image_data: self.image_data.slice_with_offset(slice_offset, slice_size),
            platform: self.platform,
            version: self.version.clone(),
        })
    }
}

fn extract_byte_vec(v: Option<&serde_json::Value>) -> Vec<u8> {
    match v {
        Some(serde_json::Value::Array(arr)) => arr
            .iter()
            .filter_map(|x| x.as_u64().map(|n| n as u8))
            .collect(),
        Some(serde_json::Value::String(s)) => {
            use base64::Engine;
            base64::engine::general_purpose::STANDARD
                .decode(s)
                .unwrap_or_default()
        }
        _ => Vec::new(),
    }
}
