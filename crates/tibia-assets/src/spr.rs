use std::fs;
use std::path::Path;

use crate::error::AssetError;
use crate::types::{SpriteBitmap, SpriteId};

pub const CLASSIC_SPRITE_DIM: u32 = 32;
pub const CLASSIC_SPRITE_PIXELS: usize = (CLASSIC_SPRITE_DIM * CLASSIC_SPRITE_DIM) as usize;

/// Header encoding width for `Tibia.spr` sprite counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SprFormat {
    /// Pre-9.60 clients (e.g. 7.72, 7.80, 7.81, 7.92): `u16` sprite count.
    ClassicU16,
    /// 9.60+ clients: `u32` sprite count.
    ExtendedU32,
}

/// Parsed `Tibia.spr` index backed by the raw file bytes for on-demand decoding.
#[derive(Debug, Clone)]
pub struct SprFile {
    pub signature: u32,
    pub format: SprFormat,
    pub sprite_count: u32,
    offsets: Vec<u32>,
    raw: Vec<u8>,
}

impl SprFile {
    /// Reads and indexes a `Tibia.spr` file from disk.
    pub fn from_file(path: impl AsRef<Path>, format: SprFormat) -> Result<Self, AssetError> {
        let path = path.as_ref();
        let bytes = fs::read(path).map_err(|source| AssetError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        Self::from_bytes(bytes, format)
    }

    /// Indexes a `Tibia.spr` byte buffer without eagerly decoding all sprites.
    pub fn from_bytes(raw: Vec<u8>, format: SprFormat) -> Result<Self, AssetError> {
        let header_size = match format {
            SprFormat::ClassicU16 => 6,
            SprFormat::ExtendedU32 => 8,
        };
        if raw.len() < header_size {
            return Err(AssetError::UnexpectedEof {
                context: "Tibia.spr",
                offset: 0,
                needed: header_size,
                remaining: raw.len(),
            });
        }

        let signature = u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]);
        let sprite_count = match format {
            SprFormat::ClassicU16 => u16::from_le_bytes([raw[4], raw[5]]) as u32,
            SprFormat::ExtendedU32 => u32::from_le_bytes([raw[4], raw[5], raw[6], raw[7]]),
        };

        let table_bytes = (sprite_count as usize).checked_mul(4).ok_or_else(|| {
            AssetError::InvalidHeader {
                context: "Tibia.spr",
                reason: "sprite offset table size overflows usize".to_owned(),
            }
        })?;
        let table_end = header_size.checked_add(table_bytes).ok_or_else(|| {
            AssetError::InvalidHeader {
                context: "Tibia.spr",
                reason: "header + offset table overflows usize".to_owned(),
            }
        })?;
        if raw.len() < table_end {
            return Err(AssetError::UnexpectedEof {
                context: "Tibia.spr",
                offset: header_size,
                needed: table_bytes,
                remaining: raw.len() - header_size,
            });
        }

        let mut offsets = Vec::with_capacity(sprite_count as usize);
        for i in 0..sprite_count as usize {
            let pos = header_size + i * 4;
            offsets.push(u32::from_le_bytes([
                raw[pos],
                raw[pos + 1],
                raw[pos + 2],
                raw[pos + 3],
            ]));
        }

