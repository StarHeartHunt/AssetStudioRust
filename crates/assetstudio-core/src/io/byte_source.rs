use crate::error::{AssetStudioError, Result};
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Owns an open file handle and, optionally, an underlying temporary file path
/// that is automatically removed once the last `ByteSource` slice referencing it drops.
/// Note: Rust drops struct fields in declaration order, so `file` is always closed
/// before `_temp_path` unlinks the file (required on Windows).
pub struct FileBacking {
    file: File,
    #[cfg(not(target_arch = "wasm32"))]
    _temp_path: Option<tempfile::TempPath>,
}

/// Thread-safe, zero-copy sliceable byte source backed by RAM (`Arc<Vec<u8>>`),
/// an OS file descriptor (`Arc<FileBacking>` with optional RAII temp cleanup),
/// or a zero-copy concatenation of multiple `ByteSource` segments (e.g. `.split0..N`).
#[derive(Clone)]
pub enum ByteSource {
    Memory {
        data: Arc<Vec<u8>>,
        offset: u64,
        len: u64,
    },
    File {
        backing: Arc<FileBacking>,
        path: PathBuf,
        offset: u64,
        len: u64,
    },
    Concat {
        parts: Arc<[ByteSource]>,
        /// Exclusive cumulative end offsets in the concatenated space (monotonically increasing).
        cumulative_ends: Arc<[u64]>,
        offset: u64,
        len: u64,
    },
}

impl std::fmt::Debug for ByteSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Memory { offset, len, .. } => f
                .debug_struct("ByteSource::Memory")
                .field("offset", offset)
                .field("len", len)
                .finish(),
            Self::File { path, offset, len, .. } => f
                .debug_struct("ByteSource::File")
                .field("path", path)
                .field("offset", offset)
                .field("len", len)
                .finish(),
            Self::Concat {
                parts,
                offset,
                len,
                ..
            } => f
                .debug_struct("ByteSource::Concat")
                .field("part_count", &parts.len())
                .field("offset", offset)
                .field("len", len)
                .finish(),
        }
    }
}

impl ByteSource {
    pub fn from_vec(data: Vec<u8>) -> Self {
        let len = data.len() as u64;
        Self::Memory {
            data: Arc::new(data),
            offset: 0,
            len,
        }
    }

    pub fn from_arc(data: Arc<Vec<u8>>) -> Self {
        let len = data.len() as u64;
        Self::Memory {
            data,
            offset: 0,
            len,
        }
    }

    pub fn from_file(path: impl AsRef<Path>) -> Result<Self> {
        let path_buf = path.as_ref().to_path_buf();
        let file = File::open(&path_buf)?;
        let len = file.metadata()?.len();
        Ok(Self::File {
            backing: Arc::new(FileBacking {
                file,
                #[cfg(not(target_arch = "wasm32"))]
                _temp_path: None,
            }),
            path: path_buf,
            offset: 0,
            len,
        })
    }

