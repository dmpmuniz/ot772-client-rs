use std::fs;
use std::path::Path;

use crate::error::AssetError;
use crate::spr::SprFormat;
use crate::types::{
    Displacement, LightInfo, SpriteId, SpriteLayout, ThingCategory, ThingFlags, ThingId, ThingType,
};

/// Schema describing `Tibia.dat` attribute flag IDs and sprite ID width.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DatSchema {
    /// Tibia 7.55–7.72 (flags `0x00..=0x1E`, no `HasCharges` flag).
    Classic755To772,
    /// Tibia 7.80–8.54 (inserts `HasCharges` at `0x08`, shifts `>= 0x08` by +1).
    Classic780To854,
}

impl DatSchema {
    /// Selects the `.dat` schema from a numeric client version (e.g. `772`, `780`, `792`).
    #[must_use]
    pub fn from_client_version(version: u16) -> Option<Self> {
        match version {
            755..=772 => Some(Self::Classic755To772),
            780..=854 => Some(Self::Classic780To854),
            _ => None,
        }
    }

    /// Expected sprite ID encoding width for this `.dat` schema.
    #[must_use]
    pub fn spr_format(self) -> SprFormat {
        SprFormat::ClassicU16
    }
}

/// Parsed `Tibia.dat` catalog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DatFile {
    pub schema: DatSchema,
    pub signature: u32,
    pub max_item_id: u16,
    pub max_outfit_id: u16,
    pub max_effect_id: u16,
    pub max_missile_id: u16,
    /// Items indexed by `id - 100` (valid IDs: `100..=max_item_id`).
    pub items: Vec<ThingType>,
    /// Outfits indexed by `id - 1` (valid IDs: `1..=max_outfit_id`).
    pub outfits: Vec<ThingType>,
    /// Effects indexed by `id - 1` (valid IDs: `1..=max_effect_id`).
    pub effects: Vec<ThingType>,
    /// Missiles indexed by `id - 1` (valid IDs: `1..=max_missile_id`).
    pub missiles: Vec<ThingType>,
}

