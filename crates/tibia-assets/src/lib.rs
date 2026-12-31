#![forbid(unsafe_code)]

//! Asset parsers and forward-compatible asset provider abstractions for
//! classic 7.72 format assets (`Tibia.dat`, `Tibia.spr`, `Tibia.pic`).
//!
//! Above the raw binary parsers, callers interact with [`AssetProvider`],
//! [`SpriteId`] (`u32`), and variable-resolution [`SpriteBitmap`] values so
//! classic 32x32 packs can later be layered with modern or custom HD assets
//! without changing world or rendering code.

pub mod dat;
pub mod error;
pub mod hd_pack;
pub mod palette;
pub mod pic;
pub mod provider;
pub mod spr;
pub mod types;

pub use dat::{DatFile, DatSchema};
pub use error::AssetError;
pub use hd_pack::{HdPackManifest, load_hd_overlay, load_png_bitmap};
pub use palette::{outfit_color_rgb, palette_216_rgb, recolor_channel};
pub use pic::{PicFile, PicImageMeta};
pub use provider::{
    AssetProvider, ClassicAssetPack, DEFAULT_SPRITE_CACHE_BYTES, OverlayAssetProvider,
    SpriteCacheStats,
};
pub use spr::{SprFile, SprFormat};
pub use types::{
    Displacement, LightInfo, SpriteBitmap, SpriteId, SpriteLayout, ThingCategory, ThingFlags,
    ThingId, ThingType,
};
