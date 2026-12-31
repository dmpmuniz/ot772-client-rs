#![forbid(unsafe_code)]

//! Deterministic world state backed by a sparse [`ChunkedMapCache`] so vanilla
//! 7.72 `18x14` live windows coexist with Fog-of-War exploration and future
//! extended live server ranges.

pub mod automap;
pub mod creature;
pub mod effects;
pub mod light;
pub mod map;
pub mod pathfinding;
pub mod player;
pub mod preferences;
pub mod script;
pub mod state;

pub use automap::{
    AUTOMAP_CHUNK_SIZE, AUTOMAP_MARK_TEXT_CAP, AutomapMark, AutomapStore, MAX_CACHED_BLOCKS,
};
pub use creature::{Creature, CreatureCache};
pub use effects::{
    ActiveAnimatedText, ActiveMagicEffect, ActiveMissile, EffectsState, MAX_ANIMATED_TEXTS,
    SpeechBubble,
};
pub use light::{AmbientLight, LightGrid, LightSource, color_216_to_rgb};
pub use map::{CHUNK_SIZE, Chunk, ChunkCoord, ChunkedMapCache, Tile, TileThing};
pub use pathfinding::{PATHFIND_GRID_BOUND, PATHFIND_MAX_STEPS_OUT, find_path};
pub use player::{ChatChannel, ChatEntry, ContainerState, PlayerState, VipEntry};
pub use preferences::{
    BuddyPref, ContentWindowPref, HOTKEY_COUNT, HOTKEY_MAX_LEN, HotkeyEntry, TibiaCfg,
};
pub use script::{ScriptError, ScriptReader, ScriptTokenKind, ScriptWriter};
pub use state::{
    DatItemMetaLookup, LoginWaitState, OutfitDialogState, RuleViolationEntry, TextDialogState,
    TradeState, WorldState, apply_hang_orientation,
};
