use std::path::PathBuf;
use thiserror::Error;

/// Errors produced when reading or decoding Tibia asset files.
#[derive(Debug, Error)]
pub enum AssetError {
    #[error("I/O error on {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("unexpected end of data in {context} at offset {offset:#x} (needed {needed} bytes, remaining {remaining})")]
    UnexpectedEof {
        context: &'static str,
        offset: usize,
        needed: usize,
        remaining: usize,
    },

    #[error("trailing bytes in {context}: parsed {parsed} of {total} bytes ({trailing} unused)")]
    TrailingBytes {
        context: &'static str,
        parsed: usize,
        total: usize,
        trailing: usize,
    },

    #[error("invalid {context} header: {reason}")]
    InvalidHeader {
        context: &'static str,
        reason: String,
    },

    #[error("unknown .dat flag {flag:#04x} in {category:?} id {thing_id} at offset {offset:#x}")]
    UnknownDatFlag {
        flag: u8,
        category: crate::types::ThingCategory,
        thing_id: u32,
        offset: usize,
    },

    #[error("invalid RLE stream in {context} id {id} at offset {offset:#x}: {reason}")]
    InvalidSpriteRle {
        context: &'static str,
        id: u32,
        offset: usize,
        reason: String,
    },

    #[error("sprite id {id} out of range (max {max})")]
    SpriteOutOfRange { id: u32, max: u32 },

    #[error("pic image index {index} out of range (count {count})")]
    PicImageOutOfRange { index: usize, count: usize },
}
