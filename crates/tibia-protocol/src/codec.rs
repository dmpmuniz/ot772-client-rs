use crate::error::ProtocolError;

/// World coordinate (`x`, `y` tile coordinates, `z` floor `0..=15`; `7` is surface).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Position {
    pub x: u16,
    pub y: u16,
    pub z: u8,
}

impl Position {
    #[must_use]
    pub const fn new(x: u16, y: u16, z: u8) -> Self {
        Self { x, y, z }
    }

    /// Returns a position shifted by `(dx, dy)` on the same floor.
    #[must_use]
    pub fn offset(self, dx: i32, dy: i32) -> Self {
        Self {
            x: (self.x as i32 + dx).clamp(0, u16::MAX as i32) as u16,
            y: (self.y as i32 + dy).clamp(0, u16::MAX as i32) as u16,
            z: self.z,
        }
    }
}

/// Cardinal and diagonal facing/movement directions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Direction {
    North = 0,
    East = 1,
    #[default]
    South = 2,
    West = 3,
    NorthEast = 4,
    SouthEast = 5,
    SouthWest = 6,
    NorthWest = 7,
}

impl Direction {
    pub fn from_u8(v: u8) -> Result<Self, ProtocolError> {
        match v {
            0 => Ok(Self::North),
            1 => Ok(Self::East),
            2 => Ok(Self::South),
            3 => Ok(Self::West),
            4 => Ok(Self::NorthEast),
            5 => Ok(Self::SouthEast),
            6 => Ok(Self::SouthWest),
            7 => Ok(Self::NorthWest),
            _ => Err(ProtocolError::InvalidValue {
                context: "Direction",
                value: v as u32,
            }),
        }
    }

    #[must_use]
    pub const fn delta(self) -> (i32, i32) {
        match self {
            Self::North => (0, -1),
            Self::East => (1, 0),
            Self::South => (0, 1),
            Self::West => (-1, 0),
            Self::NorthEast => (1, -1),
            Self::SouthEast => (1, 1),
            Self::SouthWest => (-1, 1),
            Self::NorthWest => (-1, -1),
        }
    }
}

/// Creature outfit description (`addons` is always `0` on classic 7.72).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Outfit {
    pub look_type: u16,
    pub head: u8,
    pub body: u8,
    pub legs: u8,
    pub feet: u8,
    pub addons: u8,
    /// Used when `look_type == 0` (item disguise / chameleon).
    pub look_type_ex: u16,
}

/// One item instance on the wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ItemStack {
    pub id: u16,
    /// Stack count, fluid color, or rune charge byte when present.
    pub count_or_subtype: u8,
}

impl ItemStack {
    #[must_use]
    pub const fn simple(id: u16) -> Self {
        Self {
            id,
            count_or_subtype: 1,
        }
    }
}

/// Queries item metadata needed to decode variable-length item entries on the wire.
pub trait ItemMetaLookup {
    /// True if the item carries a trailing byte (stackable, fluid container, fluid pool, or chargeable).
    fn has_extra_byte(&self, item_id: u16) -> bool;
}

/// Lookup implementation assuming no item carries an extra byte (for minimal tests).
pub struct NoExtraByteLookup;

impl ItemMetaLookup for NoExtraByteLookup {
    fn has_extra_byte(&self, _item_id: u16) -> bool {
        false
    }
}

