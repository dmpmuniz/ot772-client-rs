# Map and Rendering

This document describes world map storage and rendering pipelines implemented across `crates/tibia-world` and `crates/tibia-client`.

Status markers: **verified**, **inferred**, **unknown**.

## Map Storage (`crates/tibia-world/src/map.rs`)

- **Sparse chunked cache:** `ChunkedMapCache` stores tiles in `16x16` chunks (`CHUNK_SIZE = 16`) keyed by `(chunk_x, chunk_y, z)`. **verified**
- **Tile contents:** each `Tile` holds a list of `TileThing` entries (`Item` or `Creature`) ordered according to classic stack priority rules (ground, borders, on-bottom, common items/creatures, on-top). **verified**
- **Visible window:** classic server viewport is `18x14` tiles (displayed as `15x11` playable viewport plus border margin). **verified**
- **Extended viewport mode:** an optional client-side visual mode expands the displayed viewport (`21x13` with fog-of-war) without altering the network protocol. **verified**

## Multi-Floor Rendering

- Surface floors (`z <= 7`) and underground floors (`z >= 8`) follow separate visibility rules (`visible_floors` in `tibia-protocol` and floor culling in `renderer.rs`). **verified**
- Adjacent higher/lower floors apply `4/5` brightness attenuation during composition in `renderer.rs`. **verified**
- Edge cases for complex roof/window overhangs on custom OT maps are **inferred**.

## Color Palettes and Outfit Recoloring

- **133-color outfit palette (`crates/tibia-assets/src/palette.rs`):** 7 rows x 19 columns HSI-to-RGB conversion using IEEE 754 `f64` arithmetic and truncation toward zero (`as u8`). Out-of-range indices (`>= 133`) clamp to `0` (`#FFFFFF`). **verified**
- **Mask recoloring (`crates/tibia-client/src/palette.rs`):** applies outfit head/body/legs/feet tint colors to `layer 1` masks (yellow, red, green, blue) using `(tint * base_lum) >> 8`. **verified**
- **216-color RGB cube:** 6x6x6 palette used for light colors and automap rendering (`palette_216_rgb`). **verified**

## Lighting

- `LightGrid` (`crates/tibia-world/src/light.rs`) maintains ambient light and dynamic point light sources from tiles, items, and creatures using the 216-color cube. **verified**
- Classic rendering uses tile-level light blending; the optional `hd-enhanced` visual mode adds soft bilinear lighting and directional shadows purely on the client side. **verified**

## UI Skin Atlas and Fonts

- `crates/tibia-client/src/skin.rs` maps pixel rectangles inside `Tibia.pic[3]` and configures 4 proportional bitmap fonts from `Tibia.pic` images `2`, `4`, `5`, and `7`. **verified**
- Backends supported in `tibia-client`:
  - `wgpu` 24 (`Backends::VULKAN`) in `vulkan.rs`. **verified**
  - `softbuffer` CPU framebuffer fallback. **verified**
  - Headless PNG export for test scenes (`--headless-render`). **verified**
  - Browser streaming bridge via HTTP + RFC 6455 WebSocket (`web.rs`). **verified**
- GPU driver compatibility across all Linux/Windows/macOS hardware configurations is **unknown**.
