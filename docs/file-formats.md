# File Formats

This document summarizes the file formats parsed or written by `crates/tibia-assets` and `crates/tibia-world`. No game asset files are distributed in this repository; users must supply their own via CLI configuration.

Status markers: **verified** (implemented and checked by unit tests), **inferred** (based on OpenTibia conventions or partial checks), **unknown** (not implemented or not verified).

## `.dat` (Object Metadata)

- **Byte order:** Little-endian. **verified**
- **Header (12 bytes):** `signature: u32`, `max_item_id: u16`, `max_outfit_id: u16`, `max_effect_id: u16`, `max_missile_id: u16`. **verified**
- **Record order:** contiguous lists for Items (`100..=max_item_id`), Outfits (`1..=max_outfit_id`), Effects (`1..=max_effect_id`), and Missiles (`1..=max_missile_id`). **verified**
- **Flags:** `u8` attribute codes terminated by `0xFF`. Two schemas are supported in `DatSchema`:
  - `Classic755To772`: flags `0x00..=0x1E` (no `HasCharges`). **verified**
  - `Classic780To854`: inserts `HasCharges` at `0x08` and shifts subsequent flags by `+1`. **verified**
- **Geometry:** `width`, `height`, optional `exact_size` (when `width > 1 || height > 1`; defaults to `32`), `layers`, `pattern_x`, `pattern_y`, `pattern_z`, `animation_phases`, followed by `sprite_ids: [u16; product]`. **verified**
- **EOF check:** parser validates exact consumption of the input buffer. **verified**

## `.spr` (Sprite Archive)

- **Byte order:** Little-endian. **verified**
- **Formats (`SprFormat`):**
  - `ClassicU16`: `u32 signature`, `u16 sprite_count`, `[u32; sprite_count]` offset table (offset `0` means empty/transparent 32x32 sprite). **verified**
  - `ExtendedU32`: `u32 signature`, `u32 sprite_count`, `[u32; sprite_count]` offset table. **inferred**
- **Pixel decoding:** each non-empty sprite is decoded on demand from `[u16 transparent_run, u16 colored_run, RGB...]` RLE pairs into a `32x32` RGBA8 bitmap (`CLASSIC_SPRITE_PIXELS = 1024`). Checked arithmetic prevents buffer overflows on malformed data. **verified**

## `.pic` (UI Image Archive)

- Contains 8 embedded UI/font images indexed `0..=7`, each stored with metadata and `32x32` RLE-compressed blocks decoded to RGBA8. **verified**
- Used by `tibia-client/src/skin.rs` for UI chrome (`pic[3]`) and the 4 bitmap fonts (`pic[2]`, `pic[4]`, `pic[5]`, `pic[7]`). **verified**

## Optional HD Overlay Pack (`pack.toml` / `pack.cfg`)

- Custom user directory loaded by `crates/tibia-assets/src/hd_pack.rs` (`load_hd_overlay`).
- Replaces individual sprites via `sprites/<id>.png` and UI images via `pic/<index>.png`, with automatic fallback to the classic `AssetProvider` for missing entries. **verified**
- Full schema validation for optional manifest fields beyond what `hd_pack.rs` reads is **unknown**.

## Automap Files (`%03d%03d%02d.map`)

- Stored and managed by `AutomapStore` (`crates/tibia-world/src/automap.rs`). **verified**
- Each file represents one `256x256` floor block (`AUTOMAP_CHUNK_SIZE = 256`):
  - `colors`: `65,536` bytes column-major (`(x & 0xFF) * 256 + (y & 0xFF)`), 216-color palette indices.
  - `costs`: `65,536` bytes column-major ground speed/pathing cost (`0xFA` = unexplored sentinel, `0xFF` = blocked).
- In-memory LRU cache capacity is `10` blocks (`MAX_CACHED_BLOCKS = 10`). **verified**
- Automap marks use a fixed `100`-byte UTF-8 description cap (`AUTOMAP_MARK_TEXT_CAP = 100`) and treat `(0, 0)` as deleted tombstones. **verified**

## Configuration (`Tibia.cfg` and `client.cfg`)

- `crates/tibia-world/src/preferences.rs` implements a parser/serializer for the classic `Tibia.cfg` key/value format (including 36 hotkey slots, window settings, buddy prefs, and ignore/white lists) via `crates/tibia-world/src/script.rs`. **verified**
- `crates/tibia-client/src/config.rs` uses a separate `client.cfg` format for hotkeys and ignored players in the interactive client. **verified**
- Exact parity of every rare `Tibia.cfg` edge case against the original 7.72 client is **unknown**.