        Ok(Self {
            signature,
            format,
            sprite_count,
            offsets,
            raw,
        })
    }

    /// Returns the raw file offset for `id`, or `None` if empty (`id == 0` or offset `0`).
    pub fn sprite_offset(&self, id: SpriteId) -> Result<Option<u32>, AssetError> {
        if id.0 == 0 {
            return Ok(None);
        }
        if id.0 > self.sprite_count {
            return Err(AssetError::SpriteOutOfRange {
                id: id.0,
                max: self.sprite_count,
            });
        }
        let off = self.offsets[(id.0 - 1) as usize];
        Ok((off != 0).then_some(off))
    }

    /// Returns the legacy 3-byte RGB colorkey header for sprite `id`, or `None`
    /// if the sprite is empty (`id == 0`, offset `0`), out of range, or truncated.
    #[must_use]
    pub fn sprite_colorkey(&self, id: u32) -> Option<[u8; 3]> {
        let off = self.sprite_offset(SpriteId(id)).ok()?? as usize;
        if off + 3 > self.raw.len() {
            return None;
        }
        Some([self.raw[off], self.raw[off + 1], self.raw[off + 2]])
    }

    /// Decodes one 32x32 sprite into RGBA8.
    ///
    /// Note: official 7.72–7.92 `.spr` files contain multiple distinct 3-byte
    /// RGB triples in the per-sprite header (not always magenta `255,0,255`).
    /// Transparency is governed strictly by the RLE stream run counts.
    pub fn decode_sprite(&self, id: SpriteId) -> Result<SpriteBitmap, AssetError> {
        let Some(offset) = self.sprite_offset(id)? else {
            return Ok(SpriteBitmap::transparent(
                CLASSIC_SPRITE_DIM,
                CLASSIC_SPRITE_DIM,
            ));
        };
        let off = offset as usize;
        if off + 5 > self.raw.len() {
            return Err(AssetError::UnexpectedEof {
                context: "Tibia.spr sprite header",
                offset: off,
                needed: 5,
                remaining: self.raw.len().saturating_sub(off),
            });
        }
        // Bytes [off..off+3] are legacy colorkey/padding RGB bytes; ignored.
        let data_size = u16::from_le_bytes([self.raw[off + 3], self.raw[off + 4]]) as usize;
        let rle_start = off + 5;
        let rle_end = rle_start.checked_add(data_size).ok_or_else(|| {
            AssetError::InvalidSpriteRle {
                context: "Tibia.spr",
                id: id.0,
                offset: off,
                reason: "data_size overflows usize".to_owned(),
            }
        })?;
        if rle_end > self.raw.len() {
            return Err(AssetError::UnexpectedEof {
                context: "Tibia.spr sprite RLE",
                offset: rle_start,
                needed: data_size,
                remaining: self.raw.len().saturating_sub(rle_start),
            });
        }

        let mut bitmap = SpriteBitmap::transparent(CLASSIC_SPRITE_DIM, CLASSIC_SPRITE_DIM);
        decode_rle_32x32(
            &self.raw[rle_start..rle_end],
            &mut bitmap,
            0,
            0,
            "Tibia.spr",
            id.0,
            rle_start,
        )?;
        Ok(bitmap)
    }
}

/// Decodes a single 32x32 RLE stream into `dst` placed at block pixel origin `(dst_x, dst_y)`.
pub(crate) fn decode_rle_32x32(
    stream: &[u8],
    dst: &mut SpriteBitmap,
    dst_x: u32,
    dst_y: u32,
    context: &'static str,
    id: u32,
    base_offset: usize,
) -> Result<(), AssetError> {
    let mut pos = 0usize;
    let mut px = 0usize;
    while pos < stream.len() {
        if pos + 4 > stream.len() {
            return Err(AssetError::InvalidSpriteRle {
                context,
                id,
                offset: base_offset + pos,
                reason: "truncated RLE run header".to_owned(),
            });
        }
        let transparent = u16::from_le_bytes([stream[pos], stream[pos + 1]]) as usize;
        let colored = u16::from_le_bytes([stream[pos + 2], stream[pos + 3]]) as usize;
        pos += 4;

        px = px.checked_add(transparent).ok_or_else(|| {
            AssetError::InvalidSpriteRle {
                context,
                id,
                offset: base_offset + pos,
                reason: "transparent run overflows usize".to_owned(),
            }
        })?;
        let rgb_bytes = colored.checked_mul(3).ok_or_else(|| {
            AssetError::InvalidSpriteRle {
                context,
                id,
                offset: base_offset + pos,
                reason: "colored run byte count overflows usize".to_owned(),
            }
        })?;
        if pos + rgb_bytes > stream.len() {
            return Err(AssetError::InvalidSpriteRle {
                context,
                id,
                offset: base_offset + pos,
                reason: format!(
                    "colored run needs {rgb_bytes} bytes, only {} remain",
                    stream.len() - pos
                ),
            });
        }
        let end_px = px.checked_add(colored).ok_or_else(|| {
            AssetError::InvalidSpriteRle {
                context,
                id,
                offset: base_offset + pos,
                reason: "pixel cursor overflows usize".to_owned(),
            }
        })?;
        if end_px > CLASSIC_SPRITE_PIXELS {
            return Err(AssetError::InvalidSpriteRle {
                context,
                id,
                offset: base_offset + pos,
                reason: format!("decoded pixels {end_px} exceed {CLASSIC_SPRITE_PIXELS}"),
            });
        }

        for i in 0..colored {
            let p = px + i;
            let x = dst_x + (p as u32 % CLASSIC_SPRITE_DIM);
            let y = dst_y + (p as u32 / CLASSIC_SPRITE_DIM);
            let s = pos + i * 3;
            dst.set_pixel(x, y, [stream[s], stream[s + 1], stream[s + 2], 255]);
        }

        px = end_px;
        pos += rgb_bytes;
    }

    Ok(())
}
