# ot772-client-rs

Rust client workspace implementing compatibility with OpenTibia 7.72 servers.

## Current Status

- `tibia-client` includes intentional visual modifications compared to the original 7.72 client (visual filters, `hd-enhanced` soft lighting/shadows, and extended viewport mode); it is not a strict 1:1 visual replica.
- `docs/`, `crates/tibia-assets`, `crates/tibia-protocol`, `crates/tibia-world`, and `server/server.mjs` have no windowing or GPU dependencies and can be used as an executable reference for implementing or adapting OpenTibia 7.72 clients in other languages.

### What Works
- Four-crate Cargo workspace (`crates/tibia-assets`, `crates/tibia-protocol`, `crates/tibia-world`, `crates/tibia-client`) with `unsafe_code = "forbid"`.
- Binary asset parsers for `.dat`, `.spr`, and `.pic` with bounds checks against truncated/oversized inputs, plus optional HD PNG overlay packs (`pack.toml` / `pack.cfg`).
- TCP framing (`u16` LE length, no Adler-32), RSA-1024 login handshake (default OpenTibia key or custom `--rsa-key`), and 32-round LE XTEA encryption.
- Login (`0x01`) and Game (`0x0A`) codecs covering movement, containers, inventory, trade, chat/channels, outfits, VIP, light, effects, and text dialogs.
- Built-in local `DemoServer772` (`--demo`) and standalone zero-dependency Node.js test server (`server/server.mjs`).
- Sparse `16x16` chunked map cache, `%03d%03d%02d.map` automap store (10-block LRU), A* pathfinding (`AutoWalk 0x64`), 133-color outfit palette, and 216-color light grid.
- Rendering/presentation backends: `wgpu` Vulkan (`--renderer vulkan`), `softbuffer` CPU fallback (`--renderer cpu`), headless PNG capture (`--headless-render`), and HTTP + WebSocket browser bridge (`--web-port`).
- Automated test suite: `70 passed, 0 failed, 3 ignored` (`cargo test --workspace`).

### What Is Missing / Known Limitations
- Not exhaustively tested live against third-party OT 7.72 servers (`OTHire`, `TFS-1.5-Downgrades`, `go-tibia772`); edge-case packet sequences remain unverified.
- Update-download opcodes (`0x1E`–`0x20`) and server-side rule-violation workflows are only partially wired. The rule-violation dialog uses numeric IDs only (no copied text tables).
- Interactive GUI/Vulkan windowing was not tested in a live display session during this audit.
- `3` tests are marked `#[ignore]` because they require user-supplied `.dat`/`.spr`/`.pic` files.
- `cargo fmt --check` currently reports pre-existing formatting differences.
- No game assets, binaries, or screenshots are distributed.

## Build and Test

```bash
cargo check --workspace --all-targets
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build --release --workspace
```

## Running

You must supply your own 7.72 asset files (`Tibia.dat`, `Tibia.spr`, `Tibia.pic`) via `--assets <dir>` or the `OT772_ASSETS_DIR` environment variable (default: `./assets`). Missing or invalid assets return an explicit error without panicking.

### Built-in Demo Server

```bash
target/release/tibia-client --demo --assets /path/to/assets
target/release/tibia-client --demo --login-ui --assets /path/to/assets
target/release/tibia-client --demo --renderer cpu --assets /path/to/assets
target/release/tibia-client --demo --web-port 18080 --renderer vulkan --assets /path/to/assets
```

### Standalone Node.js Test Server (`server/server.mjs`)

Requires Node.js with zero npm dependencies. Pre-configured test accounts are `1` and `111111` (password `teste`).

```bash
# Terminal 1
node server/server.mjs

# Terminal 2
target/release/tibia-client --login-ui \
  --host 127.0.0.1 --login-port 7171 \
  --account 1 --password teste \
  --assets /path/to/assets
```

### External OT 7.72 Server

```bash
target/release/tibia-client \
  --host 127.0.0.1 --login-port 7171 \
  --account 111111 --password yourpassword \
  --character "Character Name" \
  --login-mode outer \
  --assets /path/to/assets
```

Use `--login-mode inner` if the server expects the client version inside the RSA block, and `--rsa-key <decimal>` to override the default OpenTibia RSA-1024 modulus.

## Documentation Index

- [Architecture](docs/architecture.md)
- [Network Protocol (7.72)](docs/network-protocol.md)
- [File Formats](docs/file-formats.md)
- [Map and Rendering](docs/map-and-rendering.md)
- [Movement and Ticks](docs/movement-and-ticks.md)

## Origin of Technical Knowledge

This project was **not** developed through a formal clean-room process.

- **Original infrastructure:** error handling, HD PNG overlay loader, LRU caching, `wgpu`/Vulkan presenter, `softbuffer` fallback, HTTP/WebSocket bridge, configuration persistence (`client.cfg`), and the standalone Node.js test server (`server/server.mjs`) were written from scratch.
- **Interoperability implementations:** asset parsers (`.dat`, `.spr`, `.pic`), wire protocol codecs (`0x01`, `0x0A`, RSA/XTEA), palettes, world/automap/pathfinding rules, and `.pic` skin atlas coordinates were implemented using reverse engineering of the 7.72 client together with publicly documented OpenTibia ecosystem specifications (`OTClient`, `ObjectBuilder`, `OTHire`, `TFS`).
- **Excluded materials:** no proprietary binaries, game assets, decompiled dumps, reverse-engineering project files, or copied text tables are distributed in this repository.

## License

MIT — see [LICENSE](LICENSE). The MIT license applies only to original code and documentation that the author has the right to license. Third-party Rust dependencies remain under their own permissive licenses (see `Cargo.toml` and `Cargo.lock`).

## Disclaimer

Independent project, not affiliated with or endorsed by CipSoft GmbH. Tibia is a trademark of CipSoft GmbH. No game assets are distributed.
