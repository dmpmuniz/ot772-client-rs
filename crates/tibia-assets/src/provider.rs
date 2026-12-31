use std::collections::{HashMap, VecDeque};
use std::path::Path;
use std::sync::Mutex;

use crate::dat::{DatFile, DatSchema};
use crate::error::AssetError;
use crate::pic::PicFile;
use crate::spr::{CLASSIC_SPRITE_DIM, SprFile, SprFormat};
use crate::types::{SpriteBitmap, SpriteId, ThingCategory, ThingId, ThingType};

/// Default byte budget for [`OverlayAssetProvider`]'s decoded sprite LRU cache (10 MiB,
/// matching the classic 1:1 target budget).
pub const DEFAULT_SPRITE_CACHE_BYTES: usize = 10 * 1024 * 1024;

/// Snapshot of sprite LRU cache usage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpriteCacheStats {
    pub entries: usize,
    pub used_bytes: usize,
    pub budget_bytes: usize,
    pub hits: u64,
    pub misses: u64,
    pub evictions: u64,
}

#[derive(Debug)]
struct LruSpriteCache {
    budget_bytes: usize,
    used_bytes: usize,
    entries: HashMap<SpriteId, SpriteBitmap>,
    order: VecDeque<SpriteId>,
    hits: u64,
    misses: u64,
    evictions: u64,
}

impl LruSpriteCache {
    fn new(budget_bytes: usize) -> Self {
        Self {
            budget_bytes,
            used_bytes: 0,
            entries: HashMap::new(),
            order: VecDeque::new(),
            hits: 0,
            misses: 0,
            evictions: 0,
        }
    }

    fn bitmap_bytes(bmp: &SpriteBitmap) -> usize {
        bmp.rgba.len()
    }

    fn get(&mut self, id: SpriteId) -> Option<SpriteBitmap> {
        if let Some(bmp) = self.entries.get(&id).cloned() {
            self.hits += 1;
            self.touch(id);
            Some(bmp)
        } else {
            self.misses += 1;
            None
        }
    }

    fn touch(&mut self, id: SpriteId) {
        if let Some(pos) = self.order.iter().position(|&k| k == id) {
            self.order.remove(pos);
        }
        self.order.push_back(id);
    }

    fn insert(&mut self, id: SpriteId, bmp: SpriteBitmap) {
        let size = Self::bitmap_bytes(&bmp);
        if self.budget_bytes == 0 || size > self.budget_bytes {
            return;
        }
        if let Some(prev) = self.entries.remove(&id) {
            self.used_bytes = self.used_bytes.saturating_sub(Self::bitmap_bytes(&prev));
            if let Some(pos) = self.order.iter().position(|&k| k == id) {
                self.order.remove(pos);
            }
        }
        while self.used_bytes + size > self.budget_bytes {
            if let Some(oldest) = self.order.pop_front() {
                if let Some(evicted) = self.entries.remove(&oldest) {
                    self.used_bytes = self
                        .used_bytes
                        .saturating_sub(Self::bitmap_bytes(&evicted));
                    self.evictions += 1;
                }
            } else {
                break;
            }
        }
        self.used_bytes += size;
        self.order.push_back(id);
        self.entries.insert(id, bmp);
    }

    fn remove(&mut self, id: SpriteId) {
        if let Some(prev) = self.entries.remove(&id) {
            self.used_bytes = self.used_bytes.saturating_sub(Self::bitmap_bytes(&prev));
            if let Some(pos) = self.order.iter().position(|&k| k == id) {
                self.order.remove(pos);
            }
        }
    }

    fn clear(&mut self) {
        self.entries.clear();
        self.order.clear();
        self.used_bytes = 0;
    }

    fn set_budget(&mut self, budget_bytes: usize) {
        self.budget_bytes = budget_bytes;
        while self.used_bytes > self.budget_bytes {
            if let Some(oldest) = self.order.pop_front() {
                if let Some(evicted) = self.entries.remove(&oldest) {
                    self.used_bytes = self
                        .used_bytes
                        .saturating_sub(Self::bitmap_bytes(&evicted));
                    self.evictions += 1;
                }
            } else {
                break;
            }
        }
    }

