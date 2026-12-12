use crate::error::Result;
use crate::math::Quaternion;
use crate::serialized::ObjectReader;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PackedFloatVector {
    pub num_items: u32,
    pub range: f32,
    pub start: f32,
    pub data: Vec<u8>,
    pub bit_size: u8,
}

impl PackedFloatVector {
    pub fn read(reader: &mut ObjectReader) -> Result<Self> {
        let num_items = reader.read_u32()?;
        let range = reader.read_f32()?;
        let start = reader.read_f32()?;
        let data = reader.read_byte_array()?;
        reader.align4();
        let bit_size = reader.read_u8()?;
        reader.align4();
        Ok(Self {
            num_items,
            range,
            start,
            data,
            bit_size,
        })
    }

    pub fn unpack_floats(&self, item_count_in_chunk: usize, chunk_stride: usize) -> Vec<f32> {
        let chunks = (self.num_items as usize)
            .checked_div(item_count_in_chunk)
            .unwrap_or(0);
        self.unpack_floats_range(item_count_in_chunk, chunk_stride, 0, chunks)
    }

    pub fn unpack_floats_range(
        &self,
        item_count_in_chunk: usize,
        _chunk_stride: usize,
        start_idx: usize,
        num_chunks: usize,
    ) -> Vec<f32> {
        // m_NumItems counts scalar values, including all components of
        // every vertex. A range may address only one of several UV sets.
        let available = (self.num_items as usize).saturating_sub(start_idx);
        if !(1..=32).contains(&self.bit_size)
            || item_count_in_chunk == 0
            || num_chunks == 0
            || num_chunks > available / item_count_in_chunk
            || (start_idx + num_chunks * item_count_in_chunk)
                > self.data.len() * 8 / self.bit_size as usize
        {
            return Vec::new();
        }
        let mut bit_pos = (self.bit_size as usize) * start_idx;
        let mut index_pos = bit_pos / 8;
        bit_pos %= 8;

        let scale = 1.0f32 / self.range;
        let max_val = ((1u64 << self.bit_size) - 1) as f32;
        let mut out = vec![0.0f32; item_count_in_chunk * num_chunks];
        let mut out_idx = 0;

        for _ in 0..num_chunks {
            for _ in 0..item_count_in_chunk {
                let mut x: u32 = 0;
                let mut bits = 0usize;
                while bits < self.bit_size as usize {
                    if index_pos >= self.data.len() {
                        break;
                    }
                    x |= ((self.data[index_pos] >> bit_pos) as u32) << bits;
                    let num = (self.bit_size as usize - bits).min(8 - bit_pos);
                    bit_pos += num;
                    bits += num;
                    if bit_pos == 8 {
                        index_pos += 1;
                        bit_pos = 0;
                    }
                }
                x &= (1u64 << self.bit_size).saturating_sub(1) as u32;
                out[out_idx] = (x as f32) / (scale * max_val) + self.start;
                out_idx += 1;
            }
        }
        out
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PackedIntVector {
    pub num_items: u32,
    pub data: Vec<u8>,
    pub bit_size: u8,
}

impl PackedIntVector {
    pub fn read(reader: &mut ObjectReader) -> Result<Self> {
        let num_items = reader.read_u32()?;
        let data = reader.read_byte_array()?;
        reader.align4();
        let bit_size = reader.read_u8()?;
        reader.align4();
        Ok(Self {
            num_items,
            data,
            bit_size,
        })
    }

    pub fn unpack_ints(&self) -> Vec<u32> {
        if !(1..=32).contains(&self.bit_size)
            || self.num_items as usize > self.data.len() * 8 / self.bit_size as usize
        {
            return Vec::new();
        }
        let mut out = Vec::with_capacity(self.num_items as usize);
        let mut index_pos = 0usize;
        let mut bit_pos = 0usize;
        let mask = ((1u64 << self.bit_size) - 1) as u32;
        for _ in 0..self.num_items {
            let mut bits = 0usize;
            let mut val = 0u32;
            while bits < self.bit_size as usize {
                if index_pos >= self.data.len() {
                    break;
                }
                val |= ((self.data[index_pos] >> bit_pos) as u32) << bits;
                let num = (self.bit_size as usize - bits).min(8 - bit_pos);
                bit_pos += num;
                bits += num;
                if bit_pos == 8 {
                    index_pos += 1;
                    bit_pos = 0;
                }
            }
            out.push(val & mask);
        }
        out
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PackedQuatVector {
    pub num_items: u32,
    pub data: Vec<u8>,
}

impl PackedQuatVector {
    pub fn read(reader: &mut ObjectReader) -> Result<Self> {
        let num_items = reader.read_u32()?;
        let data = reader.read_byte_array()?;
        reader.align4();
        Ok(Self { num_items, data })
    }

    pub fn unpack_quats(&self) -> Vec<Quaternion> {
        if self.num_items as usize > self.data.len() / 4 {
            return Vec::new();
        }
        let mut out = Vec::with_capacity(self.num_items as usize);
        let mut index_pos = 0usize;
        let mut bit_pos = 0usize;

        let read_bits = |index_pos: &mut usize, bit_pos: &mut usize, bit_size: usize| -> u32 {
            let mut bits = 0usize;
            let mut val = 0u32;
            while bits < bit_size {
                if *index_pos >= self.data.len() {
                    break;
                }
                val |= ((self.data[*index_pos] >> *bit_pos) as u32) << bits;
                let num = (bit_size - bits).min(8 - *bit_pos);
                *bit_pos += num;
                bits += num;
                if *bit_pos == 8 {
                    *index_pos += 1;
                    *bit_pos = 0;
                }
            }
            val & ((1u32 << bit_size) - 1)
        };

        for _ in 0..self.num_items {
            let flags = read_bits(&mut index_pos, &mut bit_pos, 3);
            let omitted = (flags & 3) as usize;
            let mut q = [0.0f32; 4];
            let mut sum = 0.0f32;
            for j in 0..4 {
                if j != omitted {
                    let bit_size = if j == (omitted + 1) % 4 { 9 } else { 10 };
                    let x = read_bits(&mut index_pos, &mut bit_pos, bit_size);
                    let scale = 0.5 * (((1u32 << bit_size) - 1) as f32);
                    let f = (x as f32) / scale - 1.0;
                    q[j] = f;
                    sum += f * f;
                }
            }
            let last = (1.0 - sum).max(0.0).sqrt();
            q[omitted] = if (flags & 4) != 0 { -last } else { last };
            out.push(Quaternion::new(q[0], q[1], q[2], q[3]));
        }
        out
    }
}
