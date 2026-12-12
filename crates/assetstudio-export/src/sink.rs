use assetstudio_core::{AssetStudioError, Result};
use parking_lot::Mutex;
use std::collections::BTreeMap;
use std::io::{Cursor, Write};
use std::path::Path;

/// Abstraction over export output targets: real filesystem (`FsSink`) on desktop/CLI
/// and virtual in-memory file trees (`MemorySink`) for WebAssembly / browser downloads.
pub trait ExportSink: Send + Sync {
    fn create_dir_all(&self, path: &Path) -> Result<()>;
    fn write_file(&self, path: &Path, data: &[u8]) -> Result<()>;
    fn exists(&self, path: &Path) -> bool;
}

/// Native filesystem output sink.
pub struct FsSink;

impl ExportSink for FsSink {
    fn create_dir_all(&self, path: &Path) -> Result<()> {
        if !path.as_os_str().is_empty() {
            std::fs::create_dir_all(path)?;
        }
        Ok(())
    }

    fn write_file(&self, path: &Path, data: &[u8]) -> Result<()> {
        std::fs::write(path, data)?;
        Ok(())
    }

    fn exists(&self, path: &Path) -> bool {
        path.exists()
    }
}

/// In-memory virtual filesystem sink collecting exported `(relative_path, bytes)` entries.
#[derive(Default)]
pub struct MemorySink {
    files: Mutex<BTreeMap<String, Vec<u8>>>,
}

impl MemorySink {
    pub fn new() -> Self {
        Self::default()
    }

    fn normalize_key(path: &Path) -> String {
        let mut parts = Vec::new();
        for comp in path.components() {
            match comp {
                std::path::Component::Normal(s) => {
                    let s = s.to_string_lossy();
                    if !s.is_empty() {
                        parts.push(s.into_owned());
                    }
                }
                std::path::Component::ParentDir => {
                    parts.pop();
                }
                _ => {}
            }
        }
        parts.join("/")
    }

    pub fn into_files(self) -> BTreeMap<String, Vec<u8>> {
        self.files.into_inner()
    }

    pub fn len(&self) -> usize {
        self.files.lock().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn into_zip_bytes(self) -> Result<Vec<u8>> {
        pack_files_to_zip(&self.into_files())
    }
}

impl ExportSink for MemorySink {
    fn create_dir_all(&self, _path: &Path) -> Result<()> {
        Ok(())
    }

    fn write_file(&self, path: &Path, data: &[u8]) -> Result<()> {
        let key = Self::normalize_key(path);
        self.files.lock().insert(key, data.to_vec());
        Ok(())
    }

    fn exists(&self, path: &Path) -> bool {
        let key = Self::normalize_key(path);
        self.files.lock().contains_key(&key)
    }
}

/// Packs `(relative_path, bytes)` entries into a standard ZIP archive in memory.
/// Already-compressed media formats use `Stored` for speed; text/raw/mesh/wav use `Deflated`.
pub fn pack_files_to_zip(files: &BTreeMap<String, Vec<u8>>) -> Result<Vec<u8>> {
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut writer = zip::ZipWriter::new(&mut cursor);
        for (rel_path, data) in files {
            let method = if is_precompressed_ext(rel_path) {
                zip::CompressionMethod::Stored
            } else {
                zip::CompressionMethod::Deflated
            };
            let opts = zip::write::SimpleFileOptions::default().compression_method(method);
            writer
                .start_file(rel_path, opts)
                .map_err(|e| AssetStudioError::InvalidData(format!("zip write error: {e}")))?;
            writer.write_all(data)?;
        }
        writer
            .finish()
            .map_err(|e| AssetStudioError::InvalidData(format!("zip finish error: {e}")))?;
    }
    Ok(cursor.into_inner())
}

fn is_precompressed_ext(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    matches!(
        Path::new(&lower).extension().and_then(|e| e.to_str()),
        Some("png" | "jpg" | "jpeg" | "webp" | "ogg" | "mp3" | "m4a" | "mp4" | "ogv" | "glb" | "zip")
    )
}