    fn stats(&self) -> SpriteCacheStats {
        SpriteCacheStats {
            entries: self.entries.len(),
            used_bytes: self.used_bytes,
            budget_bytes: self.budget_bytes,
            hits: self.hits,
            misses: self.misses,
            evictions: self.evictions,
        }
    }
}

/// Abstract source of thing metadata, sprites, and UI images.
///
/// The renderer and world layers depend solely on this trait so classic 32x32
/// `.dat`/`.spr`/`.pic` packs and future custom HD (64x64 / 128x128) packs can
/// be swapped or layered transparently.
pub trait AssetProvider {
    /// Nominal logical tile pixel size of this pack (32 for classic Tibia).
    fn tile_size_px(&self) -> u32;

    /// Looks up metadata for an item, outfit, effect, or missile.
    fn thing(&self, category: ThingCategory, id: ThingId) -> Option<&ThingType>;

    /// Loads or decodes a sprite bitmap (may have arbitrary HD resolution).
    fn load_sprite(&self, id: SpriteId) -> Result<SpriteBitmap, AssetError>;

    /// Loads or decodes a UI image (index matches `Tibia.pic` conventions).
    fn load_pic(&self, index: usize) -> Result<SpriteBitmap, AssetError>;

    /// Returns the underlying `DatFile` when backed by classic assets.
    fn dat_file(&self) -> Option<&DatFile> {
        None
    }
}

/// Classic Tibia asset pack backed by `Tibia.dat`, `Tibia.spr`, and `Tibia.pic`.
#[derive(Debug, Clone)]
pub struct ClassicAssetPack {
    pub dat: DatFile,
    pub spr: SprFile,
    pub pic: PicFile,
}

impl ClassicAssetPack {
    /// Loads `Tibia.dat`, `Tibia.spr`, and `Tibia.pic` from `dir`.
    pub fn from_dir(
        dir: impl AsRef<Path>,
        dat_schema: DatSchema,
        spr_format: SprFormat,
    ) -> Result<Self, AssetError> {
        let dir = dir.as_ref();
        let dat = DatFile::from_file(dir.join("Tibia.dat"), dat_schema)?;
        let spr = SprFile::from_file(dir.join("Tibia.spr"), spr_format)?;
        let pic = PicFile::from_file(dir.join("Tibia.pic"))?;
        Ok(Self { dat, spr, pic })
    }
}

impl AssetProvider for ClassicAssetPack {
    fn tile_size_px(&self) -> u32 {
        CLASSIC_SPRITE_DIM
    }

    fn thing(&self, category: ThingCategory, id: ThingId) -> Option<&ThingType> {
        self.dat.get(category, id)
    }

    fn load_sprite(&self, id: SpriteId) -> Result<SpriteBitmap, AssetError> {
        self.spr.decode_sprite(id)
    }

    fn load_pic(&self, index: usize) -> Result<SpriteBitmap, AssetError> {
        self.pic.decode_image(index)
    }

    fn dat_file(&self) -> Option<&DatFile> {
        Some(&self.dat)
    }
}

/// Layered asset provider that overlays custom/HD overrides on top of a base
/// provider (typically [`ClassicAssetPack`]), falling back cleanly for any
/// asset that has not been replaced yet.
///
/// Decoded base sprites are cached in a thread-safe LRU cache bounded by a
/// configurable byte budget ([`DEFAULT_SPRITE_CACHE_BYTES`], 10 MiB by default).
#[derive(Debug)]
pub struct OverlayAssetProvider<B: AssetProvider> {
    base: B,
    tile_size_px: u32,
    sprite_overrides: HashMap<SpriteId, SpriteBitmap>,
    thing_overrides: HashMap<(ThingCategory, ThingId), ThingType>,
    pic_overrides: HashMap<usize, SpriteBitmap>,
    sprite_cache: Mutex<LruSpriteCache>,
}

