# Network Protocol (7.72)

This document describes the wire format and opcodes implemented in `crates/tibia-protocol`.

Status markers:
- **verified**: implemented and exercised in unit tests or the local test server.
- **inferred**: modeled after OpenTibia ecosystem conventions; not exhaustively tested against live third-party servers.
- **unknown**: not implemented or not verified on the wire.

## Transport and Framing

- **Transport:** TCP. Default ports in test tools are `7171` (Login) and `7172` (Game). **verified**
- **Endianness:** Little-endian for all multi-byte integers, except the 128-byte RSA block which is big-endian. **verified**
- **Frame layout:** `[u16 length][payload bytes]`. Protocol 7.72 does **not** include the Adler-32 checksum introduced in later client versions. **verified**
- **Strings:** `[u16 byte_len][bytes]` without NUL terminator. **verified**

## Cryptography

- **RSA-1024 (login handshake only):** Raw 128-byte modular exponentiation `m^e mod n` with `e = 65537`. The first plaintext byte must be `0x00` (ensuring `m < n`), followed by the 4 `u32` LE XTEA key words and credentials. **verified**
- **XTEA (post-handshake packets):** 32-round Feistel cipher on 64-bit blocks (little-endian `u32` pairs), zero-padded to an 8-byte boundary. Encrypted frames carry `[u16 outer_len][ciphertext]` where the decrypted payload begins with `[u16 inner_len][message bytes]`. **verified**
- **Plaintext profile (`7.60`):** `ProtocolProfile` supports unencrypted framing for pre-7.70 compatibility. **inferred**
- **Login version placement (`OuterVersion` vs `InnerRsaVersion`):** Both modes are supported because different 7.70/7.72 server implementations place the client version either outside or inside the RSA block. **verified**

## Login and Game Handshake

```mermaid
sequenceDiagram
    participant C as Client
    participant L as Login Server (0x01)
    participant G as Game Server (0x0A)
    C->>L: 0x01 + OS + Version + RSA(0x00 + XTEA key + Account u32 + Password)
    L-->>C: XTEA(0x14 MOTD + 0x64 Character List [or 0x0A Error])
    C->>G: 0x0A + OS + Version + RSA(0x00 + XTEA key + Account u32 + Char + Password)
    G-->>C: XTEA(0x0A SelfAppear + 0x64 FullMap + Stats + Skills + Inventory + Light)
    loop Active Session
        C->>G: XTEA(ClientMessage)
        G-->>C: XTEA(ServerMessage / 0x1E Ping)
    end
```

## Implemented Login Server Opcodes (`0x01`)

| Opcode | Name | Status |
|---|---|---|
| `0x0A` | Login Error | verified |
| `0x14` | Message of the Day (MOTD) | verified |
| `0x1E` | Update Patch | inferred |
| `0x1F` | Update Full File | inferred |
| `0x20` | Update Chunk | inferred |
| `0x28` | Update Needed | inferred |
| `0x64` | Character List | verified |

## Implemented Game Opcodes (`0x0A`)

### Server to Client (`decode_server_packet`)

| Opcode(s) | Message | Status |
|---|---|---|
| `0x0A`, `0x0B` | Self appear / GM actions | verified |
| `0x14`, `0x15`, `0x16` | Login error, login info, login wait | verified |
| `0x1E` | Ping | verified |
| `0x64`–`0x68` | Full map description and directional map slices (N/E/S/W) | verified |
| `0x69`–`0x6D` | Tile update, add/transform/remove/move thing | verified |
| `0x6E`–`0x72` | Container open/close/add/update/remove | verified |
| `0x78`–`0x79` | Inventory set/clear slot | verified |
| `0x7D`–`0x7F` | Trade own/counter offer, trade close | verified |
| `0x82`–`0x86` | World light, magic effect, animated text, distance shoot, creature square | verified |
| `0x8C`–`0x91` | Creature health, light, outfit, speed, skull, party | verified |
| `0x96`–`0x97` | Edit text / edit list dialogs | inferred |
| `0xA0`–`0xA3` | Player stats, skills, icons, cancel attack | verified |
| `0xAA`–`0xB5` | Talk, channels, private channel, rule-violation events, text message, cancel walk | verified (rule-violation UI removed in Phase 4) |
| `0xBE`–`0xBF` | Floor change up/down | verified |
| `0xC8` | Outfit dialog | verified |
| `0xD2`–`0xD4` | VIP add and online/offline status | verified |

### Client to Server (`ClientMessage::encode`)

| Opcode | Message | Status |
|---|---|---|
| `0x14` | Logout | verified |
| `0x1E` | Ping | verified |
| `0x64` | AutoWalk (steps vector) | verified |
| `0x65`–`0x68` | Walk N/E/S/W (via `Walk(Direction)`) | verified |
| `0x69` | StopWalk | verified |
| `0x6A`–`0x6D` | Turn N/E/S/W (via `Turn(Direction)`) | verified |
| `0x78` | MoveItem | verified |
| `0x7D`–`0x80` | Trade request/inspect/accept/reject | verified |
| `0x82`–`0x85` | UseItem, UseItemWith, UseOnCreature, RotateItem | verified |
| `0x87`–`0x8A` | CloseContainer, UpContainer, EditTextResponse, EditListResponse | verified |
| `0x8C` | LookAt | verified |
| `0x96`–`0x9A` | Talk, RequestChannels, OpenChannel, CloseChannel, OpenPrivateChannel | verified |
| `0x9B`–`0x9D` | Rule violation process/close/cancel | inferred (untested on live server) |
| `0xAA`–`0xAC` | CreatePrivateChannel, ChannelInvite, ChannelExclude | inferred |

## Unknown / Unverified Areas

- Exact parity of every edge-case packet sequence against real third-party 7.72 servers (`OTHire`, `TFS-1.5-Downgrades`, `go-tibia772`) is **unknown** until tested live against each server.
- Full behavior of update-download opcodes (`0x1E`–`0x20`) and rule-violation workflows (`0xAE`–`0xB1`, `0x9B`–`0x9D`) is **unknown**.
