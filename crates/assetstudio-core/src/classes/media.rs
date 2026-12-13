use crate::class_id::ClassIDType;
use crate::classes::base::NamedObjectBase;
use crate::classes::PPtr;
use crate::error::Result;
use crate::io::resource_reader::{ResourceData, ResourceRegistry};
use crate::serialized::ObjectReader;
use crate::unity_version::UnityVersion;
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[repr(i32)]
pub enum FMODSoundType {
    Unknown = 0,
    ACC = 1,
    AIFF = 2,
    ASF = 3,
    FLAC = 7,
    FSB = 8,
    IT = 10,
    MOD = 12,
    MPEG = 13,
    OGGVORBIS = 14,
    S3M = 17,
    WAV = 20,
    XM = 21,
    XMA = 22,
    VAG = 23,
    AUDIOQUEUE = 24,
}

impl FMODSoundType {
    pub fn from_i32(v: i32) -> Self {
        match v {
            1 => Self::ACC,
            2 => Self::AIFF,
            3 => Self::ASF,
            7 => Self::FLAC,
            8 => Self::FSB,
            10 => Self::IT,
            12 => Self::MOD,
            13 => Self::MPEG,
            14 => Self::OGGVORBIS,
            17 => Self::S3M,
            20 => Self::WAV,
            21 => Self::XM,
            22 => Self::XMA,
            23 => Self::VAG,
            24 => Self::AUDIOQUEUE,
            _ => Self::Unknown,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[repr(i32)]
pub enum AudioCompressionFormat {
    PCM = 0,
    Vorbis = 1,
    ADPCM = 2,
    MP3 = 3,
    PSMVAG = 4,
    HEVAG = 5,
    XMA = 6,
    AAC = 7,
    GCADPCM = 8,
    ATRAC9 = 9,
}

impl AudioCompressionFormat {
    pub fn from_i32(v: i32) -> Self {
        match v {
            0 => Self::PCM,
            1 => Self::Vorbis,
            2 => Self::ADPCM,
            3 => Self::MP3,
            4 => Self::PSMVAG,
            5 => Self::HEVAG,
            6 => Self::XMA,
            7 => Self::AAC,
            8 => Self::GCADPCM,
            9 => Self::ATRAC9,
            _ => Self::PCM,
        }
    }
}

#[derive(Debug, Clone)]
pub struct AudioClip {
    pub name: String,
    pub format: i32,
    pub sound_type: FMODSoundType,
    pub is_3d: bool,
    pub use_hardware: bool,
    pub load_type: i32,
    pub channels: i32,
    pub frequency: i32,
    pub bits_per_sample: i32,
    pub length: f32,
    pub is_tracker_format: bool,
    pub subsound_index: i32,
    pub preload_audio_data: bool,
    pub load_in_background: bool,
    pub legacy_3d: bool,
    pub compression_format: AudioCompressionFormat,
    pub source: String,
    pub offset: i64,
    pub size: i64,
    pub audio_data: ResourceData,
    pub version: UnityVersion,
}

impl AudioClip {
    pub fn is_legacy_raw_wav(&self) -> bool {
        self.version.lt_tuple2(2, 6) && self.format > 0 && self.format < 5
    }

    pub fn read(
        reader: &mut ObjectReader,
        full_name: &str,
        source_scope: &str,
        assets_dir: &Path,
        registry: &Arc<ResourceRegistry>,
    ) -> Result<Self> {
        let base = NamedObjectBase::read(reader)?;
        let mut format = 0;
        let mut sound_type = FMODSoundType::Unknown;
        let mut is_3d = false;
        let mut use_hardware = false;
        let mut load_type = 0;
        let mut channels = 0;
        let mut frequency = 0;
        let mut bits_per_sample = 0;
        let mut length = 0.0f32;
        let mut is_tracker_format = false;
        let mut subsound_index = 0;
        let mut preload_audio_data = false;
        let mut load_in_background = false;
        let mut legacy_3d = false;
        let mut compression_format = AudioCompressionFormat::PCM;
        let mut source = String::new();
        let mut offset = 0i64;
        let size;

        if reader.version.lt_major(5) {
            if reader.version.eq_tuple2(2, 0) {
                let _decompress = reader.read_bool()?;
            }
            format = reader.read_i32()?;
            if reader.version.lt_tuple2(2, 6) {
                length = reader.read_f32()?;
                frequency = reader.read_i32()?;
                let _sz = reader.read_i32()?;
                if reader.version.ge_tuple2(2, 1) {
                    let _decompress = reader.read_bool()?;
                    reader.align4();
                }
                let typeless_sz = reader.read_i32()?;
                size = if typeless_sz > 0 {
                    typeless_sz as i64
                } else {
                    reader.remaining().max(0)
                };
                if format != 5 {
                    channels = (format + 1) / 2;
                    bits_per_sample = if format == 1 { 8 } else { 16 };
                }
            } else {
                sound_type = FMODSoundType::from_i32(reader.read_i32()?);
                is_3d = reader.read_bool()?;
                use_hardware = reader.read_bool()?;
                reader.align4();
                if reader.version.ge_tuple2(3, 2) {
                    let _stream = reader.read_i32()?;
                    size = reader.read_i32()? as i64;
                    let tsize = if size % 4 != 0 {
                        size + 4 - (size % 4)
                    } else {
                        size
                    };
                    if reader.remaining() != tsize {
                        offset = reader.read_u32()? as i64;
                        source = format!("{full_name}.resS");
                    }
                } else {
                    size = reader.read_i32()? as i64;
                }
            }
        } else {
            load_type = reader.read_i32()?;
            channels = reader.read_i32()?;
            frequency = reader.read_i32()?;
            bits_per_sample = reader.read_i32()?;
            length = reader.read_f32()?;
            is_tracker_format = reader.read_bool()?;
            reader.align4();
            subsound_index = reader.read_i32()?;
            preload_audio_data = reader.read_bool()?;
            load_in_background = reader.read_bool()?;
            legacy_3d = reader.read_bool()?;
            reader.align4();
            source = reader.read_aligned_string()?;
            offset = reader.read_i64()?;
            size = reader.read_i64()?;
            compression_format = AudioCompressionFormat::from_i32(reader.read_i32()?);
        }

        let audio_data = if !source.is_empty() {
            ResourceData::external_scoped(
                source.clone(),
                assets_dir.to_path_buf(),
                source_scope.to_string(),
                offset.max(0) as u64,
                size.max(0) as u64,
                ClassIDType::AudioClip,
                reader.version.clone(),
                Arc::clone(registry),
                reader.reader.endian,
            )
        } else {
            ResourceData::inline(
                reader.reader.source().clone(),
                reader.position(),
                size.max(0) as u64,
                reader.reader.endian,
            )
        };

        Ok(Self {
            name: base.name,
            format,
            sound_type,
            is_3d,
            use_hardware,
            load_type,
            channels,
            frequency,
            bits_per_sample,
            length,
            is_tracker_format,
            subsound_index,
            preload_audio_data,
            load_in_background,
            legacy_3d,
            compression_format,
            source,
            offset,
            size,
            audio_data,
            version: reader.version.clone(),
        })
    }
}

#[derive(Debug, Clone)]
pub struct MovieTexture {
    pub name: String,
    pub is_loop: bool,
    pub audio_clip: PPtr,
    pub movie_data: Vec<u8>,
}

impl MovieTexture {
    pub fn read(reader: &mut ObjectReader) -> Result<Self> {
        let base = NamedObjectBase::read(reader)?;
        if reader.version.ge_tuple2(2017, 3) {
            if reader.version.lt_tuple2(2023, 2) {
                let _ = reader.read_i32()?;
                let _ = reader.read_bool()?;
            }
            if reader.version.ge_tuple2(2020, 2) {
                let _ = reader.read_bool()?;
            }
            reader.align4();
        }
        if reader.version.ge_tuple2(2019, 3) {
            return Ok(Self {
                name: base.name,
                is_loop: false,
                audio_clip: PPtr::default(),
                movie_data: Vec::new(),
            });
        }
        let is_loop = reader.read_bool()?;
        let (audio_clip, movie_data) = if reader.version.ge_tuple2(2, 1) {
            reader.align4();
            let clip = PPtr::read(reader)?;
            let data = reader.read_byte_array()?;
            (clip, data)
        } else {
            let data = reader.read_byte_array()?;
            let clip = PPtr::read(reader)?;
            (clip, data)
        };
        Ok(Self {
            name: base.name,
            is_loop,
            audio_clip,
            movie_data,
        })
    }
}

#[derive(Debug, Clone)]
pub struct VideoClip {
    pub name: String,
    pub original_path: String,
    pub width: u32,
    pub height: u32,
    pub frame_rate: f64,
    pub frame_count: u64,
    pub format: i32,
    pub has_split_alpha: bool,
    pub source: String,
    pub video_data: ResourceData,
}

impl VideoClip {
    pub fn read(
        reader: &mut ObjectReader,
        source_scope: &str,
        assets_dir: &Path,
        registry: &Arc<ResourceRegistry>,
    ) -> Result<Self> {
        let base = NamedObjectBase::read(reader)?;
        let original_path = reader.read_aligned_string()?;
        let _proxy_w = reader.read_u32()?;
        let _proxy_h = reader.read_u32()?;
        let width = reader.read_u32()?;
        let height = reader.read_u32()?;
        if reader.version.ge_tuple2(2017, 2) {
            let _num = reader.read_u32()?;
            let _den = reader.read_u32()?;
        }
        let frame_rate = reader.read_f64()?;
        let frame_count = reader.read_u64()?;
        let format = reader.read_i32()?;
        let _audio_ch = reader.read_u16_array()?;
        reader.align4();
        let _audio_sr = reader.read_u32_array()?;
        let _audio_lang = reader.read_string_array()?;
        if reader.version.ge_major(2020) {
            let cnt = reader.read_checked_count(4)?;
            for _ in 0..cnt {
                let _ = PPtr::read(reader)?;
            }
        }
        let source = reader.read_aligned_string()?;
        let offset = reader.read_i64()?;
        let size = reader.read_i64()?;
        let has_split_alpha = reader.read_bool()?;
        if reader.version.ge_major(2020) && reader.remaining() >= 1 {
            let _srgb = reader.read_bool()?;
        }

        let video_data = if !source.is_empty() {
            ResourceData::external_scoped(
                source.clone(),
                assets_dir.to_path_buf(),
                source_scope.to_string(),
                offset.max(0) as u64,
                size.max(0) as u64,
                ClassIDType::VideoClip,
                reader.version.clone(),
                Arc::clone(registry),
                reader.reader.endian,
            )
        } else {
            ResourceData::inline(
                reader.reader.source().clone(),
                reader.position(),
                size.max(0) as u64,
                reader.reader.endian,
            )
        };

        Ok(Self {
            name: base.name,
            original_path,
            width,
            height,
            frame_rate,
            frame_count,
            format,
            has_split_alpha,
            source,
            video_data,
        })
    }
}

#[derive(Debug, Clone)]
pub struct Font {
    pub name: String,
    pub font_data: Vec<u8>,
}

impl Font {
    pub fn read(reader: &mut ObjectReader) -> Result<Self> {
        let base = NamedObjectBase::read(reader)?;
        if reader.version.ge_tuple2(5, 5) {
            let _line_spacing = reader.read_f32()?;
            let _default_mat = PPtr::read(reader)?;
            let _font_size = reader.read_f32()?;
            let _texture = PPtr::read(reader)?;
            let _ascii_offset = reader.read_i32()?;
            let _tracking = reader.read_f32()?;
            let _char_spacing = reader.read_i32()?;
            let _char_padding = reader.read_i32()?;
            let _convert_case = reader.read_i32()?;
            let char_rects_cnt = reader.read_checked_count(44)?;
            reader.skip((char_rects_cnt * 44) as u64)?;
            let kern_cnt = reader.read_checked_count(8)?;
            reader.skip((kern_cnt * 8) as u64)?;
            let _pixel_scale = reader.read_f32()?;
            let font_data_size = reader.read_i32()?;
            let font_data = if font_data_size > 0 {
                reader.read_bytes(font_data_size as usize)?
            } else {
                Vec::new()
            };
            Ok(Self {
                name: base.name,
                font_data,
            })
        } else {
            let _ascii_offset = reader.read_i32()?;
            if reader.version.le_major(3) {
                let _fcx = reader.read_i32()?;
                let _fcy = reader.read_i32()?;
            }
            let _kerning = reader.read_f32()?;
            let _line_spacing = reader.read_f32()?;
            if reader.version.le_major(3) {
                let pck_cnt = reader.read_checked_count(8)?;
                reader.skip((pck_cnt * 8) as u64)?;
            } else {
                let _char_spacing = reader.read_i32()?;
                let _char_padding = reader.read_i32()?;
            }
            let _convert_case = reader.read_i32()?;
            let _default_mat = PPtr::read(reader)?;
            let char_rects_cnt = reader.read_checked_count(40)?;
            for _ in 0..char_rects_cnt {
                let _idx = reader.read_i32()?;
                let _uv = reader.read_rectf()?;
                let _vert = reader.read_rectf()?;
                let _w = reader.read_f32()?;
                if reader.version.ge_major(4) {
                    let _flipped = reader.read_bool()?;
                    reader.align4();
                }
            }
            let _texture = PPtr::read(reader)?;
            let kern_cnt = reader.read_checked_count(8)?;
            reader.skip((kern_cnt * 8) as u64)?;
            if reader.version.le_major(3) {
                let _grid = reader.read_bool()?;
                reader.align4();
            } else {
                let _pixel_scale = reader.read_f32()?;
            }
            let font_data_size = reader.read_i32()?;
            let font_data = if font_data_size > 0 {
                reader.read_bytes(font_data_size as usize)?
            } else {
                Vec::new()
            };
            Ok(Self {
                name: base.name,
                font_data,
            })
        }
    }
}

#[derive(Debug, Clone)]
pub struct TextAsset {
    pub name: String,
    pub script: Vec<u8>,
}

impl TextAsset {
    pub fn read(reader: &mut ObjectReader) -> Result<Self> {
        let base = NamedObjectBase::read(reader)?;
        let script = reader.read_byte_array()?;
        Ok(Self {
            name: base.name,
            script,
        })
    }
}
