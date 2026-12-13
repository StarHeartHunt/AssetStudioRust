use crate::build_target::BuildTarget;
use crate::class_id::ClassIDType;
use crate::error::{AssetStudioError, Result};
use crate::io::{ByteSource, EndianReader, EndianType};
use crate::math::{
    AABB, Color, Matrix4x4, MinMaxAABB, Quaternion, Rectf, Vector2, Vector3, Vector4,
};
use crate::serialized::header::SerializedFileFormatVersion;
use crate::serialized::types::{ObjectInfo, SerializedType};
use crate::unity_version::UnityVersion;
use std::sync::Arc;

#[derive(Debug, Clone)]
pub struct ObjectReader {
    pub reader: EndianReader,
    pub file_index: usize,
    pub path_id: i64,
    pub byte_start: u64,
    pub byte_size: u32,
    pub class_id: i32,
    pub class_type: ClassIDType,
    pub format_version: SerializedFileFormatVersion,
    pub version: UnityVersion,
    pub platform: BuildTarget,
    pub serialized_type: Option<Arc<SerializedType>>,
}

impl ObjectReader {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        source: ByteSource,
        endian: EndianType,
        file_index: usize,
        info: &ObjectInfo,
        format_version: SerializedFileFormatVersion,
        version: UnityVersion,
        platform: BuildTarget,
        serialized_type: Option<Arc<SerializedType>>,
    ) -> Self {
        // Keep absolute offsets (including TypelessData) but prevent vector,
        // string and TypeTree reads from spilling into the following object.
        let end = info
            .byte_start
            .saturating_add(i64::from(info.byte_size))
            .max(0) as u64;
        let bounded = source
            .slice(0, end.min(source.len()))
            .expect("clamped source range");
        let mut reader = EndianReader::new(bounded, endian);
        reader.set_position(info.byte_start as u64);
        Self {
            reader,
            file_index,
            path_id: info.path_id,
            byte_start: info.byte_start as u64,
            byte_size: info.byte_size,
            class_id: info.class_id,
            class_type: ClassIDType::from_i32(info.class_id),
            format_version,
            version,
            platform,
            serialized_type,
        }
    }

    #[inline]
    pub fn reset(&mut self) {
        self.reader.set_position(self.byte_start);
    }

    #[inline]
    pub fn position(&self) -> u64 {
        self.reader.position()
    }

    #[inline]
    pub fn set_position(&mut self, pos: u64) {
        self.reader.set_position(pos);
    }

    #[inline]
    pub fn end_pos(&self) -> u64 {
        self.byte_start + self.byte_size as u64
    }

    #[inline]
    pub fn remaining(&self) -> i64 {
        self.end_pos() as i64 - self.reader.position() as i64
    }

    #[inline]
    pub fn need_string_align(&self) -> bool {
        self.version.ge_tuple2(2, 1)
    }

    #[inline]
    pub fn align4(&mut self) {
        self.reader.align4();
    }

    #[inline]
    pub fn skip(&mut self, n: u64) -> Result<()> {
        if n as i64 > self.remaining() {
            return Err(AssetStudioError::UnexpectedEof(format!(
                "object skip({n}) exceeds remaining {}",
                self.remaining()
            )));
        }
        self.reader.skip(n)
    }

    pub fn read_raw_object_bytes(&mut self) -> Result<Vec<u8>> {
        self.reset();
        self.reader.read_bytes(self.byte_size as usize)
    }

    pub fn read_u8(&mut self) -> Result<u8> {
        self.reader.read_u8()
    }
    pub fn read_i8(&mut self) -> Result<i8> {
        self.reader.read_i8()
    }
    pub fn read_bool(&mut self) -> Result<bool> {
        self.reader.read_bool()
    }
    pub fn read_u16(&mut self) -> Result<u16> {
        if self.remaining() < 2 {
            return Err(AssetStudioError::UnexpectedEof("read_u16".into()));
        }
        self.reader.read_u16()
    }
    pub fn read_i16(&mut self) -> Result<i16> {
        if self.remaining() < 2 {
            return Err(AssetStudioError::UnexpectedEof("read_i16".into()));
        }
        self.reader.read_i16()
    }
    pub fn read_u32(&mut self) -> Result<u32> {
        if self.remaining() < 4 {
            return Err(AssetStudioError::UnexpectedEof("read_u32".into()));
        }
        self.reader.read_u32()
    }
    pub fn read_i32(&mut self) -> Result<i32> {
        if self.remaining() < 4 {
            return Err(AssetStudioError::UnexpectedEof("read_i32".into()));
        }
        self.reader.read_i32()
    }
    pub fn read_u64(&mut self) -> Result<u64> {
        if self.remaining() < 8 {
            return Err(AssetStudioError::UnexpectedEof("read_u64".into()));
        }
        self.reader.read_u64()
    }
    pub fn read_i64(&mut self) -> Result<i64> {
        if self.remaining() < 8 {
            return Err(AssetStudioError::UnexpectedEof("read_i64".into()));
        }
        self.reader.read_i64()
    }
    pub fn read_f32(&mut self) -> Result<f32> {
        if self.remaining() < 4 {
            return Err(AssetStudioError::UnexpectedEof("read_f32".into()));
        }
        self.reader.read_f32()
    }
    pub fn read_f64(&mut self) -> Result<f64> {
        if self.remaining() < 8 {
            return Err(AssetStudioError::UnexpectedEof("read_f64".into()));
        }
        self.reader.read_f64()
    }

    pub fn read_bytes(&mut self, n: usize) -> Result<Vec<u8>> {
        if n as i64 > self.remaining() {
            return Err(AssetStudioError::UnexpectedEof(format!(
                "requested {n} bytes with remaining {}",
                self.remaining()
            )));
        }
        self.reader.read_bytes(n)
    }

    pub fn read_checked_count(&mut self, elem_size: usize) -> Result<usize> {
        let c = self.read_i32()?;
        if c < 0 {
            return Err(AssetStudioError::InvalidData(format!(
                "negative array length {c}"
            )));
        }
        let cu = c as usize;
        let needed = (cu as i64).saturating_mul(elem_size as i64);
        if needed > self.remaining() {
            return Err(AssetStudioError::UnexpectedEof(format!(
                "array count {cu} * {elem_size} exceeds object remaining {}",
                self.remaining()
            )));
        }
        Ok(cu)
    }

    pub fn read_aligned_string(&mut self) -> Result<String> {
        self.reader.read_aligned_string(self.need_string_align())
    }

    pub fn read_string_array(&mut self) -> Result<Vec<String>> {
        let n = self.read_checked_count(4)?;
        let mut out = Vec::with_capacity(n);
        for _ in 0..n {
            out.push(self.read_aligned_string()?);
        }
        Ok(out)
    }

    pub fn read_byte_array(&mut self) -> Result<Vec<u8>> {
        let n = self.read_checked_count(1)?;
        self.read_bytes(n)
    }

    pub fn read_u16_array(&mut self) -> Result<Vec<u16>> {
        let n = self.read_checked_count(2)?;
        let mut out = Vec::with_capacity(n);
        for _ in 0..n {
            out.push(self.read_u16()?);
        }
        Ok(out)
    }

    pub fn read_i32_array(&mut self) -> Result<Vec<i32>> {
        let n = self.read_checked_count(4)?;
        let mut out = Vec::with_capacity(n);
        for _ in 0..n {
            out.push(self.read_i32()?);
        }
        Ok(out)
    }

    pub fn read_u32_array(&mut self) -> Result<Vec<u32>> {
        let n = self.read_checked_count(4)?;
        let mut out = Vec::with_capacity(n);
        for _ in 0..n {
            out.push(self.read_u32()?);
        }
        Ok(out)
    }

    pub fn read_f32_array(&mut self) -> Result<Vec<f32>> {
        let n = self.read_checked_count(4)?;
        let mut out = Vec::with_capacity(n);
        for _ in 0..n {
            out.push(self.read_f32()?);
        }
        Ok(out)
    }

    pub fn read_bool_array(&mut self) -> Result<Vec<bool>> {
        let n = self.read_checked_count(1)?;
        let mut out = Vec::with_capacity(n);
        for _ in 0..n {
            out.push(self.read_bool()?);
        }
        Ok(out)
    }

    pub fn read_u32_array_array(&mut self) -> Result<Vec<Vec<u32>>> {
        let n = self.read_checked_count(4)?;
        let mut out = Vec::with_capacity(n);
        for _ in 0..n {
            out.push(self.read_u32_array()?);
        }
        Ok(out)
    }

    pub fn read_vec2(&mut self) -> Result<Vector2> {
        self.reader.read_vec2()
    }
    pub fn read_vec3(&mut self) -> Result<Vector3> {
        self.reader.read_vec3()
    }
    pub fn read_vec4(&mut self) -> Result<Vector4> {
        self.reader.read_vec4()
    }
    pub fn read_quat(&mut self) -> Result<Quaternion> {
        self.reader.read_quat()
    }
    pub fn read_color4(&mut self) -> Result<Color> {
        self.reader.read_color4()
    }
    pub fn read_matrix4x4(&mut self) -> Result<Matrix4x4> {
        self.reader.read_matrix4x4()
    }
    pub fn read_rectf(&mut self) -> Result<Rectf> {
        self.reader.read_rectf()
    }
    pub fn read_aabb(&mut self) -> Result<AABB> {
        self.reader.read_aabb()
    }
    pub fn read_min_max_aabb(&mut self) -> Result<MinMaxAABB> {
        self.reader.read_min_max_aabb()
    }
    pub fn read_guid16(&mut self) -> Result<[u8; 16]> {
        self.reader.read_guid16()
    }
    pub fn read_vec2_array(&mut self) -> Result<Vec<Vector2>> {
        let n = self.read_checked_count(8)?;
        let mut out = Vec::with_capacity(n);
        for _ in 0..n {
            out.push(self.read_vec2()?);
        }
        Ok(out)
    }
    pub fn read_vec3_array(&mut self) -> Result<Vec<Vector3>> {
        let n = self.read_checked_count(12)?;
        let mut out = Vec::with_capacity(n);
        for _ in 0..n {
            out.push(self.read_vec3()?);
        }
        Ok(out)
    }
    pub fn read_vec4_array(&mut self) -> Result<Vec<Vector4>> {
        let n = self.read_checked_count(16)?;
        let mut out = Vec::with_capacity(n);
        for _ in 0..n {
            out.push(self.read_vec4()?);
        }
        Ok(out)
    }
    pub fn read_matrix4x4_array(&mut self) -> Result<Vec<Matrix4x4>> {
        let n = self.read_checked_count(64)?;
        let mut out = Vec::with_capacity(n);
        for _ in 0..n {
            out.push(self.read_matrix4x4()?);
        }
        Ok(out)
    }
}