    pub fn from_open_file(file: File, path: PathBuf, offset: u64, len: u64) -> Self {
        Self::File {
            backing: Arc::new(FileBacking {
                file,
                #[cfg(not(target_arch = "wasm32"))]
                _temp_path: None,
            }),
            path,
            offset,
            len,
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn from_temp_file(
        file: File,
        temp_path: tempfile::TempPath,
        offset: u64,
        len: u64,
    ) -> Self {
        let path = temp_path.to_path_buf();
        Self::File {
            backing: Arc::new(FileBacking {
                file,
                _temp_path: Some(temp_path),
            }),
            path,
            offset,
            len,
        }
    }

    /// Concatenates multiple `ByteSource` segments without copying bytes.
    /// Empty segments are ignored; checked arithmetic guards cumulative offsets.
    pub fn concat(parts: Vec<ByteSource>) -> Result<Self> {
        let non_empty: Vec<ByteSource> = parts.into_iter().filter(|p| !p.is_empty()).collect();
        if non_empty.is_empty() {
            return Ok(Self::from_vec(Vec::new()));
        }
        if non_empty.len() == 1 {
            return Ok(non_empty.into_iter().next().unwrap());
        }

        let mut cumulative_ends = Vec::with_capacity(non_empty.len());
        let mut total = 0u64;
        for part in &non_empty {
            total = total
                .checked_add(part.len())
                .ok_or_else(|| AssetStudioError::InvalidData("concatenated source size overflow".into()))?;
            cumulative_ends.push(total);
        }

        Ok(Self::Concat {
            parts: Arc::from(non_empty),
            cumulative_ends: Arc::from(cumulative_ends),
            offset: 0,
            len: total,
        })
    }

    #[inline]
    pub fn len(&self) -> u64 {
        match self {
            Self::Memory { len, .. } | Self::File { len, .. } | Self::Concat { len, .. } => *len,
        }
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Creates a zero-copy sub-view `[rel_offset .. rel_offset + sub_len]`.
    pub fn slice(&self, rel_offset: u64, sub_len: u64) -> Result<Self> {
        let total = self.len();
        let end = rel_offset
            .checked_add(sub_len)
            .ok_or_else(|| AssetStudioError::UnexpectedEof("slice overflow".into()))?;
        if end > total {
            return Err(AssetStudioError::UnexpectedEof(format!(
                "slice [{rel_offset}..{end}] exceeds source len {total}"
            )));
        }
        Ok(match self {
            Self::Memory { data, offset, .. } => Self::Memory {
                data: Arc::clone(data),
                offset: *offset + rel_offset,
                len: sub_len,
            },
            Self::File {
                backing,
                path,
                offset,
                ..
            } => Self::File {
                backing: Arc::clone(backing),
                path: path.clone(),
                offset: *offset + rel_offset,
                len: sub_len,
            },
            Self::Concat {
                parts,
                cumulative_ends,
                offset,
                ..
            } => Self::Concat {
                parts: Arc::clone(parts),
                cumulative_ends: Arc::clone(cumulative_ends),
                offset: *offset + rel_offset,
                len: sub_len,
            },
        })
    }

    /// Creates a sub-view from `rel_offset` to the end of this source.
    pub fn slice_from(&self, rel_offset: u64) -> Result<Self> {
        let total = self.len();
        if rel_offset > total {
            return Err(AssetStudioError::UnexpectedEof(format!(
                "slice_from {rel_offset} exceeds source len {total}"
            )));
        }
        self.slice(rel_offset, total - rel_offset)
    }

    /// Reads exact `buf.len()` bytes starting at `pos` relative to this source.
    pub fn read_exact_at(&self, pos: u64, buf: &mut [u8]) -> Result<()> {
        let end = pos
            .checked_add(buf.len() as u64)
            .ok_or_else(|| AssetStudioError::UnexpectedEof("read overflow".into()))?;
        if end > self.len() {
            return Err(AssetStudioError::UnexpectedEof(format!(
                "attempted to read {} bytes at {pos}, source len is {}",
                buf.len(),
                self.len()
            )));
        }
        if buf.is_empty() {
            return Ok(());
        }
        match self {
            Self::Memory { data, offset, .. } => {
                let start = (*offset + pos) as usize;
                let finish = start + buf.len();
                buf.copy_from_slice(&data[start..finish]);
                Ok(())
            }
            Self::File {
                backing, offset, ..
            } => {
                read_exact_file_at(&backing.file, *offset + pos, buf)?;
                Ok(())
            }
            Self::Concat {
                parts,
                cumulative_ends,
                offset,
                ..
            } => {
                let mut abs_pos = *offset + pos;
                let mut dst = buf;
                let mut part_idx = cumulative_ends.partition_point(|&e| e <= abs_pos);
                while !dst.is_empty() {
                    let part = parts.get(part_idx).ok_or_else(|| {
                        AssetStudioError::UnexpectedEof("concat read out of bounds".into())
                    })?;
                    let part_start = if part_idx == 0 {
                        0
                    } else {
                        cumulative_ends[part_idx - 1]
                    };
                    let part_end = cumulative_ends[part_idx];
                    let rel_in_part = abs_pos - part_start;
                    let avail = (part_end - abs_pos) as usize;
                    let to_read = dst.len().min(avail);
                    part.read_exact_at(rel_in_part, &mut dst[..to_read])?;
                    abs_pos += to_read as u64;
                    dst = &mut dst[to_read..];
                    part_idx += 1;
                }
                Ok(())
            }
        }
    }

    /// Reads up to `buf.len()` bytes at `pos`, returning the number of bytes read.
    pub fn read_at(&self, pos: u64, buf: &mut [u8]) -> Result<usize> {
        if pos >= self.len() {
            return Ok(0);
        }
        let avail = (self.len() - pos).min(buf.len() as u64) as usize;
        self.read_exact_at(pos, &mut buf[..avail])?;
        Ok(avail)
    }

    /// Reads the entire source into a newly allocated `Vec<u8>`.
    pub fn read_all(&self) -> Result<Vec<u8>> {
        let len = usize::try_from(self.len())
            .map_err(|_| AssetStudioError::InvalidData("source too large for memory".into()))?;
        let mut out = vec![0u8; len];
        self.read_exact_at(0, &mut out)?;
        Ok(out)
    }

    /// Streams the entire contents of this source into `writer` in fixed-size chunks
    /// without materializing large disk-backed or concatenated sources into RAM.
    pub fn copy_to_writer(&self, writer: &mut dyn io::Write) -> Result<u64> {
        const CHUNK_SIZE: usize = 64 * 1024;
        let total = self.len();
        let mut pos = 0u64;
        let mut buf = vec![0u8; CHUNK_SIZE.min(total as usize)];
        while pos < total {
            let to_read = (total - pos).min(buf.len() as u64) as usize;
            self.read_exact_at(pos, &mut buf[..to_read])?;
            writer.write_all(&buf[..to_read])?;
            pos += to_read as u64;
        }
        Ok(total)
    }

    /// Reads `len` bytes starting at `pos` into a new `Vec<u8>`.
    pub fn read_vec_at(&self, pos: u64, len: usize) -> Result<Vec<u8>> {
        let mut out = vec![0u8; len];
        self.read_exact_at(pos, &mut out)?;
        Ok(out)
    }
}

#[cfg(unix)]
fn read_exact_file_at(file: &File, mut abs_offset: u64, mut buf: &mut [u8]) -> io::Result<()> {
    use std::os::unix::fs::FileExt;
    while !buf.is_empty() {
        let n = file.read_at(buf, abs_offset)?;
        if n == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "unexpected EOF during pread",
            ));
        }
        abs_offset += n as u64;
        buf = &mut buf[n..];
    }
    Ok(())
}

