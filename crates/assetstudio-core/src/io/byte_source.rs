use crate::error::{AssetStudioError, Result};
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Thread-safe, zero-copy sliceable byte source backed either by RAM (`Arc<Vec<u8>>`)
/// or an OS file descriptor (`Arc<File>`) using positional reads (`pread` / `seek_read`).
#[derive(Clone)]
pub enum ByteSource {
    Memory {
        data: Arc<Vec<u8>>,
        offset: u64,
        len: u64,
    },
    File {
        file: Arc<File>,
        path: PathBuf,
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
            file: Arc::new(file),
            path: path_buf,
            offset: 0,
            len,
        })
    }

    pub fn from_open_file(file: Arc<File>, path: PathBuf, offset: u64, len: u64) -> Self {
        Self::File {
            file,
            path,
            offset,
            len,
        }
    }

    #[inline]
    pub fn len(&self) -> u64 {
        match self {
            Self::Memory { len, .. } | Self::File { len, .. } => *len,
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
            Self::File { file, path, offset, .. } => Self::File {
                file: Arc::clone(file),
                path: path.clone(),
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
        match self {
            Self::Memory { data, offset, .. } => {
                let start = (*offset + pos) as usize;
                let finish = start + buf.len();
                buf.copy_from_slice(&data[start..finish]);
                Ok(())
            }
            Self::File { file, offset, .. } => {
                read_exact_file_at(file, *offset + pos, buf)?;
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
