use thiserror::Error;

#[derive(Debug, Error)]
pub enum AssetStudioError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("Unexpected end of stream: {0}")]
    UnexpectedEof(String),

    #[error("Invalid data: {0}")]
    InvalidData(String),

    #[error("Unsupported format or feature: {0}")]
    Unsupported(String),

    #[error("Decompression error ({algorithm}): {message}")]
    Decompression {
        algorithm: &'static str,
        message: String,
    },

    #[error("Invalid Unity version string: {0}")]
    InvalidUnityVersion(String),

    #[error("Resource not found: {0}")]
    ResourceNotFound(String),

    #[error("Serialization / JSON error: {0}")]
    Json(#[from] serde_json::Error),
}

pub type Result<T> = std::result::Result<T, AssetStudioError>;