impl DatFile {
    /// Reads and parses a `Tibia.dat` file from disk.
    pub fn from_file(path: impl AsRef<Path>, schema: DatSchema) -> Result<Self, AssetError> {
        let path = path.as_ref();
        let bytes = fs::read(path).map_err(|source| AssetError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        Self::from_bytes(&bytes, schema)
    }

    /// Parses a `Tibia.dat` file from an in-memory byte slice, asserting exact EOF.
    pub fn from_bytes(bytes: &[u8], schema: DatSchema) -> Result<Self, AssetError> {
        let mut cur = Cursor::new(bytes, "Tibia.dat");
        let signature = cur.read_u32_le()?;
        let max_item_id = cur.read_u16_le()?;
        let max_outfit_id = cur.read_u16_le()?;
        let max_effect_id = cur.read_u16_le()?;
        let max_missile_id = cur.read_u16_le()?;

        if max_item_id < 100 {
            return Err(AssetError::InvalidHeader {
                context: "Tibia.dat",
                reason: format!("max_item_id ({max_item_id}) < 100"),
            });
        }

        let spr_format = schema.spr_format();
        let items = read_category(&mut cur, schema, spr_format, ThingCategory::Item, 100, max_item_id)?;
        let outfits = read_category(&mut cur, schema, spr_format, ThingCategory::Outfit, 1, max_outfit_id)?;
        let effects = read_category(&mut cur, schema, spr_format, ThingCategory::Effect, 1, max_effect_id)?;
        let missiles = read_category(&mut cur, schema, spr_format, ThingCategory::Missile, 1, max_missile_id)?;

        if cur.pos != bytes.len() {
            return Err(AssetError::TrailingBytes {
                context: "Tibia.dat",
                parsed: cur.pos,
                total: bytes.len(),
                trailing: bytes.len() - cur.pos,
            });
        }

        Ok(Self {
            schema,
            signature,
            max_item_id,
            max_outfit_id,
            max_effect_id,
            max_missile_id,
            items,
            outfits,
            effects,
            missiles,
        })
    }

    /// Retrieves a [`ThingType`] by category and native ID (`items` start at 100, others at 1).
    #[must_use]
    pub fn get(&self, category: ThingCategory, id: ThingId) -> Option<&ThingType> {
        let id = id.0 as usize;
        match category {
            ThingCategory::Item => id.checked_sub(100).and_then(|idx| self.items.get(idx)),
            ThingCategory::Outfit => id.checked_sub(1).and_then(|idx| self.outfits.get(idx)),
            ThingCategory::Effect => id.checked_sub(1).and_then(|idx| self.effects.get(idx)),
            ThingCategory::Missile => id.checked_sub(1).and_then(|idx| self.missiles.get(idx)),
        }
    }
}

fn read_category(
    cur: &mut Cursor<'_>,
    schema: DatSchema,
    spr_format: SprFormat,
    category: ThingCategory,
    start_id: u16,
    end_id: u16,
) -> Result<Vec<ThingType>, AssetError> {
    let count = (end_id as usize).saturating_sub(start_id as usize) + 1;
    let mut out = Vec::with_capacity(count);
    for id in start_id..=end_id {
        let flags = read_flags(cur, schema, category, id as u32)?;
        let layout = read_layout(cur, spr_format)?;
        out.push(ThingType {
            category,
            id: ThingId(id as u32),
            flags,
            layout,
        });
    }
    Ok(out)
}

fn read_flags(
    cur: &mut Cursor<'_>,
    schema: DatSchema,
    category: ThingCategory,
    thing_id: u32,
) -> Result<ThingFlags, AssetError> {
    let mut flags = ThingFlags::default();
    loop {
        let flag_offset = cur.pos;
        let raw = cur.read_u8()?;
        if raw == 0xFF {
            break;
        }

        // Normalize 7.80+ attribute IDs back to the 7.55-7.72 space after
        // handling the newly inserted HasCharges (0x08) flag.
        let normalized = match schema {
            DatSchema::Classic755To772 => raw,
            DatSchema::Classic780To854 => {
                if raw == 0x08 {
                    flags.has_charges = true;
                    continue;
                } else if raw > 0x08 {
                    raw - 1
                } else {
                    raw
                }
            }
        };

        match normalized {
            0x00 => flags.ground_speed = Some(cur.read_u16_le()?),
            0x01 => flags.ground_border = true,
            0x02 => flags.on_bottom = true,
            0x03 => flags.on_top = true,
            0x04 => flags.container = true,
            0x05 => flags.stackable = true,
            0x06 => flags.force_use = true,
            0x07 => flags.multi_use = true,
            0x08 => flags.writable_max_len = Some(cur.read_u16_le()?),
            0x09 => flags.writable_once_max_len = Some(cur.read_u16_le()?),
            0x0A => flags.fluid_container = true,
            0x0B => flags.fluid = true,
            0x0C => flags.not_walkable = true,
            0x0D => flags.not_moveable = true,
            0x0E => flags.block_projectile = true,
            0x0F => flags.not_pathable = true,
            0x10 => flags.pickupable = true,
            0x11 => flags.hangable = true,
            0x12 => flags.hook_south = true,
            0x13 => flags.hook_east = true,
            0x14 => flags.rotateable = true,
            0x15 => {
                let intensity = cur.read_u16_le()?;
                let color = cur.read_u16_le()?;
                flags.light = Some(LightInfo { intensity, color });
            }
            0x16 => flags.dont_hide = true,
            0x17 => flags.floor_change = true,
            0x18 => {
                let x = cur.read_u16_le()?;
                let y = cur.read_u16_le()?;
                flags.offset = Some(Displacement { x, y });
            }
            0x19 => flags.elevation = Some(cur.read_u16_le()?),
            0x1A => flags.lying_corpse = true,
            0x1B => flags.animate_always = true,
            0x1C => flags.minimap_color = Some(cur.read_u16_le()?),
            0x1D => flags.lens_help = Some(cur.read_u16_le()?),
            0x1E => flags.full_ground = true,
            0x1F..=0xFE if schema == DatSchema::Classic755To772 => {
                // Parity with Tibia.exe 7.72 (0x4d1650: `cmp eax, 0x1d; ja 0x4d16b0`):
                // flags >= 0x1E carry no payload and are skipped without aborting.
            }
            _ => {
                return Err(AssetError::UnknownDatFlag {
                    flag: raw,
                    category,
                    thing_id,
                    offset: flag_offset,
                });
            }
        }
    }
    Ok(flags)
}

fn read_layout(cur: &mut Cursor<'_>, spr_format: SprFormat) -> Result<SpriteLayout, AssetError> {
    let width = cur.read_u8()?;
    let height = cur.read_u8()?;
    let raw_exact_size = if width > 1 || height > 1 {
        cur.read_u8()?
    } else {
        32
    };
    let exact_size = if raw_exact_size == 0 {
        32
    } else {
        raw_exact_size.max(1)
    };
    let layers = cur.read_u8()?;
    let pattern_x = cur.read_u8()?;
    let pattern_y = cur.read_u8()?;
    let pattern_z = cur.read_u8()?;
    let animation_phases = cur.read_u8()?;

    if width == 0
        || height == 0
        || layers == 0
        || pattern_x == 0
        || pattern_y == 0
        || pattern_z == 0
        || animation_phases == 0
    {
        return Err(AssetError::InvalidHeader {
            context: "Tibia.dat layout",
            reason: format!(
                "zero dimension in layout (w={width}, h={height}, layers={layers}, px={pattern_x}, py={pattern_y}, pz={pattern_z}, anim={animation_phases})"
            ),
        });
    }

    let count = SpriteLayout::expected_count(
        width,
        height,
        layers,
        pattern_x,
        pattern_y,
        pattern_z,
        animation_phases,
    );
    if count == 0 {
        return Err(AssetError::InvalidHeader {
            context: "Tibia.dat layout",
            reason: "expected sprite count is zero".to_owned(),
        });
    }
    let bytes_per_id = match spr_format {
        SprFormat::ClassicU16 => 2usize,
        SprFormat::ExtendedU32 => 4usize,
    };
    let required_bytes = count
        .checked_mul(bytes_per_id)
        .ok_or_else(|| AssetError::InvalidHeader {
            context: "Tibia.dat layout",
            reason: format!("sprite table byte size overflows usize (count={count})"),
        })?;
    let remaining = cur.data.len().saturating_sub(cur.pos);
    if required_bytes > remaining {
        return Err(AssetError::UnexpectedEof {
            context: "Tibia.dat sprite ids",
            offset: cur.pos,
            needed: required_bytes,
            remaining,
        });
    }
    let mut sprites = Vec::with_capacity(count);
    for _ in 0..count {
        let id = match spr_format {
            SprFormat::ClassicU16 => cur.read_u16_le()? as u32,
            SprFormat::ExtendedU32 => cur.read_u32_le()?,
        };
        sprites.push(SpriteId(id));
    }

    Ok(SpriteLayout {
        width,
        height,
        exact_size,
        layers,
        pattern_x,
        pattern_y,
        pattern_z,
        animation_phases,
        sprites,
    })
}

struct Cursor<'a> {
    data: &'a [u8],
    pos: usize,
    context: &'static str,
}

impl<'a> Cursor<'a> {
    fn new(data: &'a [u8], context: &'static str) -> Self {
        Self {
            data,
            pos: 0,
            context,
        }
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], AssetError> {
        let remaining = self.data.len().saturating_sub(self.pos);
        if remaining < n {
            return Err(AssetError::UnexpectedEof {
                context: self.context,
                offset: self.pos,
                needed: n,
                remaining,
            });
        }
        let slice = &self.data[self.pos..self.pos + n];
        self.pos += n;
        Ok(slice)
    }

    fn read_u8(&mut self) -> Result<u8, AssetError> {
        Ok(self.take(1)?[0])
    }

    fn read_u16_le(&mut self) -> Result<u16, AssetError> {
        let b = self.take(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    fn read_u32_le(&mut self) -> Result<u32, AssetError> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
}