#[cfg(windows)]
fn read_exact_file_at(file: &File, mut abs_offset: u64, mut buf: &mut [u8]) -> io::Result<()> {
    use std::os::windows::fs::FileExt;
    while !buf.is_empty() {
        let n = file.seek_read(buf, abs_offset)?;
        if n == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "unexpected EOF during seek_read",
            ));
        }
        abs_offset += n as u64;
        buf = &mut buf[n..];
    }
    Ok(())
}

#[cfg(not(any(unix, windows)))]
fn read_exact_file_at(_file: &File, _abs_offset: u64, _buf: &mut [u8]) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "positional file reads are unavailable on this target",
    ))
}

/// A `Read + Seek` cursor over a `ByteSource` (useful for `zip`, `lzma-rs`, `brotli`, `flate2`).
pub struct ByteSourceCursor {
    source: ByteSource,
    pos: u64,
}

impl ByteSourceCursor {
    pub fn new(source: ByteSource) -> Self {
        Self { source, pos: 0 }
    }

    pub fn position(&self) -> u64 {
        self.pos
    }

    pub fn set_position(&mut self, pos: u64) {
        self.pos = pos;
    }

    pub fn into_inner(self) -> ByteSource {
        self.source
    }
}

impl Read for ByteSourceCursor {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self
            .source
            .read_at(self.pos, buf)
            .map_err(|e| io::Error::new(io::ErrorKind::Other, e.to_string()))?;
        self.pos += n as u64;
        Ok(n)
    }
}

impl Seek for ByteSourceCursor {
    fn seek(&mut self, style: SeekFrom) -> io::Result<u64> {
        let len = self.source.len() as i64;
        let next = match style {
            SeekFrom::Start(n) => n as i64,
            SeekFrom::End(off) => len + off,
            SeekFrom::Current(off) => self.pos as i64 + off,
        };
        if next < 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid seek to negative position",
            ));
        }
        self.pos = next as u64;
        Ok(self.pos)
    }
}
