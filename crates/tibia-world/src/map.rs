use std::collections::HashMap;

use tibia_assets::{DatFile, ThingCategory, ThingId};
use tibia_protocol::{AwareRange, ItemStack, Position};

pub const CHUNK_SIZE: usize = 16;

/// One object stored inside a [`Tile`] stack (no fixed 10-item limit).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TileThing {
    Item(ItemStack),
    Creature(u32),
}

/// Tile contents plus the tick when it was last refreshed inside the live server window.
#[derive(Debug, Clone, Default)]
pub struct Tile {
    pub things: Vec<TileThing>,
    /// Monotonic tick of the last live map update touching this tile.
    pub last_live_tick: u64,
}

impl Tile {
    pub fn clear(&mut self, tick: u64) {
        self.things.clear();
        self.last_live_tick = tick;
    }

    pub fn push(&mut self, thing: TileThing, tick: u64) {
        self.things.push(thing);
        self.last_live_tick = tick;
    }

    /// Removes the item/creature at `stack_pos` if present.
    pub fn remove_at(&mut self, stack_pos: usize, tick: u64) -> Option<TileThing> {
        if stack_pos < self.things.len() {
            self.last_live_tick = tick;
            Some(self.things.remove(stack_pos))
        } else {
            None
        }
    }

    /// Returns static items only (used for AoE2-style Fog-of-War rendering outside live range).
    pub fn static_items(&self) -> impl Iterator<Item = ItemStack> + '_ {
        self.things.iter().filter_map(|t| match *t {
            TileThing::Item(it) => Some(it),
            TileThing::Creature(_) => None,
        })
    }
}

/// Coordinates of one `16x16` map chunk on a given floor `z`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ChunkCoord {
    pub cx: i32,
    pub cy: i32,
    pub z: u8,
}

impl ChunkCoord {
    #[must_use]
    pub fn from_pos(pos: Position) -> (Self, usize, usize) {
        let cx = (pos.x as i32).div_euclid(CHUNK_SIZE as i32);
        let cy = (pos.y as i32).div_euclid(CHUNK_SIZE as i32);
        let lx = (pos.x as i32).rem_euclid(CHUNK_SIZE as i32) as usize;
        let ly = (pos.y as i32).rem_euclid(CHUNK_SIZE as i32) as usize;
        (Self { cx, cy, z: pos.z }, lx, ly)
    }
}

/// Dense `16x16` tile block allocated lazily on first visit.
#[derive(Debug, Clone)]
pub struct Chunk {
    tiles: Box<[Tile; CHUNK_SIZE * CHUNK_SIZE]>,
}

impl Default for Chunk {
    fn default() -> Self {
        let v: Vec<Tile> = (0..CHUNK_SIZE * CHUNK_SIZE).map(|_| Tile::default()).collect();
        let boxed: Box<[Tile; CHUNK_SIZE * CHUNK_SIZE]> =
            v.into_boxed_slice().try_into().expect("exact chunk size");
        Self { tiles: boxed }
    }
}

impl Chunk {
    #[must_use]
    pub fn get(&self, lx: usize, ly: usize) -> &Tile {
        &self.tiles[ly * CHUNK_SIZE + lx]
    }

    pub fn get_mut(&mut self, lx: usize, ly: usize) -> &mut Tile {
        &mut self.tiles[ly * CHUNK_SIZE + lx]
    }
}

/// Sparse chunked map cache retaining explored terrain outside the live server window.
#[derive(Debug, Clone)]
pub struct ChunkedMapCache {
    chunks: HashMap<ChunkCoord, Chunk>,
    pub aware_range: AwareRange,
    pub tick: u64,
}

impl ChunkedMapCache {
    #[must_use]
    pub fn new(aware_range: AwareRange) -> Self {
        Self {
            chunks: HashMap::new(),
            aware_range,
            tick: 1,
        }
    }

    pub fn advance_tick(&mut self) {
        self.tick = self.tick.saturating_add(1);
    }

    #[must_use]
    pub fn get_tile(&self, pos: Position) -> Option<&Tile> {
        let (cc, lx, ly) = ChunkCoord::from_pos(pos);
        let tile = self.chunks.get(&cc)?.get(lx, ly);
        if tile.last_live_tick == 0 {
            None
        } else {
            Some(tile)
        }
    }

    pub fn get_tile_mut(&mut self, pos: Position) -> &mut Tile {
        let (cc, lx, ly) = ChunkCoord::from_pos(pos);
        self.chunks.entry(cc).or_default().get_mut(lx, ly)
    }

    /// True if `pos` falls inside the server's live aware range centered on `player_pos`.
    #[must_use]
    pub fn is_live(&self, pos: Position, player_pos: Position) -> bool {
        let dz = player_pos.z as i32 - pos.z as i32;
        let dx = (pos.x as i32 - dz) - player_pos.x as i32;
        let dy = (pos.y as i32 - dz) - player_pos.y as i32;
        dx >= -self.aware_range.left
            && dx <= self.aware_range.right
            && dy >= -self.aware_range.top
            && dy <= self.aware_range.bottom
    }

    /// Returns `true` if no item on the tile at `pos` sets `block_projectile`
    /// (flag `0x0e` `UNSIGHT`, parity `FUN_004be390` `IsFieldTransparent`).
    #[must_use]
    pub fn is_field_transparent(&self, pos: Position, dat: &DatFile) -> bool {
        let Some(tile) = self.get_tile(pos) else {
            return true;
        };
        for th in &tile.things {
            if let TileThing::Item(it) = *th
                && let Some(meta) = dat.get(ThingCategory::Item, ThingId(it.id as u32))
                && meta.flags.block_projectile
            {
                return false;
            }
        }
        true
    }

    /// Number of allocated chunks (for diagnostics/telemetry).
    #[must_use]
    pub fn chunk_count(&self) -> usize {
        self.chunks.len()
    }
}