impl<B: AssetProvider + Clone> Clone for OverlayAssetProvider<B> {
    fn clone(&self) -> Self {
        let budget = self
            .sprite_cache
            .lock()
            .map_or(DEFAULT_SPRITE_CACHE_BYTES, |c| c.budget_bytes);
        Self {
            base: self.base.clone(),
            tile_size_px: self.tile_size_px,
            sprite_overrides: self.sprite_overrides.clone(),
            thing_overrides: self.thing_overrides.clone(),
            pic_overrides: self.pic_overrides.clone(),
            sprite_cache: Mutex::new(LruSpriteCache::new(budget)),
        }
    }
}

impl<B: AssetProvider> OverlayAssetProvider<B> {
    /// Wraps `base` with an initially empty override layer and the default
    /// 10 MiB decoded sprite LRU cache.
    pub fn new(base: B) -> Self {
        Self::with_cache_budget(base, DEFAULT_SPRITE_CACHE_BYTES)
    }

    /// Wraps `base` with a custom decoded sprite LRU cache byte budget.
    pub fn with_cache_budget(base: B, budget_bytes: usize) -> Self {
        let tile_size_px = base.tile_size_px();
        Self {
            base,
            tile_size_px,
            sprite_overrides: HashMap::new(),
            thing_overrides: HashMap::new(),
            pic_overrides: HashMap::new(),
            sprite_cache: Mutex::new(LruSpriteCache::new(budget_bytes)),
        }
    }

    /// Updates the LRU cache byte budget, evicting least-recently-used entries if needed.
    pub fn set_cache_budget_bytes(&self, budget_bytes: usize) {
        if let Ok(mut cache) = self.sprite_cache.lock() {
            cache.set_budget(budget_bytes);
        }
    }

    /// Clears all cached base sprites (overrides are preserved).
    pub fn clear_cache(&self) {
        if let Ok(mut cache) = self.sprite_cache.lock() {
            cache.clear();
        }
    }

    /// Returns a snapshot of sprite LRU cache statistics.
    #[must_use]
    pub fn cache_stats(&self) -> SpriteCacheStats {
        self.sprite_cache
            .lock()
            .map_or(
                SpriteCacheStats {
                    entries: 0,
                    used_bytes: 0,
                    budget_bytes: 0,
                    hits: 0,
                    misses: 0,
                    evictions: 0,
                },
                |c| c.stats(),
            )
    }

    /// Sets the nominal tile size reported by this overlay (e.g. `64` or `128`).
    pub fn set_tile_size_px(&mut self, tile_size_px: u32) {
        self.tile_size_px = tile_size_px;
    }

    /// Replaces a single sprite ID with a custom bitmap (any dimensions).
    pub fn override_sprite(&mut self, id: SpriteId, bitmap: SpriteBitmap) {
        if let Ok(mut cache) = self.sprite_cache.lock() {
            cache.remove(id);
        }
        self.sprite_overrides.insert(id, bitmap);
    }

    /// Replaces metadata for a single `(category, id)` entry.
    pub fn override_thing(&mut self, thing: ThingType) {
        self.thing_overrides
            .insert((thing.category, thing.id), thing);
    }

    /// Replaces a UI image entry.
    pub fn override_pic(&mut self, index: usize, bitmap: SpriteBitmap) {
        self.pic_overrides.insert(index, bitmap);
    }

    /// Returns a reference to the underlying base provider.
    #[must_use]
    pub fn base(&self) -> &B {
        &self.base
    }
}

impl<B: AssetProvider> AssetProvider for OverlayAssetProvider<B> {
    fn tile_size_px(&self) -> u32 {
        self.tile_size_px
    }

    fn thing(&self, category: ThingCategory, id: ThingId) -> Option<&ThingType> {
        self.thing_overrides
            .get(&(category, id))
            .or_else(|| self.base.thing(category, id))
    }

