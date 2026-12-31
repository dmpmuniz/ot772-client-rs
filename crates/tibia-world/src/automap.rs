use std::collections::{HashMap, VecDeque};
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use tibia_protocol::Position;

/// Native Tibia 7.72 automap block size (`256 x 256` tiles per `%03d%03d%02d.map` file).
pub const AUTOMAP_CHUNK_SIZE: usize = 256;
const BLOCK_BYTES: usize = AUTOMAP_CHUNK_SIZE * AUTOMAP_CHUNK_SIZE; // 0x10000
/// Unexplored cost sentinel verified in `7.72/Tibia.exe` `FUN_004b2e80` (`0xFAFAFAFA`).
pub const AUTOMAP_UNEXPLORED_COST: u8 = 0xFA;
/// Non-walkable tile cost in automap pathing grid.
pub const AUTOMAP_BLOCKED_COST: u8 = 0xFF;
/// LRU block cache capacity matching `GetAutomapBlock` (`0x4b3e80`, `AutomapBlock[10]`).
pub const MAX_CACHED_BLOCKS: usize = 10;
/// Native fixed `char[100]` description capacity (99 UTF-8 bytes + NUL terminator).
pub const AUTOMAP_MARK_TEXT_CAP: usize = 100;

/// Truncates `text` to at most `max_bytes` on a valid UTF-8 character boundary.
#[must_use]
pub fn truncate_utf8(text: &str, max_bytes: usize) -> &str {
    if text.len() <= max_bytes {
        return text;
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// User-placed minimap bookmark rendered with `Tibia.pic[3]` `Skins[74..=87]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutomapMark {
    pub pos: Position,
    pub icon: u8,
    pub description: String,
}

impl AutomapMark {
    /// Returns true if this mark is a deleted tombstone (`X == 0 && Y == 0`, `0x4b3988`).
    #[must_use]
    pub fn is_tombstone(&self) -> bool {
        self.pos.x == 0 && self.pos.y == 0
    }
}

/// One `256x256` floor block matching `Tibia.exe` `0x5d4c40` (`%03d%03d%02d.map`).
#[derive(Debug, Clone)]
pub struct AutomapBlock {
    /// Column-major (`(x & 0xFF) * 256 + (y & 0xFF)`) 216-color palette indices.
    pub colors: Vec<u8>,
    /// Column-major ground speed / cost (`0xFA` unexplored, `0xFF` blocked, `1..=249` walkable).
    pub costs: Vec<u8>,
    pub dirty: bool,
}

impl AutomapBlock {
    fn new() -> Self {
        Self {
            colors: vec![0u8; BLOCK_BYTES],
            costs: vec![AUTOMAP_UNEXPLORED_COST; BLOCK_BYTES],
            dirty: false,
        }
    }

    fn idx(pos: Position) -> usize {
        ((pos.x as usize) & 0xFF) * AUTOMAP_CHUNK_SIZE + ((pos.y as usize) & 0xFF)
    }
}

/// Persistent native Tibia 7.72 automap store (`%03d%03d%02d.map`,
/// verified via REA in `FUN_004b2e80`, `FUN_004b3242`, `FUN_004b36e0`, `FUN_004b3988`,
/// `FUN_004b3e80`, `FUN_004b4370`, and `FUN_004e2f50`).
///
/// Enforces a 10-block LRU cache (`MAX_CACHED_BLOCKS = 10`) mirroring `GetAutomapBlock`.
#[derive(Debug, Clone, Default)]
pub struct AutomapStore {
    blocks: HashMap<(u16, u16, u8), AutomapBlock>,
    /// LRU order: front = least recently used (evict first), back = most recently used.
    lru_order: VecDeque<(u16, u16, u8)>,
    /// Optional backing directory used for flushing evicted dirty blocks.
    storage_dir: Option<PathBuf>,
    pub marks: Vec<AutomapMark>,
    pub dirty: bool,
}

impl AutomapStore {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn block_key(pos: Position) -> (u16, u16, u8) {
        (pos.x >> 8, pos.y >> 8, pos.z)
    }

    #[must_use]
    pub fn block_filename(bx: u16, by: u16, bz: u8) -> String {
        format!("{bx:03}{by:03}{bz:02}.map")
    }

    /// Sets an optional directory where dirty evicted blocks are flushed.
    pub fn set_storage_dir(&mut self, dir: impl Into<PathBuf>) {
        self.storage_dir = Some(dir.into());
    }

    /// Marks `key` as most-recently-used in the LRU queue.
    fn touch_lru(&mut self, key: (u16, u16, u8)) {
        if let Some(pos) = self.lru_order.iter().position(|&k| k == key) {
            self.lru_order.remove(pos);
        }
        self.lru_order.push_back(key);
    }

    /// Inserts or retrieves a block, evicting the LRU block if cache exceeds `MAX_CACHED_BLOCKS`.
    fn ensure_block_mut(&mut self, key: (u16, u16, u8)) -> &mut AutomapBlock {
        if !self.blocks.contains_key(&key) {
            while self.blocks.len() >= MAX_CACHED_BLOCKS {
                if let Some(evict_key) = self.lru_order.pop_front() {
                    if let Some(dir) = self.storage_dir.clone()
                        && self.blocks.get(&evict_key).is_some_and(|b| b.dirty)
                    {
                        let _ = self.write_block_to_dir(evict_key, &dir);
                    }
                    self.blocks.remove(&evict_key);
                } else {
                    break;
                }
            }
            self.blocks.insert(key, AutomapBlock::new());
        }
        self.touch_lru(key);
        self.blocks.get_mut(&key).expect("block inserted")
    }

    /// Returns the number of blocks currently resident in the LRU cache (`<= MAX_CACHED_BLOCKS`).
    #[must_use]
    pub fn cached_block_count(&self) -> usize {
        self.blocks.len()
    }

    /// Returns the current LRU order (oldest first, newest last) for diagnostics/testing.
    #[must_use]
    pub fn lru_keys(&self) -> Vec<(u16, u16, u8)> {
        self.lru_order.iter().copied().collect()
    }

    /// Accesses a cached block and promotes it to MRU (matching `GetAutomapBlock` `0x4b3e80`).
    pub fn touch_block(&mut self, pos: Position) -> bool {
        let key = Self::block_key(pos);
        if self.blocks.contains_key(&key) {
            self.touch_lru(key);
            true
        } else {
            false
        }
    }

    pub fn record_tile(&mut self, pos: Position, color_216: u8) {
        self.record_tile_with_cost(pos, color_216, 100);
    }

    pub fn record_tile_with_cost(&mut self, pos: Position, color_216: u8, cost: u8) {
        let key = Self::block_key(pos);
        let idx = AutomapBlock::idx(pos);
        let c = color_216.min(215);
        let block = self.ensure_block_mut(key);
        if block.colors[idx] != c || block.costs[idx] != cost {
            block.colors[idx] = c;
            block.costs[idx] = cost;
            block.dirty = true;
            self.dirty = true;
        }
    }

    #[must_use]
    pub fn color_at(&self, pos: Position) -> Option<u8> {
        let key = Self::block_key(pos);
        let block = self.blocks.get(&key)?;
        let idx = AutomapBlock::idx(pos);
        (block.costs[idx] != AUTOMAP_UNEXPLORED_COST).then_some(block.colors[idx])
    }

    #[must_use]
    pub fn cost_at(&self, pos: Position) -> u8 {
        let key = Self::block_key(pos);
        self.blocks
            .get(&key)
            .map_or(AUTOMAP_UNEXPLORED_COST, |b| b.costs[AutomapBlock::idx(pos)])
    }

    pub fn add_mark(&mut self, mut mark: AutomapMark) {
        let truncated = truncate_utf8(&mark.description, AUTOMAP_MARK_TEXT_CAP - 1).to_owned();
        mark.description = truncated;
        let key = Self::block_key(mark.pos);
        self.ensure_block_mut(key).dirty = true;
        self.marks.push(mark);
        self.dirty = true;
    }

    pub fn remove_mark_near(&mut self, pos: Position) -> bool {
        let before = self.marks.len();
        self.marks.retain(|m| {
            let keep = m.pos.z != pos.z
                || (m.pos.x as i32 - pos.x as i32).abs() > 2
                || (m.pos.y as i32 - pos.y as i32).abs() > 2;
            if !keep {
                let key = Self::block_key(m.pos);
                if let Some(b) = self.blocks.get_mut(&key) {
                    b.dirty = true;
                }
            }
            keep
        });
        let removed = self.marks.len() != before;
        if removed {
            self.dirty = true;
        }
        removed
    }

    #[must_use]
    pub fn chunk_count(&self) -> usize {
        self.blocks.len()
    }

    /// Encodes one cached block into native `%03d%03d%02d.map` wire bytes:
    /// compacts tombstones (`x == 0 && y == 0`) and truncates mark descriptions to
    /// 99 UTF-8 bytes (`AUTOMAP_MARK_TEXT_CAP - 1`).
    #[must_use]
    pub fn encode_block(&self, key: (u16, u16, u8)) -> Option<Vec<u8>> {
        let block = self.blocks.get(&key)?;
        let mut buf = Vec::with_capacity(BLOCK_BYTES * 2 + 4);
        buf.extend_from_slice(&block.colors);
        buf.extend_from_slice(&block.costs);

        let block_marks: Vec<&AutomapMark> = self
            .marks
            .iter()
            .filter(|m| !m.is_tombstone() && Self::block_key(m.pos) == key)
            .collect();
        buf.extend_from_slice(&(block_marks.len() as u32).to_le_bytes());
        for m in block_marks {
            buf.extend_from_slice(&(m.pos.x as u32).to_le_bytes());
            buf.extend_from_slice(&(m.pos.y as u32).to_le_bytes());
            buf.extend_from_slice(&(m.icon as u32).to_le_bytes());
            let truncated = truncate_utf8(&m.description, AUTOMAP_MARK_TEXT_CAP - 1);
            let bytes = truncated.as_bytes();
            let len = bytes.len();
            buf.extend_from_slice(&(len as u16).to_le_bytes());
            buf.extend_from_slice(bytes);
        }
        Some(buf)
    }

    fn write_block_to_dir(&self, key: (u16, u16, u8), dir: &Path) -> io::Result<()> {
        let Some(buf) = self.encode_block(key) else {
            return Ok(());
        };
        let path = dir.join(Self::block_filename(key.0, key.1, key.2));
        let mut file = fs::File::create(path)?;
        file.write_all(&buf)?;
        Ok(())
    }

    /// Writes every dirty block to `%03d%03d%02d.map` in `dir`, matching `FUN_004b3988`.
    /// Compacts tombstone marks (`x == 0 && y == 0`) and truncates descriptions to 99 bytes.
    pub fn save_to_dir(&mut self, dir: &Path) -> io::Result<()> {
        fs::create_dir_all(dir)?;
        // Compact tombstones in memory before saving.
        self.marks.retain(|m| !m.is_tombstone());
        let mut keys: Vec<_> = self.blocks.keys().copied().collect();
        keys.sort_unstable();
        for key in keys {
            let has_marks = self.marks.iter().any(|m| Self::block_key(m.pos) == key);
            let is_dirty = self.blocks.get(&key).is_some_and(|b| b.dirty);
            if !is_dirty && !has_marks {
                continue;
            }
            self.write_block_to_dir(key, dir)?;
            if let Some(b) = self.blocks.get_mut(&key) {
                b.dirty = false;
            }
        }
        self.dirty = false;
        Ok(())
    }

    /// Loads native `%03d%03d%02d.map` files from `dir` (`FUN_004b3242`),
    /// respecting the `MAX_CACHED_BLOCKS = 10` LRU cache limit.
    pub fn load_from_dir(dir: &Path) -> io::Result<Self> {
        let mut store = Self::new();
        store.storage_dir = Some(dir.to_path_buf());
        let entries = match fs::read_dir(dir) {
            Ok(e) => e,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(store),
            Err(e) => return Err(e),
        };
        let mut paths: Vec<((u16, u16, u8), PathBuf)> = Vec::new();
        for entry in entries.flatten() {
            let name_os = entry.file_name();
            let Some(name) = name_os.to_str() else {
                continue;
            };
            let Some(key) = parse_map_filename(name) else {
                continue;
            };
            paths.push((key, entry.path()));
        }
        paths.sort_unstable_by_key(|(k, _)| *k);

        for (key, path) in paths {
            let (_, _, bz) = key;
            let mut file = match fs::File::open(path) {
                Ok(f) => f,
                Err(_) => continue,
            };
            let mut buf = Vec::new();
            if file.read_to_end(&mut buf).is_err() || buf.len() < BLOCK_BYTES * 2 {
                continue;
            }
            let colors = buf[..BLOCK_BYTES].to_vec();
            let costs = buf[BLOCK_BYTES..BLOCK_BYTES * 2].to_vec();

            while store.blocks.len() >= MAX_CACHED_BLOCKS {
                if let Some(evict_key) = store.lru_order.pop_front() {
                    store.blocks.remove(&evict_key);
                } else {
                    break;
                }
            }
            store.blocks.insert(
                key,
                AutomapBlock {
                    colors,
                    costs,
                    dirty: false,
                },
            );
            store.touch_lru(key);

            let mut pos = BLOCK_BYTES * 2;
            if pos + 4 <= buf.len() {
                let mark_count = read_u32(&buf, &mut pos).unwrap_or(0) as usize;
                for _ in 0..mark_count {
                    let (Ok(x), Ok(y), Ok(icon), Ok(len)) = (
                        read_u32(&buf, &mut pos),
                        read_u32(&buf, &mut pos),
                        read_u32(&buf, &mut pos),
                        read_u16(&buf, &mut pos),
                    ) else {
                        break;
                    };
                    let len = len as usize;
                    if pos + len > buf.len() {
                        break;
                    }
                    let raw_desc = String::from_utf8_lossy(&buf[pos..pos + len]);
                    let description =
                        truncate_utf8(&raw_desc, AUTOMAP_MARK_TEXT_CAP - 1).to_owned();
                    pos += len;
                    if x == 0 && y == 0 {
                        // Skip tombstones on load as well.
                        continue;
                    }
                    store.marks.push(AutomapMark {
                        pos: Position::new(x as u16, y as u16, bz),
                        icon: (icon % 14) as u8,
                        description,
                    });
                }
            }
        }
        Ok(store)
    }
}

fn parse_map_filename(name: &str) -> Option<(u16, u16, u8)> {
    let stem = name.strip_suffix(".map")?;
    if stem.len() != 8 || !stem.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let bx: u16 = stem[0..3].parse().ok()?;
    let by: u16 = stem[3..6].parse().ok()?;
    let bz: u8 = stem[6..8].parse().ok()?;
    if bx > 999 || by > 999 || bz > 15 {
        return None;
    }
    Some((bx, by, bz))
}

fn read_u16(buf: &[u8], pos: &mut usize) -> io::Result<u16> {
    let s = buf
        .get(*pos..*pos + 2)
        .ok_or_else(|| io::Error::new(io::ErrorKind::UnexpectedEof, "truncated u16"))?;
    *pos += 2;
    Ok(u16::from_le_bytes([s[0], s[1]]))
}

fn read_u32(buf: &[u8], pos: &mut usize) -> io::Result<u32> {
    let s = buf
        .get(*pos..*pos + 4)
        .ok_or_else(|| io::Error::new(io::ErrorKind::UnexpectedEof, "truncated u32"))?;
    *pos += 4;
    Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lru_cache_evicts_oldest_block_at_capacity_10() {
        let mut store = AutomapStore::new();
        for i in 0..10u16 {
            let p = Position::new(i * 256 + 1, 1, 7);
            store.record_tile(p, (i as u8) + 1);
        }
        assert_eq!(store.cached_block_count(), MAX_CACHED_BLOCKS);

        // Touch block 0 so block 1 becomes the LRU victim.
        assert!(store.touch_block(Position::new(1, 1, 7)));

        // Insert block 10 -> should evict block 1, keeping 0 and 2..=10.
        store.record_tile(Position::new(10 * 256 + 1, 1, 7), 42);
        assert_eq!(store.cached_block_count(), MAX_CACHED_BLOCKS);
        assert!(store.color_at(Position::new(1, 1, 7)).is_some());
        assert!(store.color_at(Position::new(256 + 1, 1, 7)).is_none());
        assert_eq!(store.color_at(Position::new(10 * 256 + 1, 1, 7)), Some(42));
    }

    #[test]
    fn encode_compacts_tombstones_and_truncates_utf8_mark_text() {
        let mut store = AutomapStore::new();
        let valid_pos = Position::new(32005, 32005, 7);
        store.record_tile(valid_pos, 24);
        // Tombstone at (0, 0) in same block key? Use encode_block for block (0, 0, 7).
        let p_zero_block = Position::new(10, 10, 7);
        store.record_tile(p_zero_block, 12);
        store.marks.push(AutomapMark {
            pos: Position::new(0, 0, 7),
            icon: 0,
            description: "Deleted".to_owned(),
        });
        // 98 ASCII bytes + 2-byte UTF-8 char 'é' (100 bytes total) -> truncates cleanly to 98 bytes!
        let long_desc = format!("{}é", "a".repeat(98));
        store.marks.push(AutomapMark {
            pos: p_zero_block,
            icon: 3,
            description: long_desc,
        });

        let encoded = store.encode_block((0, 0, 7)).expect("block exists");
        let mut pos = BLOCK_BYTES * 2;
        let mark_count = read_u32(&encoded, &mut pos).unwrap();
        assert_eq!(mark_count, 1, "tombstone must be compacted out");
        let x = read_u32(&encoded, &mut pos).unwrap();
        let y = read_u32(&encoded, &mut pos).unwrap();
        let icon = read_u32(&encoded, &mut pos).unwrap();
        let desc_len = read_u16(&encoded, &mut pos).unwrap() as usize;
        assert_eq!((x, y, icon), (10, 10, 3));
        assert_eq!(desc_len, 98, "UTF-8 boundary preserved under 99-byte cap");
        let desc = std::str::from_utf8(&encoded[pos..pos + desc_len]).unwrap();
        assert_eq!(desc, "a".repeat(98));
    }
}
