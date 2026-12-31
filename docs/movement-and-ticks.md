# Movement and Ticks

This document covers timing constants, walk interpolation, pathfinding, and keepalive behavior implemented in `crates/tibia-world` and `crates/tibia-client`.

Status markers: **verified**, **inferred**, **unknown**.

## Beat Quantum

- `GAME_BEAT_MS = 50` ms (`crates/tibia-world/src/creature.rs`). All client-side walk interpolation timers and cooldowns advance in discrete milliseconds relative to this 50 ms quantum. **verified**
- Server-side tick rates on external OT servers may vary depending on server implementation. **unknown**

## Creature Walk Interpolation

Implemented in `Creature::start_walk` (`crates/tibia-world/src/creature.rs`):
- Computes pixel offset from the destination tile back to the source tile and decays it linearly to `0` over `walk_duration_ms`. **verified**
- Diagonal steps apply a `3x` raw duration step cooldown (`walk_cooldown_ms`). **verified**
- Floor changes (`dz != 0`) and multi-tile jumps snap cleanly to the target tile without sliding (`Creature::cancel_walk`). **verified**
- Exact step-duration rounding parity across all speed/ground-speed combinations against live 7.72 servers is **inferred**.

## A* Pathfinding (`AutoWalk`)

Implemented in `find_path` (`crates/tibia-world/src/pathfinding.rs`):
- **Search window:** `[-111..=111]` (`PATHFIND_GRID_BOUND = 111`, `223x223` tiles around start). **verified**
- **Max emitted steps:** `10` steps per `AutoWalk (0x64)` packet (`PATHFIND_MAX_STEPS_OUT = 10`). **verified**
- **Cost model:** `1:3` orthogonal-to-diagonal multiplier. Blocked tiles (`AUTOMAP_BLOCKED_COST = 0xFF`) and tiles occupied by creatures are impassable; tiles without ground speed fall back to `AUTOMAP_UNEXPLORED_COST = 0xFA`. **verified**
- **Direction codes:** `1 = E, 2 = NE, 3 = N, 4 = NW, 5 = W, 6 = SW, 7 = S, 8 = SE`. **verified**

## Keepalive

- `crates/tibia-client/src/net.rs` responds to server `Ping (0x1E)` frames and uses non-blocking TCP I/O with partial-frame buffering. **verified**
- Exact timeout/disconnect thresholds on third-party 7.72 servers are **unknown**.