    fn load_sprite(&self, id: SpriteId) -> Result<SpriteBitmap, AssetError> {
        if let Some(ov) = self.sprite_overrides.get(&id) {
            return Ok(ov.clone());
        }
        if let Ok(mut cache) = self.sprite_cache.lock()
            && let Some(hit) = cache.get(id)
        {
            return Ok(hit);
        }
        let bmp = self.base.load_sprite(id)?;
        if let Ok(mut cache) = self.sprite_cache.lock() {
            cache.insert(id, bmp.clone());
        }
        Ok(bmp)
    }

    fn load_pic(&self, index: usize) -> Result<SpriteBitmap, AssetError> {
        if let Some(ov) = self.pic_overrides.get(&index) {
            return Ok(ov.clone());
        }
        self.base.load_pic(index)
    }

    fn dat_file(&self) -> Option<&DatFile> {
        self.base.dat_file()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct CountingBase {
        loads: AtomicUsize,
        pixel: u8,
    }

    impl AssetProvider for CountingBase {
        fn tile_size_px(&self) -> u32 {
            32
        }

        fn thing(&self, _category: ThingCategory, _id: ThingId) -> Option<&ThingType> {
            None
        }

        fn load_sprite(&self, id: SpriteId) -> Result<SpriteBitmap, AssetError> {
            self.loads.fetch_add(1, Ordering::Relaxed);
            Ok(SpriteBitmap {
                width: 2,
                height: 2,
                rgba: [id.0 as u8, self.pixel, 0, 255].repeat(4),
            })
        }

        fn load_pic(&self, index: usize) -> Result<SpriteBitmap, AssetError> {
            Err(AssetError::PicImageOutOfRange { index, count: 0 })
        }
    }

    #[test]
    fn overlay_lru_evicts_oldest_and_promotes_hits() {
        let base = CountingBase {
            loads: AtomicUsize::new(0),
            pixel: 9,
        };
        // Each 2x2 RGBA bitmap is 16 bytes -> budget 32 bytes fits 2 sprites.
        let overlay = OverlayAssetProvider::with_cache_budget(base, 32);

        let _ = overlay.load_sprite(SpriteId(1)).unwrap();
        let _ = overlay.load_sprite(SpriteId(2)).unwrap();
        assert_eq!(overlay.base().loads.load(Ordering::Relaxed), 2);
        assert_eq!(overlay.cache_stats().entries, 2);

        // Touch sprite 1 (hit -> promoted to MRU); sprite 2 is now LRU.
        let _ = overlay.load_sprite(SpriteId(1)).unwrap();
        assert_eq!(overlay.base().loads.load(Ordering::Relaxed), 2);
        assert_eq!(overlay.cache_stats().hits, 1);

        // Loading sprite 3 evicts sprite 2, keeps sprite 1.
        let _ = overlay.load_sprite(SpriteId(3)).unwrap();
        assert_eq!(overlay.base().loads.load(Ordering::Relaxed), 3);
        assert_eq!(overlay.cache_stats().evictions, 1);

        let _ = overlay.load_sprite(SpriteId(1)).unwrap();
        assert_eq!(overlay.base().loads.load(Ordering::Relaxed), 3);
        assert_eq!(overlay.cache_stats().hits, 2);

        let _ = overlay.load_sprite(SpriteId(2)).unwrap();
        assert_eq!(overlay.base().loads.load(Ordering::Relaxed), 4);
    }

    #[test]
    fn overlay_override_bypasses_and_invalidates_cache() {
        let base = CountingBase {
            loads: AtomicUsize::new(0),
            pixel: 1,
        };
        let mut overlay = OverlayAssetProvider::with_cache_budget(base, 64);
        let orig = overlay.load_sprite(SpriteId(5)).unwrap();
        assert_eq!(orig.rgba[1], 1);
        assert_eq!(overlay.cache_stats().entries, 1);

        let custom = SpriteBitmap {
            width: 1,
            height: 1,
            rgba: vec![200, 100, 50, 255],
        };
        overlay.override_sprite(SpriteId(5), custom.clone());
        assert_eq!(overlay.cache_stats().entries, 0);
        assert_eq!(overlay.load_sprite(SpriteId(5)).unwrap(), custom);
    }
}
