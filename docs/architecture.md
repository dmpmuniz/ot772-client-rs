# Architecture

## Overview

`ot772-client-rs` is structured as a four-crate Cargo workspace under `crates/`, plus an optional standalone Node.js test server under `server/server.mjs`. The multi-crate layout separates binary asset parsing, wire protocol codecs, deterministic world state, and windowing/rendering so the lower layers have no GPU or windowing dependencies.

All four crates enforce `unsafe_code = "forbid"` in `Cargo.toml`.

## Workspace Layout

| Path | Responsibility | Status |
|---|---|---|
| `crates/tibia-assets` | Parsers for `.dat`, `.spr`, `.pic`, 133-color outfit palette, 216-color RGB cube, `AssetProvider` trait, LRU sprite cache, optional PNG overlay packs, and `dump_asset` CLI | verified |
| `crates/tibia-protocol` | TCP framing (2-byte LE length), RSA-1024 + XTEA crypto, `ProtocolProfile` (`7.60`, `7.72`, `7.92`), Login (`0x01`) and Game (`0x0A`) codecs, and built-in `DemoServer772` | verified |
| `crates/tibia-world` | `ChunkedMapCache` (16x16 chunks), `AutomapStore` (`%03d%03d%02d.map`), `CreatureCache`, `PlayerState`, `LightGrid`, `EffectsState`, A* pathfinding, script/config parsers | verified |
| `crates/tibia-client` | `winit` event loop, `wgpu` Vulkan renderer, `softbuffer` CPU fallback, headless PNG capture, HTTP/WebSocket browser bridge (`web.rs`), TCP client (`net.rs`), UI skinning and overlays | verified |
| `server/server.mjs` | Zero-dependency Node.js test server implementing Login (`0x01`) and Game (`0x0A`) with RSA-1024 + XTEA | verified |

## Data Flow

```mermaid
flowchart LR
    Assets["User-supplied assets (.dat/.spr/.pic)"] --> Provider["tibia-assets (AssetProvider)"]
    Net["OT 7.72 Server / DemoServer"] --> Proto["tibia-protocol (Framing, RSA, XTEA, Codecs)"]
    Proto --> World["tibia-world (Map, Creatures, Light, Automap)"]
    Provider --> World
    Provider --> Client["tibia-client (Renderer, UI, Input)"]
    World --> Client
    Client -->|ClientMessage| Proto
```

## Provenance Note

This implementation targets protocol and asset-format interoperability with OpenTibia 7.72 servers. It was **not** developed through a formal clean-room process. Protocol behavior, binary layouts, palettes, and UI atlas coordinates were implemented using a combination of reverse engineering of the 7.72 client and publicly documented OpenTibia ecosystem specifications (`OTClient`, `ObjectBuilder`, `OTHire`, `TFS`).

No proprietary game assets, binaries, decompiled source dumps, or reverse-engineering project files are distributed in this repository.

## Known Pending Cleanup (Phase 4)

- `crates/tibia-world/src/status.rs` and `crates/tibia-client/src/help.rs` were excluded from this copy; their remaining references in `lib.rs`, `main.rs`, `renderer.rs`, and `window.rs` will be removed in Phase 4.
- Official CipSoft RSA modulus and login host constants in `crates/tibia-protocol/src/crypto/rsa.rs` remain to be removed in Phase 4 (keeping only OpenTibia default / CLI-configurable RSA keys).
