/// Opaque sprite identifier widened to `u32` so classic `u16` `.spr` files,
/// extended `u32` `.spr` files (9.60+), and custom HD packs share one type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct SpriteId(pub u32);

/// Identifier for a thing inside its [`ThingCategory`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct ThingId(pub u32);

/// Asset categories stored sequentially in `Tibia.dat`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ThingCategory {
    Item,
    Outfit,
    Effect,
    Missile,
}

/// Variable-resolution RGBA8 bitmap (row-major, 4 bytes per pixel).
///
/// Classic `.spr` assets decode to 32x32, while `.pic` entries and future HD
/// override packs may carry arbitrary dimensions (e.g. 64x64, 128x128).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpriteBitmap {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl SpriteBitmap {
    /// Creates a fully transparent RGBA8 bitmap of size `width x height`.
    #[must_use]
    pub fn transparent(width: u32, height: u32) -> Self {
        let len = (width as usize)
            .checked_mul(height as usize)
            .and_then(|px| px.checked_mul(4))
            .expect("bitmap dimensions overflow usize");
        Self {
            width,
            height,
            rgba: vec![0; len],
        }
    }

    /// Sets one RGBA8 pixel at `(x, y)` if in bounds.
    pub fn set_pixel(&mut self, x: u32, y: u32, rgba: [u8; 4]) {
        if x < self.width && y < self.height {
            let idx = ((y as usize) * (self.width as usize) + (x as usize)) * 4;
            self.rgba[idx..idx + 4].copy_from_slice(&rgba);
        }
    }

    /// Reads one RGBA8 pixel at `(x, y)` if in bounds.
    #[must_use]
    pub fn get_pixel(&self, x: u32, y: u32) -> Option<[u8; 4]> {
        if x < self.width && y < self.height {
            let idx = ((y as usize) * (self.width as usize) + (x as usize)) * 4;
            let mut out = [0u8; 4];
            out.copy_from_slice(&self.rgba[idx..idx + 4]);
            Some(out)
        } else {
            None
        }
    }
}

/// Emitted light properties attached to a [`ThingType`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LightInfo {
    pub intensity: u16,
    pub color: u16,
}

/// Pixel draw offset attached to a [`ThingType`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Displacement {
    pub x: u16,
    pub y: u16,
}

/// Decoded semantic properties of a `Tibia.dat` entry (schema-independent).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ThingFlags {
    pub ground_speed: Option<u16>,
    pub ground_border: bool,
    pub on_bottom: bool,
    pub on_top: bool,
    pub container: bool,
    pub stackable: bool,
    pub force_use: bool,
    pub multi_use: bool,
    /// Present starting in Tibia 7.80 (`.dat` flag `0x08`).
    pub has_charges: bool,
    pub writable_max_len: Option<u16>,
    pub writable_once_max_len: Option<u16>,
    pub fluid_container: bool,
    pub fluid: bool,
    pub not_walkable: bool,
    pub not_moveable: bool,
    pub block_projectile: bool,
    pub not_pathable: bool,
    pub pickupable: bool,
    pub hangable: bool,
    pub hook_south: bool,
    pub hook_east: bool,
    pub rotateable: bool,
    pub light: Option<LightInfo>,
    pub dont_hide: bool,
    pub floor_change: bool,
    pub offset: Option<Displacement>,
    pub elevation: Option<u16>,
    pub lying_corpse: bool,
    pub animate_always: bool,
    pub minimap_color: Option<u16>,
    pub lens_help: Option<u16>,
    pub full_ground: bool,
}

impl ThingFlags {
    #[must_use]
    pub fn is_ground(&self) -> bool {
        self.ground_speed.is_some()
    }

    #[must_use]
    pub fn is_writable(&self) -> bool {
        self.writable_max_len.is_some()
    }

    #[must_use]
    pub fn is_writable_once(&self) -> bool {
        self.writable_once_max_len.is_some()
    }
}

/// Sprite grid and animation layout for a [`ThingType`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpriteLayout {
    pub width: u8,
    pub height: u8,
    pub exact_size: u8,
    pub layers: u8,
    pub pattern_x: u8,
    pub pattern_y: u8,
    pub pattern_z: u8,
    pub animation_phases: u8,
    pub sprites: Vec<SpriteId>,
}

impl SpriteLayout {
    /// Expected number of sprite entries for these dimensions.
    #[must_use]
    pub fn expected_count(
        width: u8,
        height: u8,
        layers: u8,
        pattern_x: u8,
        pattern_y: u8,
        pattern_z: u8,
        animation_phases: u8,
    ) -> usize {
        (width as usize)
            * (height as usize)
            * (layers as usize)
            * (pattern_x as usize)
            * (pattern_y as usize)
            * (pattern_z as usize)
            * (animation_phases as usize)
    }

