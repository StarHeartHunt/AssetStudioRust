use crate::error::{AssetStudioError, Result};
use crate::io::ByteSource;
use crate::math::{
    AABB, Color, Matrix4x4, MinMaxAABB, Quaternion, Rectf, Vector2, Vector3, Vector4,
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EndianType {
    LittleEndian,
    BigEndian,
}

#[derive(Debug, Clone)]
pub struct EndianReader {
    source: ByteSource,
    pos: u64,
    pub endian: EndianType,
}

impl EndianReader {
    pub fn new(source: ByteSource, endian: EndianType) -> Self {
        Self {
            source,
            pos: 0,
            endian,
        }
    }

    pub fn from_bytes(bytes: Vec<u8>, endian: EndianType) -> Self {
        Self::new(ByteSource::from_vec(bytes), endian)
    }

    #[inline]
    pub fn source(&self) -> &ByteSource {
        &self.source
    }

    #[inline]
    pub fn position(&self) -> u64 {
        self.pos
    }

    #[inline]
    pub fn set_position(&mut self, pos: u64) {
        self.pos = pos;
    }

    #[inline]
    pub fn len(&self) -> u64 {
        self.source.len()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.source.is_empty()
    }

    #[inline]
    pub fn remaining(&self) -> u64 {
        self.len().saturating_sub(self.pos)
    }

    #[inline]
    pub fn skip(&mut self, n: u64) -> Result<()> {
        let next = self
            .pos
            .checked_add(n)
            .ok_or_else(|| AssetStudioError::UnexpectedEof("skip overflow".into()))?;
        if next > self.len() {
            return Err(AssetStudioError::UnexpectedEof(format!(
                "skip({n}) at pos {} exceeds len {}",
                self.pos,
                self.len()
            )));
        }
        self.pos = next;
        Ok(())
    }

    #[inline]
    pub fn align(&mut self, alignment: u64) {
        let rem = self.pos % alignment;
        if rem != 0 {
            self.pos += alignment - rem;
        }
    }

    #[inline]
    pub fn align4(&mut self) {
        self.align(4);
    }

    pub fn read_exact(&mut self, buf: &mut [u8]) -> Result<()> {
        self.source.read_exact_at(self.pos, buf)?;
        self.pos += buf.len() as u64;
        Ok(())
    }

    pub fn read_bytes(&mut self, count: usize) -> Result<Vec<u8>> {
        if count as u64 > self.remaining() {
            return Err(AssetStudioError::UnexpectedEof(format!(
                "requested {count} bytes with {} remaining at pos {}",
                self.remaining(),
                self.pos
            )));
        }
        let mut buf = vec![0u8; count];
        self.read_exact(&mut buf)?;
        Ok(buf)
    }

    pub fn read_bytes_hex_upper(&mut self, count: usize) -> Result<String> {
        let bytes = self.read_bytes(count)?;
        let mut s = String::with_capacity(bytes.len() * 2);
        const HEX: &[u8; 16] = b"0123456789ABCDEF";
        for b in bytes {
            s.push(HEX[(b >> 4) as usize] as char);
            s.push(HEX[(b & 0x0F) as usize] as char);
        }
        Ok(s)
    }

    pub fn read_u8(&mut self) -> Result<u8> {
        let mut b = [0u8; 1];
        self.read_exact(&mut b)?;
        Ok(b[0])
    }

    pub fn read_i8(&mut self) -> Result<i8> {
        Ok(self.read_u8()? as i8)
    }

    pub fn read_bool(&mut self) -> Result<bool> {
        Ok(self.read_u8()? != 0)
    }

    pub fn read_u16(&mut self) -> Result<u16> {
        let mut b = [0u8; 2];
        self.read_exact(&mut b)?;
        Ok(match self.endian {
            EndianType::LittleEndian => u16::from_le_bytes(b),
            EndianType::BigEndian => u16::from_be_bytes(b),
        })
    }

    pub fn read_i16(&mut self) -> Result<i16> {
        Ok(self.read_u16()? as i16)
    }

    pub fn read_u32(&mut self) -> Result<u32> {
        let mut b = [0u8; 4];
        self.read_exact(&mut b)?;
        Ok(match self.endian {
            EndianType::LittleEndian => u32::from_le_bytes(b),
            EndianType::BigEndian => u32::from_be_bytes(b),
        })
    }

    pub fn read_i32(&mut self) -> Result<i32> {
        Ok(self.read_u32()? as i32)
    }

    pub fn read_u64(&mut self) -> Result<u64> {
        let mut b = [0u8; 8];
        self.read_exact(&mut b)?;
        Ok(match self.endian {
            EndianType::LittleEndian => u64::from_le_bytes(b),
            EndianType::BigEndian => u64::from_be_bytes(b),
        })
    }

    pub fn read_i64(&mut self) -> Result<i64> {
        Ok(self.read_u64()? as i64)
    }

    pub fn read_f32(&mut self) -> Result<f32> {
        Ok(f32::from_bits(self.read_u32()?))
    }

    pub fn read_f64(&mut self) -> Result<f64> {
        Ok(f64::from_bits(self.read_u64()?))
    }

    pub fn read_string_to_null(&mut self, max_len: usize) -> Result<String> {
        let mut bytes = Vec::new();
        while self.pos < self.len() && bytes.len() < max_len {
            let b = self.read_u8()?;
            if b == 0 {
                break;
            }
            bytes.push(b);
        }
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    pub fn read_aligned_string(&mut self, need_align: bool) -> Result<String> {
        let len = self.read_i32()?;
        if len < 0 {
            return Err(AssetStudioError::InvalidData(format!(
                "negative string length {len}"
            )));
        }
        let len = len as usize;
        let bytes = self.read_bytes(len)?;
        if need_align {
            self.align4();
        }
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    pub fn read_byte_array(&mut self) -> Result<Vec<u8>> {
        let len = self.read_checked_count(1)?;
        self.read_bytes(len)
    }

    pub fn read_checked_count(&mut self, elem_size: usize) -> Result<usize> {
        let count = self.read_i32()?;
        if count < 0 {
            return Err(AssetStudioError::InvalidData(format!(
                "negative array count {count}"
            )));
        }
        let count = count as usize;
        let needed = (count as u64).saturating_mul(elem_size as u64);
        if needed > self.remaining() {
            return Err(AssetStudioError::UnexpectedEof(format!(
                "array count {count} (elem {elem_size}B = {needed}B) exceeds remaining {}B at pos {}",
                self.remaining(),
                self.pos
            )));
        }
        Ok(count)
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

    pub fn read_string_array(&mut self, need_align: bool) -> Result<Vec<String>> {
        let n = self.read_checked_count(4)?;
        let mut out = Vec::with_capacity(n);
        for _ in 0..n {
            out.push(self.read_aligned_string(need_align)?);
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
        Ok(Vector2::new(self.read_f32()?, self.read_f32()?))
    }

    pub fn read_vec3(&mut self) -> Result<Vector3> {
        Ok(Vector3::new(
            self.read_f32()?,
            self.read_f32()?,
            self.read_f32()?,
        ))
    }

    pub fn read_vec4(&mut self) -> Result<Vector4> {
        Ok(Vector4::new(
            self.read_f32()?,
            self.read_f32()?,
            self.read_f32()?,
            self.read_f32()?,
        ))
    }

    pub fn read_quat(&mut self) -> Result<Quaternion> {
        Ok(Quaternion::new(
            self.read_f32()?,
            self.read_f32()?,
            self.read_f32()?,
            self.read_f32()?,
        ))
    }

    pub fn read_color4(&mut self) -> Result<Color> {
        Ok(Color::new(
            self.read_f32()?,
            self.read_f32()?,
            self.read_f32()?,
            self.read_f32()?,
        ))
    }

    pub fn read_matrix4x4(&mut self) -> Result<Matrix4x4> {
        let mut m = [0.0f32; 16];
        for item in &mut m {
            *item = self.read_f32()?;
        }
        Ok(Matrix4x4::from_slice(m))
    }

    pub fn read_rectf(&mut self) -> Result<Rectf> {
        Ok(Rectf {
            x: self.read_f32()?,
            y: self.read_f32()?,
            width: self.read_f32()?,
            height: self.read_f32()?,
        })
    }

    pub fn read_aabb(&mut self) -> Result<AABB> {
        Ok(AABB {
            center: self.read_vec3()?,
            extent: self.read_vec3()?,
        })
    }

    pub fn read_min_max_aabb(&mut self) -> Result<MinMaxAABB> {
        Ok(MinMaxAABB {
            min: self.read_vec3()?,
            max: self.read_vec3()?,
        })
    }

    pub fn read_guid16(&mut self) -> Result<[u8; 16]> {
        let mut g = [0u8; 16];
        self.read_exact(&mut g)?;
        Ok(g)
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
