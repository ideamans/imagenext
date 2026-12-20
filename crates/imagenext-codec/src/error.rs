use std::fmt;

/// Errors produced by imagenext-codec.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// The input was empty.
    EmptyInput,
    /// The input is not a format this operation accepts.
    Unsupported(String),
    /// The image exceeds a configured or format limit.
    TooLarge { width: u64, height: u64, reason: String },
    /// The input could not be decoded (corrupt, truncated, or the decoder panicked).
    Decode(String),
    /// The encoder failed.
    Encode(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::EmptyInput => write!(f, "empty input"),
            Error::Unsupported(what) => write!(f, "unsupported: {what}"),
            Error::TooLarge { width, height, reason } => {
                write!(f, "image too large ({width}x{height}): {reason}")
            }
            Error::Decode(msg) => write!(f, "decode failed: {msg}"),
            Error::Encode(msg) => write!(f, "encode failed: {msg}"),
        }
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;