    /// Looks up a sprite ID using Tibia's native linearization order:
    /// `(((((anim * pz + z) * py + y) * px + x) * layers + layer) * height + h) * width + w`.
    #[must_use]
    #[allow(clippy::too_many_arguments)]
    pub fn sprite_at(
        &self,
        w: u8,
        h: u8,
        layer: u8,
        px: u8,
        py: u8,
        pz: u8,
        anim: u8,
    ) -> Option<SpriteId> {
        if w >= self.width
            || h >= self.height
            || layer >= self.layers
            || px >= self.pattern_x
            || py >= self.pattern_y
            || pz >= self.pattern_z
            || anim >= self.animation_phases
        {
            return None;
        }
        let mut idx = anim as usize;
        idx = idx * (self.pattern_z as usize) + (pz as usize);
        idx = idx * (self.pattern_y as usize) + (py as usize);
        idx = idx * (self.pattern_x as usize) + (px as usize);
        idx = idx * (self.layers as usize) + (layer as usize);
        idx = idx * (self.height as usize) + (h as usize);
        idx = idx * (self.width as usize) + (w as usize);
        self.sprites.get(idx).copied()
    }

    /// Selects the 0-based `(pattern_x, pattern_y)` for stackable/`CUMULATIVE` items
    /// (parity with `Tibia.exe` 7.72 `0x4d6800` `GetCumulativePattern`).
    #[must_use]
    pub fn cumulative_pattern_xy(&self, count: u8) -> (u8, u8) {
        let (px, py) = match count {
            0 | 1 => (0u8, 0u8),
            2 => (1, 0),
            3 => (2, 0),
            4 => (3, 0),
            5..=9 => (0, 1),
            10..=24 => (1, 1),
            25..=49 => (2, 1),
            _ => (3, 1),
        };
        let pw = self.pattern_x.max(1);
        let ph = self.pattern_y.max(1);
        (px % pw, py % ph)
    }

    /// Selects the 0-based `pattern_x` for stackable/`CUMULATIVE` items
    /// (parity with `Tibia.exe` 7.72 `0x4d6800` `GetCumulativePattern`).
    #[must_use]
    pub fn cumulative_pattern(&self, count: u8) -> u8 {
        self.cumulative_pattern_xy(count).0
    }

    /// Selects the 0-based `(pattern_x, pattern_y)` for liquid containers/pools
    /// (parity with `Tibia.exe` 7.72 `0x4d6b20` `GetLiquidPattern`).
    #[must_use]
    pub fn liquid_pattern_xy(&self, fluid: u8) -> (u8, u8) {
        let pw = self.pattern_x.max(1);
        let ph = self.pattern_y.max(1);
        ((fluid % 4) % pw, (fluid / 4) % ph)
    }

    /// Selects the 0-based `pattern_x` for liquid containers/pools
    /// (parity with `Tibia.exe` 7.72 `0x4d6b20` `GetLiquidPattern`).
    #[must_use]
    pub fn liquid_pattern(&self, fluid: u8) -> u8 {
        self.liquid_pattern_xy(fluid).0
    }

    /// Selects the 0-based `pattern_x` for hangable (`HANG` `0x11`) items
    /// (parity with `Tibia.exe` 7.72 `0x4d6df0` `GetHangPattern` and `0x4b7de0` precedence).
    #[must_use]
    pub fn hang_pattern(&self, hook_south: bool, hook_east: bool) -> u8 {
        if hook_south {
            u8::from(self.pattern_x > 1)
        } else if hook_east {
            if self.pattern_x > 2 { 2 } else { 0 }
        } else {
            0
        }
    }
}

/// Complete metadata definition for an item, outfit, effect, or missile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThingType {
    pub category: ThingCategory,
    pub id: ThingId,
    pub flags: ThingFlags,
    pub layout: SpriteLayout,
}

impl ThingType {
    /// Delegates to [`SpriteLayout::cumulative_pattern`].
    #[must_use]
    pub fn cumulative_pattern(&self, count: u8) -> u8 {
        self.layout.cumulative_pattern(count)
    }

    /// Delegates to [`SpriteLayout::liquid_pattern`].
    #[must_use]
    pub fn liquid_pattern(&self, fluid: u8) -> u8 {
        self.layout.liquid_pattern(fluid)
    }

    /// Delegates to [`SpriteLayout::hang_pattern`].
    #[must_use]
    pub fn hang_pattern(&self, hook_south: bool, hook_east: bool) -> u8 {
        self.layout.hang_pattern(hook_south, hook_east)
    }
}
