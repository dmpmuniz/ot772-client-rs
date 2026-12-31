use std::fs;
use std::path::Path;

use crate::error::AssetError;
use crate::spr::{CLASSIC_SPRITE_DIM, decode_rle_32x32};
use crate::types::SpriteBitmap;

/// Metadata header for one image entry inside `Tibia.pic`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PicImageMeta {
    pub index: usize,
    pub width_blocks: u8,
    pub height_blocks: u8,
    pub colorkey_rgb: [u8; 3],
    pub block_offsets: Vec<u32>,
}

impl PicImageMeta {
    #[must_use]
    pub fn pixel_width(&self) -> u32 {
        (self.width_blocks as u32) * CLASSIC_SPRITE_DIM
    }

    #[must_use]
    pub fn pixel_height(&self) -> u32 {
        (self.height_blocks as u32) * CLASSIC_SPRITE_DIM
    }
}

/// Parsed `Tibia.pic` archive backed by raw file bytes for on-demand decoding.
#[derive(Debug, Clone)]
pub struct PicFile {
    pub signature: u32,
    pub images: Vec<PicImageMeta>,
    raw: Vec<u8>,
}

impl PicFile {
    /// Reads and indexes a `Tibia.pic` file from disk.
    pub fn from_file(path: impl AsRef<Path>) -> Result<Self, AssetError> {
        let path = path.as_ref();
        let bytes = fs::read(path).map_err(|source| AssetError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        Self::from_bytes(bytes)
    }

    /// Indexes a `Tibia.pic` byte buffer without eagerly decoding all images.
    pub fn from_bytes(raw: Vec<u8>) -> Result<Self, AssetError> {
        if raw.len() < 6 {
            return Err(AssetError::UnexpectedEof {
                context: "Tibia.pic",
                offset: 0,
                needed: 6,
                remaining: raw.len(),
            });
        }

        let signature = u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]);
        let image_count = u16::from_le_bytes([raw[4], raw[5]]) as usize;
        let mut pos = 6usize;
        let min_headers = image_count
            .checked_mul(5)
            .ok_or_else(|| AssetError::InvalidHeader {
                context: "Tibia.pic",
                reason: format!("image_count ({image_count}) overflows header size"),
            })?;
        if min_headers > raw.len().saturating_sub(pos) {
            return Err(AssetError::UnexpectedEof {
                context: "Tibia.pic image headers",
                offset: pos,
                needed: min_headers,
                remaining: raw.len().saturating_sub(pos),
            });
        }
        let mut images = Vec::with_capacity(image_count);

        for index in 0..image_count {
            if pos + 5 > raw.len() {
                return Err(AssetError::UnexpectedEof {
                    context: "Tibia.pic image header",
                    offset: pos,
                    needed: 5,
                    remaining: raw.len().saturating_sub(pos),
                });
            }
            let width_blocks = raw[pos];
            let height_blocks = raw[pos + 1];
            let colorkey_rgb = [raw[pos + 2], raw[pos + 3], raw[pos + 4]];
            pos += 5;

            let blocks = (width_blocks as usize) * (height_blocks as usize);
            let offsets_bytes = blocks
                .checked_mul(4)
                .ok_or_else(|| AssetError::InvalidHeader {
                    context: "Tibia.pic block offsets",
                    reason: format!("block count ({blocks}) overflows usize"),
                })?;
            let end = pos
                .checked_add(offsets_bytes)
                .ok_or_else(|| AssetError::InvalidHeader {
                    context: "Tibia.pic block offsets",
                    reason: "offset table end overflows usize".to_owned(),
                })?;
            if end > raw.len() {
                return Err(AssetError::UnexpectedEof {
                    context: "Tibia.pic block offsets",
                    offset: pos,
                    needed: offsets_bytes,
                    remaining: raw.len().saturating_sub(pos),
                });
            }
            let mut block_offsets = Vec::with_capacity(blocks);
            for _ in 0..blocks {
                block_offsets.push(u32::from_le_bytes([
                    raw[pos],
                    raw[pos + 1],
                    raw[pos + 2],
                    raw[pos + 3],
                ]));
                pos += 4;
            }
            images.push(PicImageMeta {
                index,
                width_blocks,
                height_blocks,
                colorkey_rgb,
                block_offsets,
            });
        }

        Ok(Self {
            signature,
            images,
            raw,
        })
    }

    /// Assembles all 32x32 RLE blocks of image `index` into a contiguous RGBA8 bitmap.
    pub fn decode_image(&self, index: usize) -> Result<SpriteBitmap, AssetError> {
        let meta = self.images.get(index).ok_or(AssetError::PicImageOutOfRange {
            index,
            count: self.images.len(),
        })?;

        let mut bitmap = SpriteBitmap::transparent(meta.pixel_width(), meta.pixel_height());
        for by in 0..meta.height_blocks as usize {
            for bx in 0..meta.width_blocks as usize {
                let block_idx = by * (meta.width_blocks as usize) + bx;
                let off = meta.block_offsets[block_idx] as usize;
                if off == 0 {
                    continue;
                }
                if off + 2 > self.raw.len() {
                    return Err(AssetError::UnexpectedEof {
                        context: "Tibia.pic block header",
                        offset: off,
                        needed: 2,
                        remaining: self.raw.len().saturating_sub(off),
                    });
                }
                let data_size = u16::from_le_bytes([self.raw[off], self.raw[off + 1]]) as usize;
                let rle_start = off + 2;
                let rle_end = rle_start.checked_add(data_size).ok_or_else(|| {
                    AssetError::InvalidSpriteRle {
                        context: "Tibia.pic",
                        id: index as u32,
                        offset: off,
                        reason: "block data_size overflows usize".to_owned(),
                    }
                })?;
                if rle_end > self.raw.len() {
                    return Err(AssetError::UnexpectedEof {
                        context: "Tibia.pic block RLE",
                        offset: rle_start,
                        needed: data_size,
                        remaining: self.raw.len().saturating_sub(rle_start),
                    });
                }
                decode_rle_32x32(
                    &self.raw[rle_start..rle_end],
                    &mut bitmap,
                    (bx as u32) * CLASSIC_SPRITE_DIM,
                    (by as u32) * CLASSIC_SPRITE_DIM,
                    "Tibia.pic",
                    index as u32,
                    rle_start,
                )?;
            }
        }
        Ok(bitmap)
    }
}