/// Little-endian packet reader.
pub struct PacketReader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> PacketReader<'a> {
    #[must_use]
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    #[must_use]
    pub fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.pos)
    }

    #[must_use]
    pub fn position(&self) -> usize {
        self.pos
    }

    pub fn peek_u8(&self) -> Option<u8> {
        self.data.get(self.pos).copied()
    }

    pub fn read_bytes(&mut self, n: usize, context: &'static str) -> Result<&'a [u8], ProtocolError> {
        let remaining = self.remaining();
        if remaining < n {
            return Err(ProtocolError::UnexpectedEof {
                context,
                needed: n,
                remaining,
            });
        }
        let slice = &self.data[self.pos..self.pos + n];
        self.pos += n;
        Ok(slice)
    }

    pub fn read_u8(&mut self) -> Result<u8, ProtocolError> {
        Ok(self.read_bytes(1, "u8")?[0])
    }

    pub fn read_u16(&mut self) -> Result<u16, ProtocolError> {
        let b = self.read_bytes(2, "u16")?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    pub fn read_u32(&mut self) -> Result<u32, ProtocolError> {
        let b = self.read_bytes(4, "u32")?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    /// Reads a classic length-prefixed Latin-1 / Windows-1252 string (`u16 len` + bytes).
    pub fn read_string(&mut self) -> Result<String, ProtocolError> {
        let len = self.read_u16()? as usize;
        let bytes = self.read_bytes(len, "string")?;
        Ok(bytes.iter().map(|&b| b as char).collect())
    }

    pub fn read_position(&mut self) -> Result<Position, ProtocolError> {
        let x = self.read_u16()?;
        let y = self.read_u16()?;
        let z = self.read_u8()?;
        Ok(Position { x, y, z })
    }

    pub fn read_outfit(&mut self, has_addons: bool) -> Result<Outfit, ProtocolError> {
        let look_type = self.read_u16()?;
        if look_type != 0 {
            let head = self.read_u8()?;
            let body = self.read_u8()?;
            let legs = self.read_u8()?;
            let feet = self.read_u8()?;
            let addons = if has_addons { self.read_u8()? } else { 0 };
            Ok(Outfit {
                look_type,
                head,
                body,
                legs,
                feet,
                addons,
                look_type_ex: 0,
            })
        } else {
            let look_type_ex = self.read_u16()?;
            Ok(Outfit {
                look_type: 0,
                look_type_ex,
                ..Default::default()
            })
        }
    }

    pub fn read_item(&mut self, meta: &dyn ItemMetaLookup) -> Result<ItemStack, ProtocolError> {
        let id = self.read_u16()?;
        let count_or_subtype = if meta.has_extra_byte(id) {
            self.read_u8()?
        } else {
            1
        };
        Ok(ItemStack {
            id,
            count_or_subtype,
        })
    }
}

/// Little-endian packet writer.
#[derive(Debug, Default)]
pub struct PacketWriter {
    buf: Vec<u8>,
}

impl PacketWriter {
    #[must_use]
    pub fn new() -> Self {
        Self { buf: Vec::new() }
    }

    #[must_use]
    pub fn with_capacity(cap: usize) -> Self {
        Self {
            buf: Vec::with_capacity(cap),
        }
    }

    pub fn write_u8(&mut self, v: u8) {
        self.buf.push(v);
    }

    pub fn write_u16(&mut self, v: u16) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    pub fn write_u32(&mut self, v: u32) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    pub fn write_bytes(&mut self, bytes: &[u8]) {
        self.buf.extend_from_slice(bytes);
    }

    /// Writes a length-prefixed Latin-1 string (characters > 0xFF map to `'?'`).
    pub fn write_string(&mut self, s: &str) {
        let bytes: Vec<u8> = s
            .chars()
            .map(|c| {
                let code = c as u32;
                if code <= 0xFF { code as u8 } else { b'?' }
            })
            .collect();
        self.write_u16(bytes.len() as u16);
        self.buf.extend_from_slice(&bytes);
    }

    pub fn write_position(&mut self, p: Position) {
        self.write_u16(p.x);
        self.write_u16(p.y);
        self.write_u8(p.z);
    }

    pub fn write_outfit(&mut self, outfit: Outfit, has_addons: bool) {
        self.write_u16(outfit.look_type);
        if outfit.look_type != 0 {
            self.write_u8(outfit.head);
            self.write_u8(outfit.body);
            self.write_u8(outfit.legs);
            self.write_u8(outfit.feet);
            if has_addons {
                self.write_u8(outfit.addons);
            }
        } else {
            self.write_u16(outfit.look_type_ex);
        }
    }

    pub fn write_item(&mut self, item: ItemStack, meta: &dyn ItemMetaLookup) {
        self.write_u16(item.id);
        if meta.has_extra_byte(item.id) {
            self.write_u8(item.count_or_subtype);
        }
    }

    #[must_use]
    pub fn into_bytes(self) -> Vec<u8> {
        self.buf
    }

    #[must_use]
    pub fn as_slice(&self) -> &[u8] {
        &self.buf
    }
}
