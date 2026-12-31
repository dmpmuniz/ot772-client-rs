#!/usr/bin/env node
/**
 * Standalone Tibia 7.72 Login (0x01) + Game (0x0A) Test Server
 * Zero external npm dependencies — pure Node.js built-ins (node:net, node:crypto).
 *
 * Environment variables:
 *   HOST        Bind address (default: 0.0.0.0)
 *   PUBLIC_IP   IPv4 address advertised in 0x64 CharacterList (default: 127.0.0.1)
 *   LOGIN_PORT  Login server port (default: 7171)
 *   GAME_PORT   Game server port (default: 7172)
 *
 * Note on Tibia 7.72 protocol:
 *   Account number is an unsigned 32-bit integer (u32), not a string.
 *   Pre-configured accounts: 1 and 111111 | Password: teste
 *   Characters: "Knight Teste" and "Mage Teste"
 */

import net from "node:net";
import crypto from "node:crypto";

// -----------------------------------------------------------------------------
// Configuration
// -----------------------------------------------------------------------------

const HOST = process.env.HOST || "0.0.0.0";
const PUBLIC_IP = process.env.PUBLIC_IP || "127.0.0.1";
const LOGIN_PORT = parsePort(process.env.LOGIN_PORT, 7171, "LOGIN_PORT");
const GAME_PORT = parsePort(process.env.GAME_PORT, 7172, "GAME_PORT");
const PUBLIC_IP_BYTES = parseIpv4(PUBLIC_IP);

function parsePort(raw, fallback, name) {
  if (raw === undefined || raw === "") return fallback;
  const n = Number(raw);
  if (!Number.isInteger(n) || n < 1 || n > 65535) {
    throw new Error(`Invalid ${name}: ${raw}`);
  }
  return n;
}

function parseIpv4(ip) {
  const parts = ip.split(".");
  if (parts.length !== 4) {
    throw new Error(`Invalid PUBLIC_IP (expected IPv4): ${ip}`);
  }
  const bytes = parts.map((p) => {
    if (!/^\d+$/.test(p)) throw new Error(`Invalid PUBLIC_IP octet: ${p}`);
    const v = Number(p);
    if (v < 0 || v > 255) throw new Error(`Invalid PUBLIC_IP octet: ${p}`);
    return v;
  });
  return Buffer.from(bytes);
}

// -----------------------------------------------------------------------------
// Test Accounts & Characters
// -----------------------------------------------------------------------------

const VALID_ACCOUNTS = new Set([1, 111111]);
const TEST_PASSWORD = "teste";

const CHARACTER_TEMPLATES = new Map([
  [
    "Knight Teste",
    {
      name: "Knight Teste",
      world: "Testonia",
      outfit: { lookType: 131, head: 78, body: 94, legs: 114, feet: 115 },
      stats: {
        hp: 460,
        hpMax: 500,
        cap: 620,
        exp: 1_450_000,
        level: 42,
        levelPct: 65,
        mana: 185,
        manaMax: 240,
        ml: 5,
        mlPct: 40,
        soul: 100,
      },
      skills: [
        [18, 22], // Fist
        [35, 10], // Club
        [74, 81], // Sword
        [20, 5],  // Axe
        [15, 0],  // Distance
        [72, 44], // Shielding
        [31, 60], // Fishing
      ],
      speed: 340,
    },
  ],
  [
    "Mage Teste",
    {
      name: "Mage Teste",
      world: "Testonia",
      outfit: { lookType: 130, head: 95, body: 86, legs: 79, feet: 114 },
      stats: {
        hp: 280,
        hpMax: 320,
        cap: 410,
        exp: 1_450_000,
        level: 42,
        levelPct: 65,
        mana: 910,
        manaMax: 1050,
        ml: 46,
        mlPct: 28,
        soul: 100,
      },
      skills: [
        [12, 5],  // Fist
        [18, 12], // Club
        [19, 30], // Sword
        [10, 0],  // Axe
        [14, 0],  // Distance
        [27, 50], // Shielding
        [35, 15], // Fishing
      ],
      speed: 350,
    },
  ],
]);

// -----------------------------------------------------------------------------
// RSA-1024 (OTServ default key, raw big-endian modExp over 128 bytes)
// -----------------------------------------------------------------------------

const RSA_BLOCK_SIZE = 128;
const OTSERV_RSA_E = 65537n;
const OTSERV_RSA_P =
  14299623962416399520070177382898895550795403345466153217470516082934737582776038882967213386204600674145392845853859217990626450972452084065728686565928113n;
const OTSERV_RSA_Q =
  7630979195970404721891201847792002125535401292779123937207447574596692788513647179235335529307251350570728407373705564708871762033017096809910315212884101n;

const RSA_N = OTSERV_RSA_P * OTSERV_RSA_Q;
const RSA_PHI = (OTSERV_RSA_P - 1n) * (OTSERV_RSA_Q - 1n);
const RSA_D = modInverse(OTSERV_RSA_E, RSA_PHI);

function modPow(base, exp, mod) {
  let result = 1n;
  let b = ((base % mod) + mod) % mod;
  let e = exp;
  while (e > 0n) {
    if ((e & 1n) === 1n) result = (result * b) % mod;
    e >>= 1n;
    b = (b * b) % mod;
  }
  return result;
}

function modInverse(a, m) {
  let [oldR, r] = [a, m];
  let [oldS, s] = [1n, 0n];
  while (r !== 0n) {
    const q = oldR / r;
    [oldR, r] = [r, oldR - q * r];
    [oldS, s] = [s, oldS - q * s];
  }
  if (oldR !== 1n) throw new Error("RSA exponent is not invertible mod phi");
  return oldS < 0n ? oldS + m : oldS;
}

function rsaDecryptBlock128(buf) {
  if (buf.length !== RSA_BLOCK_SIZE) {
    throw new Error(`Expected ${RSA_BLOCK_SIZE}-byte RSA block, got ${buf.length}`);
  }
  const c = BigInt("0x" + buf.toString("hex"));
  const m = modPow(c, RSA_D, RSA_N);
  const hex = m.toString(16).padStart(RSA_BLOCK_SIZE * 2, "0");
  return Buffer.from(hex, "hex");
}

// -----------------------------------------------------------------------------
// XTEA (32 cycles, little-endian u32 words, Tibia 7.72)
// -----------------------------------------------------------------------------

const XTEA_DELTA = 0x9e3779b9 >>> 0;
const XTEA_INIT_DEC_SUM = 0xc6ef3720 >>> 0;

function readXteaKeyWords(keyBytes) {
  if (keyBytes.length !== 16) {
    throw new Error(`Invalid XTEA key length: ${keyBytes.length}`);
  }
  return [
    keyBytes.readUInt32LE(0),
    keyBytes.readUInt32LE(4),
    keyBytes.readUInt32LE(8),
    keyBytes.readUInt32LE(12),
  ];
}

function xteaWrapPacket(keyWords, payload) {
  const unpaddedLen = 2 + payload.length;
  const rem = unpaddedLen % 8;
  const padLen = rem === 0 ? 0 : 8 - rem;
  const out = Buffer.allocUnsafe(unpaddedLen + padLen);
  out.writeUInt16LE(payload.length, 0);
  payload.copy(out, 2);
  if (padLen > 0) {
    crypto.randomBytes(padLen).copy(out, unpaddedLen);
  }

  for (let off = 0; off < out.length; off += 8) {
    let v0 = out.readUInt32LE(off);
    let v1 = out.readUInt32LE(off + 4);
    let sum = 0;
    for (let i = 0; i < 32; i++) {
      const t0 = ((((v1 << 4) ^ (v1 >>> 5)) + v1) >>> 0);
      const k0 = ((sum + keyWords[sum & 3]) >>> 0);
      v0 = (v0 + (t0 ^ k0)) >>> 0;
      sum = (sum + XTEA_DELTA) >>> 0;
      const t1 = ((((v0 << 4) ^ (v0 >>> 5)) + v0) >>> 0);
      const k1 = ((sum + keyWords[(sum >>> 11) & 3]) >>> 0);
      v1 = (v1 + (t1 ^ k1)) >>> 0;
    }
    out.writeUInt32LE(v0, off);
    out.writeUInt32LE(v1, off + 4);
  }
  return out;
}

function xteaUnwrapPacket(keyWords, enc) {
  if (enc.length === 0 || enc.length % 8 !== 0) {
    throw new Error(`Invalid XTEA ciphertext length: ${enc.length}`);
  }
  const dec = Buffer.from(enc);
  for (let off = 0; off < dec.length; off += 8) {
    let v0 = dec.readUInt32LE(off);
    let v1 = dec.readUInt32LE(off + 4);
    let sum = XTEA_INIT_DEC_SUM;
    for (let i = 0; i < 32; i++) {
      const t1 = ((((v0 << 4) ^ (v0 >>> 5)) + v0) >>> 0);
      const k1 = ((sum + keyWords[(sum >>> 11) & 3]) >>> 0);
      v1 = (v1 - (t1 ^ k1)) >>> 0;
      sum = (sum - XTEA_DELTA) >>> 0;
      const t0 = ((((v1 << 4) ^ (v1 >>> 5)) + v1) >>> 0);
      const k0 = ((sum + keyWords[sum & 3]) >>> 0);
      v0 = (v0 - (t0 ^ k0)) >>> 0;
    }
    dec.writeUInt32LE(v0, off);
    dec.writeUInt32LE(v1, off + 4);
  }
  const innerLen = dec.readUInt16LE(0);
  if (innerLen + 2 > dec.length) {
    throw new Error(`Corrupt XTEA inner length: ${innerLen} > ${dec.length - 2}`);
  }
  return dec.subarray(2, 2 + innerLen);
}

// -----------------------------------------------------------------------------
// TCP Framing ([u16 LE len][payload], no Adler-32 in 7.72)
// -----------------------------------------------------------------------------

class FrameBuffer {
  constructor() {
    this.buf = Buffer.alloc(0);
  }
  push(chunk) {
    this.buf = this.buf.length === 0 ? Buffer.from(chunk) : Buffer.concat([this.buf, chunk]);
    const frames = [];
    while (this.buf.length >= 2) {
      const len = this.buf.readUInt16LE(0);
      if (this.buf.length < 2 + len) break;
      frames.push(this.buf.subarray(2, 2 + len));
      this.buf = this.buf.subarray(2 + len);
    }
    return frames;
  }
}

function writeFrame(socket, payload) {
  if (socket.destroyed || !socket.writable) return;
  const header = Buffer.allocUnsafe(2);
  header.writeUInt16LE(payload.length, 0);
  socket.write(Buffer.concat([header, payload]));
}

function sendEnc(socket, keyWords, payload) {
  writeFrame(socket, xteaWrapPacket(keyWords, payload));
}

// -----------------------------------------------------------------------------
// Binary PacketReader / PacketWriter
// -----------------------------------------------------------------------------

class PacketReader {
  constructor(buf) {
    this.buf = buf;
    this.off = 0;
  }
  remaining() {
    return this.buf.length - this.off;
  }
  ensure(n, what) {
    if (this.off + n > this.buf.length) {
      throw new Error(`Unexpected EOF reading ${what} (need ${n}, have ${this.remaining()})`);
    }
  }
  readU8() {
    this.ensure(1, "u8");
    return this.buf.readUInt8(this.off++);
  }
  readU16() {
    this.ensure(2, "u16");
    const v = this.buf.readUInt16LE(this.off);
    this.off += 2;
    return v;
  }
  readU32() {
    this.ensure(4, "u32");
    const v = this.buf.readUInt32LE(this.off);
    this.off += 4;
    return v;
  }
  readBytes(n, what = "bytes") {
    this.ensure(n, what);
    const s = this.buf.subarray(this.off, this.off + n);
    this.off += n;
    return s;
  }
  readString() {
    const len = this.readU16();
    return this.readBytes(len, "string").toString("latin1");
  }
  readPosition() {
    const x = this.readU16();
    const y = this.readU16();
    const z = this.readU8();
    return { x, y, z };
  }
}

class PacketWriter {
  constructor() {
    this.chunks = [];
  }
  writeU8(v) {
    const b = Buffer.allocUnsafe(1);
    b.writeUInt8(v & 0xff, 0);
    this.chunks.push(b);
  }
  writeU16(v) {
    const b = Buffer.allocUnsafe(2);
    b.writeUInt16LE(v & 0xffff, 0);
    this.chunks.push(b);
  }
  writeU32(v) {
    const b = Buffer.allocUnsafe(4);
    b.writeUInt32LE(v >>> 0, 0);
    this.chunks.push(b);
  }
  writeBytes(b) {
    this.chunks.push(Buffer.from(b));
  }
  writeString(s) {
    const b = Buffer.from(String(s), "latin1");
    this.writeU16(b.length);
    this.chunks.push(b);
  }
  writePosition(pos) {
    this.writeU16(pos.x);
    this.writeU16(pos.y);
    this.writeU8(pos.z);
  }
  writeOutfit(outfit) {
    this.writeU16(outfit.lookType);
    if (outfit.lookType === 0) {
      this.writeU16(outfit.lookTypeEx || 0);
    } else {
      this.writeU8(outfit.head);
      this.writeU8(outfit.body);
      this.writeU8(outfit.legs);
      this.writeU8(outfit.feet);
    }
  }
  toBuffer() {
    return Buffer.concat(this.chunks);
  }
}

// -----------------------------------------------------------------------------
// World Definition (authentic non-stackable 7.72 IDs)
// -----------------------------------------------------------------------------

const AWARE_LEFT = 8;
const AWARE_TOP = 6;
const AWARE_WIDTH = 18;
const AWARE_HEIGHT = 14;

const PLAYER_ID = 0x10000001;
const NPC_ID = 0x10000002;
const MONSTER_ID = 0x10000003;

const SPAWN_POS = { x: 32000, y: 32000, z: 7 };
const NPC_POS = { x: 32002, y: 32001, z: 7 };
const MONSTER_POS = { x: 31997, y: 32001, z: 7 };

const ITEM_GRASS = 4526;
const ITEM_STONE_ROAD = 408;
const ITEM_TEMPLE_INNER = 430;
const ITEM_TEMPLE_TRIM = 431;
const ITEM_WATER = 4608;
const ITEM_BACKPACK = 2854;
const ITEM_TORCH_OFF = 2920;
const ITEM_TORCH_ON = 2921;
const ITEM_ROPE = 3003;
const ITEM_SWORD = 3264;
const ITEM_FIRE_SWORD = 3280;
const ITEM_WOODEN_SHIELD = 3412;

function describeItem(id) {
  switch (id) {
    case 102:
    case ITEM_GRASS: return "grass";
    case 103:
    case 104:
    case ITEM_STONE_ROAD: return "stone paving";
    case 410: return "dark stone floor";
    case 416: return "light stone paving";
    case ITEM_TEMPLE_INNER:
    case ITEM_TEMPLE_TRIM: return "temple stone floor";
    case 1270:
    case 1271:
    case 1272:
    case 1274: return "a brick wall";
    case 1083:
    case 1112:
    case 1113:
    case 1114:
    case 1116: return "a stone wall";
    case 2063:
    case 2065: return "a lit statue brazier";
    case 2478: return "a treasure chest";
    case ITEM_BACKPACK: return "a backpack (Vol:20)";
    case ITEM_TORCH_OFF: return "a torch";
    case ITEM_TORCH_ON: return "a lit torch";
    case ITEM_ROPE: return "a rope";
    case ITEM_SWORD: return "a sword (Atk:14 Def:12)";
    case ITEM_FIRE_SWORD: return "a fire sword (Atk:35 Def:20)";
    case 3366: return "a magic plate armor (Arm:17)";
    case ITEM_WOODEN_SHIELD: return "a wooden shield (Def:14)";
    case 3608:
    case 3614:
    case 3615:
    case 3617:
    case 3621:
    case 3625: return "a tree";
    case 433:
    case 435: return "a trapdoor";
    case 1946:
    case 1947:
    case 1950: return "stone stairs";
    case 2346: return "a wooden chair";
    case 2815: return "a parchment scroll";
    case 3031: return "gold coins";
    case 3155: return "a sudden death rune";
    case 3160: return "an ultimate healing rune";
    case 4240: return "a dead human";
    case ITEM_WATER: return "shallow water";
    default:
      if (id >= 4668 && id <= 4679) return "a grassy shoreline";
      return `an object (id ${id})`;
  }
}

function visibleFloors(z) {
  if (z <= 7) return [7, 6, 5, 4, 3, 2, 1, 0];
  const out = [];
  for (let f = Math.max(0, z - 2); f <= Math.min(15, z + 2); f++) out.push(f);
  return out;
}

function wallIdAt(dx, dy) {
  if (dx === 1 && (dy === -3 || dy === -2 || dy === -1)) return 1270;
  if (dx === 2 && dy === -1) return 1271;
  if (Math.abs(dx) > 4 || Math.abs(dy) > 4) return null;
  if (Math.abs(dx) !== 4 && Math.abs(dy) !== 4) return null;
  if (dx === 0 || dy === 0) return null;
  if (dx === -4 && dy === -4) return 1272;
  if (dx === 4 && dy === 4) return 1274;
  if (dx === 4 && dy === -4) return 1271;
  if (dx === -4 && dy === 4) return 1270;
  if (dy === -4 || dy === 4) return 1271;
  if (dx === -4 || dx === 4) return 1270;
  return null;
}

function pondBorderIdAt(dx, dy) {
  if (dx === 7 && dy === 1) return 4676;
  if (dx === 8 && dy === 1) return 4668;
  if (dx === 9 && dy === 1) return 4677;
  if (dx === 7 && dy === 2) return 4671;
  if (dx === 9 && dy === 2) return 4669;
  if (dx === 7 && dy === 3) return 4678;
  if (dx === 8 && dy === 3) return 4670;
  if (dx === 9 && dy === 3) return 4679;
  return null;
}

function statueIdAt(dx, dy) {
  if ((dx === -1 && dy === -3) || (dx === -1 && dy === 3)) return 2063;
  if (dx === 1 && dy === 3) return 2065;
  return null;
}

function treeIdAt(dx, dy) {
  if (dx === -7 && dy === -3) return 3614;
  if (dx === 8 && dy === -3) return 3617;
  if (dx === -7 && dy === 4) return 3621;
  if (dx === 7 && dy === -6) return 3615;
  if (dx === -8 && dy === 1) return 3625;
  return null;
}

function isPondAt(dx, dy) {
  return dx >= 7 && dx <= 9 && dy >= 1 && dy <= 3;
}

function isBlocked(pos, monsterAlive = true) {
  const dx = pos.x - 32000;
  const dy = pos.y - 32000;
  if (pos.z === 6) {
    return dx < 1 || dx > 4 || dy < -4 || dy > -1 || dx === 1 || dx === 4 || dy === -4;
  }
  if (pos.z === 7) {
    if (Math.abs(dx) > 14 || Math.abs(dy) > 14) return true;
    if (wallIdAt(dx, dy) !== null || statueIdAt(dx, dy) !== null || treeIdAt(dx, dy) !== null || isPondAt(dx, dy)) {
      return true;
    }
    if (pos.x === NPC_POS.x && pos.y === NPC_POS.y) return true;
    if (monsterAlive && pos.x === MONSTER_POS.x && pos.y === MONSTER_POS.y) return true;
    return false;
  }
  if (pos.z === 8) {
    return dx < -4 || dx > 0 || dy < 0 || dy > 4 || (dx === -1 && dy === 2);
  }
  return true;
}

function floorTransition(pos) {
  const dx = pos.x - 32000;
  const dy = pos.y - 32000;
  if (pos.z === 7 && dx === 3 && dy === -2) return { x: 32003, y: 31997, z: 6 };
  if (pos.z === 6 && dx === 3 && dy === -1) return { x: 32003, y: 31999, z: 7 };
  if (pos.z === 7 && dx === -3 && dy === 2) return { x: 31997, y: 32002, z: 8 };
  if (pos.z === 8 && dx === -3 && dy === 1) return { x: 31997, y: 32003, z: 7 };
  return null;
}

function writeItem(w, item) {
  const id = typeof item === "number" ? item : item.id;
  const extra = typeof item === "number" ? 1 : (item.extra ?? 1);
  w.writeU16(id);
  if (id === 3031) {
    w.writeU8(Math.max(1, Math.min(100, extra)));
  }
}

function buildTile(pos, st) {
  const things = [];
  const dx = pos.x - 32000;
  const dy = pos.y - 32000;

  if (pos.z === 6) {
    if (dx >= 1 && dx <= 4 && dy >= -4 && dy <= -1) {
      const groundId = dx === 3 && dy === -1 ? 433 : 416;
      things.push({ kind: "item", id: groundId });
      if (dx === 1 || dx === 4 || dy === -4) {
        const wid = dx === 1 && dy === -4 ? 1272 : dy === -4 ? 1271 : 1270;
        things.push({ kind: "item", id: wid });
      } else if (dx === 2 && dy === -3) {
        things.push({ kind: "item", id: 2063 });
      }
    }
  } else if (pos.z === 7) {
    const underESWall =
      ((dx === 4 && dy >= -3 && dy <= 4) || (dy === 4 && dx >= -3 && dx <= 4)) &&
      dx !== 0 &&
      dy !== 0;
    let groundId = ITEM_GRASS;
    if (isPondAt(dx, dy)) {
      groundId = ITEM_WATER;
    } else if (underESWall) {
      groundId = ITEM_TEMPLE_TRIM;
    } else if (Math.abs(dx) <= 3 && Math.abs(dy) <= 3) {
      groundId = Math.abs(dx) === 3 || Math.abs(dy) === 3 ? ITEM_TEMPLE_TRIM : ITEM_TEMPLE_INNER;
    } else if (dx === 0 || dy === 0) {
      groundId = ITEM_STONE_ROAD;
    }
    things.push({ kind: "item", id: groundId });

    const bid = pondBorderIdAt(dx, dy);
    if (bid !== null) things.push({ kind: "item", id: bid });
    const wid = wallIdAt(dx, dy);
    if (wid !== null) things.push({ kind: "item", id: wid });
    const sid = statueIdAt(dx, dy);
    if (sid !== null) things.push({ kind: "item", id: sid });
    const tid = treeIdAt(dx, dy);
    if (tid !== null) things.push({ kind: "item", id: tid });
    if (dx === 3 && dy === -2) things.push({ kind: "item", id: 1947 });
    else if (dx === -3 && dy === 2) things.push({ kind: "item", id: 435 });
  } else if (pos.z === 8) {
    if (dx >= -5 && dx <= 1 && dy >= -1 && dy <= 5) {
      things.push({ kind: "item", id: 410 });
      if (dx === -5 || dx === 1 || dy === -1 || dy === 5) {
        const wid =
          dx === -5 && dy === -1 ? 1272 : dx === 1 && dy === 5 ? 1274 : dy === -1 || dy === 5 ? 1271 : 1270;
        things.push({ kind: "item", id: wid });
      } else if ((dx === -4 && dy === 0) || (dx === 0 && dy === 0) || (dx === -2 && dy === 4)) {
        things.push({ kind: "item", id: 2063 });
      } else if (dx === -3 && dy === 1) {
        things.push({ kind: "item", id: 1947 });
      } else if (dx === -1 && dy === 2) {
        things.push({ kind: "item", id: 2478 });
      }
    }
  }

  if (things.length === 0) return things;

  if (pos.x === st.playerPos.x && pos.y === st.playerPos.y && pos.z === st.playerPos.z) {
    things.push({
      kind: "creature",
      id: PLAYER_ID,
      name: st.template.name,
      hpPct: Math.max(0, Math.min(100, Math.round((st.hp / st.template.stats.hpMax) * 100))),
      dir: st.playerDir,
      outfit: st.playerOutfit,
      lightLevel: 3,
      lightColor: 215,
      speed: st.speed,
      skull: 0,
      party: st.playerParty,
    });
  }
  if (pos.x === NPC_POS.x && pos.y === NPC_POS.y && pos.z === NPC_POS.z) {
    things.push({
      kind: "creature",
      id: NPC_ID,
      name: "Guide Alaric",
      hpPct: 100,
      dir: 3, // West
      outfit: { lookType: 128, head: 38, body: 79, legs: 57, feet: 76 },
      lightLevel: 0,
      lightColor: 0,
      speed: 180,
      skull: 0,
      party: 4, // Leader shield
    });
  }
  if (st.monsterAlive && pos.x === MONSTER_POS.x && pos.y === MONSTER_POS.y && pos.z === MONSTER_POS.z) {
    things.push({
      kind: "creature",
      id: MONSTER_ID,
      name: "Watchman",
      hpPct: st.monsterHp,
      dir: 1, // East
      outfit: { lookType: 129, head: 114, body: 88, legs: 114, feet: 77 },
      lightLevel: 0,
      lightColor: 0,
      speed: 190,
      skull: 3, // White skull
      party: 0,
    });
  }

  if (st.corpsePos && pos.x === st.corpsePos.x && pos.y === st.corpsePos.y && pos.z === st.corpsePos.z) {
    things.push({ kind: "item", id: 4240 });
  }

  return things;
}

function writeMapThing(w, thing) {
  if (thing.kind === "item") {
    writeItem(w, thing.id);
    return;
  }
  // 0x0061 UnknownCreature
  w.writeU16(0x0061);
  w.writeU32(0); // removeId
  w.writeU32(thing.id);
  w.writeString(thing.name);
  w.writeU8(thing.hpPct);
  w.writeU8(thing.dir);
  w.writeOutfit(thing.outfit);
  w.writeU8(thing.lightLevel);
  w.writeU8(thing.lightColor);
  w.writeU16(thing.speed);
  w.writeU8(thing.skull ?? 0);
  w.writeU8(thing.party ?? 0);
}

function writeMapArea(w, tiles) {
  let skip = -1;
  const flushSkip = () => {
    while (skip !== -1) {
      if (skip >= 255) {
        w.writeU8(0xff);
        w.writeU8(0xff);
        skip -= 256;
      } else {
        w.writeU8(skip & 0xff);
        w.writeU8(0xff);
        skip = -1;
      }
    }
  };
  for (const tile of tiles) {
    if (tile.length > 0) {
      flushSkip();
      const limit = Math.min(tile.length, 10);
      for (let i = 0; i < limit; i++) {
        writeMapThing(w, tile[i]);
      }
    }
    skip += 1;
  }
  flushSkip();
}

function buildSliceTiles(center, i0, i1, j0, j1, st) {
  const x0 = center.x - AWARE_LEFT;
  const y0 = center.y - AWARE_TOP;
  const out = [];
  for (const fz of visibleFloors(center.z)) {
    const dz = center.z - fz;
    for (let i = i0; i < i1; i++) {
      for (let j = j0; j < j1; j++) {
        out.push(buildTile({ x: x0 + i + dz, y: y0 + j + dz, z: fz }, st));
      }
    }
  }
  return out;
}

function writePlayerStats(w, st) {
  const s = st.template.stats;
  w.writeU8(0xa0);
  w.writeU16(st.hp);
  w.writeU16(s.hpMax);
  w.writeU16(s.cap);
  w.writeU32(st.exp);
  w.writeU16(s.level);
  w.writeU8(s.levelPct);
  w.writeU16(st.mana);
  w.writeU16(s.manaMax);
  w.writeU8(s.ml);
  w.writeU8(s.mlPct);
  w.writeU8(s.soul);
}

function writeUpdateTile(w, pos, st) {
  w.writeU8(0x69);
  w.writePosition(pos);
  writeMapArea(w, [buildTile(pos, st)]);
}

function writeOpenCorpse(w, st) {
  w.writeU8(0x6e);
  w.writeU8(1); // cid 1
  w.writeU16(4240);
  w.writeString("Dead Human");
  w.writeU8(10);
  w.writeU8(0);
  w.writeU8(st.corpseItems.length);
  for (const item of st.corpseItems) {
    writeItem(w, item);
  }
}

function applyDamageToWatchman(w, st, dmg, counterattack) {
  if (!st.monsterAlive) return;
  if (st.monsterHp <= dmg) {
    st.monsterAlive = false;
    st.monsterHp = 0;
    st.corpsePos = { ...MONSTER_POS };
    st.corpseItems = [{ id: 3031, extra: 25 }, { id: 3160 }];
    st.respawnAt = Date.now() + 10_000;
    st.exp += 150;
    w.writeU8(0x8c);
    w.writeU32(MONSTER_ID);
    w.writeU8(0);
    w.writeU8(0xa3);
    writeUpdateTile(w, MONSTER_POS, st);
    writePlayerStats(w, st);
    writeTextMessage(w, 22, "You gained 150 experience points.");
    writeTextMessage(w, 21, "Loot of a watchman: 25 gold coins, an ultimate healing rune.");
  } else {
    st.monsterHp -= dmg;
    w.writeU8(0x8c);
    w.writeU32(MONSTER_ID);
    w.writeU8(st.monsterHp);
    if (counterattack && st.hp > 0) {
      st.hp = Math.max(0, st.hp - 18);
      w.writeU8(0x83);
      w.writePosition(st.playerPos);
      w.writeU8(1);
      w.writeU8(0x84);
      w.writePosition(st.playerPos);
      w.writeU8(180);
      w.writeString("-18");
      writePlayerStats(w, st);
      if (st.hp === 0) {
        w.writeU8(0xa3);
        writeTextMessage(w, 23, "You are dead.");
      }
    }
  }
}

function writeTextMessage(w, mode, text) {
  w.writeU8(0xb4);
  w.writeU8(mode);
  w.writeString(text);
}

function writeCancelWalk(w, dir) {
  w.writeU8(0xb5);
  w.writeU8(dir);
}

function writeOpenBackpack(w, st) {
  w.writeU8(0x6e);
  w.writeU8(0); // cid 0
  w.writeU16(ITEM_BACKPACK);
  w.writeString("Backpack");
  w.writeU8(20); // capacity
  w.writeU8(0); // hasParent = false
  w.writeU8(st.backpackItems.length);
  for (const item of st.backpackItems) {
    writeItem(w, item);
  }
}

function writeWorldLight(w, level, color = 215) {
  w.writeU8(0x82);
  w.writeU8(level);
  w.writeU8(color);
}

function playerStackPos(st) {
  const tile = buildTile(st.playerPos, st);
  const idx = tile.findIndex((t) => t.kind === "creature" && t.id === PLAYER_ID);
  return idx >= 0 ? idx : 1;
}

function appendCardinalStep(w, st, dx, dy, sliceOp, dir) {
  const next = { x: st.playerPos.x + dx, y: st.playerPos.y + dy, z: st.playerPos.z };
  if (isBlocked(next, st.monsterAlive)) {
    st.playerDir = dir;
    writeCancelWalk(w, dir);
    writeTextMessage(w, 23, "Sorry, not possible.");
    return false;
  }
  const dest = floorTransition(next);
  if (dest !== null) {
    st.playerPos = dest;
    st.playerDir = dir;
    w.writeU8(0x64);
    w.writePosition(dest);
    writeMapArea(w, buildSliceTiles(dest, 0, AWARE_WIDTH, 0, AWARE_HEIGHT, st));
    writeWorldLight(w, dest.z >= 8 ? 0 : 110, 215);
    return true;
  }

  const oldStackPos = playerStackPos(st);

  let i0 = 0;
  let i1 = AWARE_WIDTH;
  let j0 = 0;
  let j1 = AWARE_HEIGHT;
  if (sliceOp === 0x65) {
    j1 = 1;
  } else if (sliceOp === 0x66) {
    i0 = AWARE_WIDTH - 1;
  } else if (sliceOp === 0x67) {
    j0 = AWARE_HEIGHT - 1;
  } else {
    i1 = 1;
  }

  const oldPos = st.playerPos;
  st.playerPos = next;
  st.playerDir = dir;

  w.writeU8(0x6d); // MoveCreature
  w.writePosition(oldPos);
  w.writeU8(oldStackPos);
  w.writePosition(next);

  w.writeU8(sliceOp);
  writeMapArea(w, buildSliceTiles(next, i0, i1, j0, j1, st));
  return true;
}

function createInitialState(template) {
  const inventory = new Array(10).fill(null);
  inventory[2] = ITEM_BACKPACK;      // slot 3: backpack
  inventory[4] = ITEM_WOODEN_SHIELD; // slot 5: right hand
  inventory[5] = ITEM_TORCH_ON;      // slot 6: left hand
  return {
    template,
    playerOutfit: { ...template.outfit },
    playerPos: { ...SPAWN_POS },
    playerDir: 2, // South
    playerParty: 0,
    hp: template.stats.hp,
    mana: template.stats.mana,
    exp: template.stats.exp,
    speed: template.speed,
    playerIcons: 0xc0,
    chestLooted: false,
    monsterAlive: true,
    corpsePos: null,
    corpseItems: [],
    respawnAt: null,
    inventory,
    backpackOpen: false,
    backpackItems: [
      { id: ITEM_SWORD },
      { id: ITEM_ROPE },
      { id: 3031, extra: 42 },
      { id: 3155 },
      { id: 2815 },
      { id: ITEM_FIRE_SWORD },
    ],
    scrollText:
      "Welcome to Testonia 7.72!\nStairs UP at east courtyard lead to the Watchtower (z=6).\nSewer grate SW leads to the dungeon cellar (z=8).",
    monsterHp: 64,
    fightMode: 1,
    chaseMode: 0,
    safeMode: 1,
    stmtId: 2,
  };
}

// -----------------------------------------------------------------------------
// Login Server (0x01)
// -----------------------------------------------------------------------------

function handleLoginFrame(socket, frame) {
  const remote = `${socket.remoteAddress}:${socket.remotePort}`;
  try {
    const r = new PacketReader(frame);
    const op = r.readU8();
    if (op !== 0x01) {
      throw new Error(`Expected login opcode 0x01, got 0x${op.toString(16)}`);
    }
    const osType = r.readU16();
    const version = r.readU16();
    const datSig = r.readU32();
    const sprSig = r.readU32();
    const picSig = r.readU32();
    const encRsa = r.readBytes(RSA_BLOCK_SIZE, "LoginRequest RSA");

    const dec = rsaDecryptBlock128(encRsa);
    const br = new PacketReader(dec);
    const lead = br.readU8();
    if (lead !== 0) {
      throw new Error(`Invalid RSA leading byte: 0x${lead.toString(16)}`);
    }
    const xteaKey = readXteaKeyWords(br.readBytes(16, "XTEA key"));
    const account = br.readU32();
    const password = br.readString();

    console.log(
      `[LOGIN] ${remote} os=${osType} ver=${version} acct=${account} ` +
        `sigs=${datSig.toString(16)}/${sprSig.toString(16)}/${picSig.toString(16)}`
    );

    const w = new PacketWriter();
    if (!VALID_ACCOUNTS.has(account) || password !== TEST_PASSWORD) {
      console.log(`[LOGIN] ${remote} REJECTED acct=${account}`);
      w.writeU8(0x0a); // LoginError
      w.writeString("Invalid account number or password.");
      sendEnc(socket, xteaKey, w.toBuffer());
      socket.end();
      return;
    }

    const chars = Array.from(CHARACTER_TEMPLATES.values());
    w.writeU8(0x14); // MOTD
    w.writeString(
      "1\nNode.js Tibia 7.72 Test Server\n" +
        "Conta: 1 (ou 111111) | Senha: teste\n" +
        "Comandos: /help /day /dusk /night /heal /hit /effect <id> /reset"
    );
    w.writeU8(0x64); // CharacterList
    w.writeU8(chars.length);
    for (const c of chars) {
      w.writeString(c.name);
      w.writeString(c.world);
      w.writeBytes(PUBLIC_IP_BYTES);
      w.writeU16(GAME_PORT);
    }
    w.writeU16(90); // premium days

    console.log(`[LOGIN] ${remote} OK acct=${account} chars=${chars.length} -> ${PUBLIC_IP}:${GAME_PORT}`);
    sendEnc(socket, xteaKey, w.toBuffer());
    socket.end();
  } catch (err) {
    console.error(`[LOGIN] ${remote} ERROR: ${err.message}`);
    socket.destroy();
  }
}

const loginServer = net.createServer((socket) => {
  const fb = new FrameBuffer();
  let handled = false;
  socket.setTimeout(10_000, () => socket.destroy());
  socket.on("data", (chunk) => {
    if (handled) return;
    const frames = fb.push(chunk);
    if (frames.length > 0) {
      handled = true;
      handleLoginFrame(socket, frames[0]);
    }
  });
  socket.on("error", () => {});
});

// -----------------------------------------------------------------------------
// Game Server (0x0A)
// -----------------------------------------------------------------------------

function handleGameLogin(socket, frame) {
  const remote = `${socket.remoteAddress}:${socket.remotePort}`;
  const r = new PacketReader(frame);
  const op = r.readU8();
  if (op !== 0x0a) {
    throw new Error(`Expected game login opcode 0x0a, got 0x${op.toString(16)}`);
  }

  let osType = 0;
  let version = 0;
  const innerMode = frame.length === 1 + RSA_BLOCK_SIZE;
  if (!innerMode) {
    osType = r.readU16();
    version = r.readU16();
  }
  const encRsa = r.readBytes(RSA_BLOCK_SIZE, "GameLoginRequest RSA");
  const dec = rsaDecryptBlock128(encRsa);
  const br = new PacketReader(dec);
  const lead = br.readU8();
  if (lead !== 0) {
    throw new Error(`Invalid RSA leading byte: 0x${lead.toString(16)}`);
  }
  const xteaKey = readXteaKeyWords(br.readBytes(16, "XTEA key"));
  if (innerMode) {
    osType = br.readU16();
    version = br.readU16();
  }
  const gamemaster = br.readU8() !== 0;
  const account = br.readU32();
  const charName = br.readString();
  const password = br.readString();

  const template = CHARACTER_TEMPLATES.get(charName);
  if (!VALID_ACCOUNTS.has(account) || password !== TEST_PASSWORD || !template) {
    console.log(
      `[GAME] ${remote} REJECTED acct=${account} char="${charName}" mode=${innerMode ? "inner" : "outer"}`
    );
    const errW = new PacketWriter();
    errW.writeU8(0x14); // ServerMessage::LoginError
    errW.writeString("Invalid account number, password, or character.");
    sendEnc(socket, xteaKey, errW.toBuffer());
    socket.end();
    return null;
  }

  const st = createInitialState(template);
  console.log(
    `[GAME] ${remote} LOGIN OK acct=${account} char="${charName}" gm=${gamemaster} ` +
      `os=${osType} ver=${version} mode=${innerMode ? "inner" : "outer"}`
  );

  // Initial world snapshot
  const w = new PacketWriter();
  w.writeU8(0x0a); // SelfAppear
  w.writeU32(PLAYER_ID);
  w.writeU16(50);
  w.writeU8(1); // canReportBugs

  w.writeU8(0x64); // MapDescription (18x14, floors 7..0)
  w.writePosition(st.playerPos);
  writeMapArea(w, buildSliceTiles(st.playerPos, 0, AWARE_WIDTH, 0, AWARE_HEIGHT, st));

  writePlayerStats(w, st);

  w.writeU8(0xa1); // PlayerSkills
  for (const [lvl, pct] of template.skills) {
    w.writeU8(lvl);
    w.writeU8(pct);
  }

  for (let i = 0; i < st.inventory.length; i++) {
    if (st.inventory[i] !== null) {
      w.writeU8(0x78); // InventorySetSlot
      w.writeU8(i + 1);
      w.writeU16(st.inventory[i]);
    }
  }

  writeWorldLight(w, 110, 215); // Dusk so torches glow

  w.writeU8(0xa2); // PlayerIcons (Haste + Battle swords)
  w.writeU8(0xc0);

  w.writeU8(0xd2); // VIP: Guide Alaric (online)
  w.writeU32(NPC_ID);
  w.writeString("Guide Alaric");
  w.writeU8(1);
  w.writeU8(0xd2); // VIP: Watchman (offline)
  w.writeU32(MONSTER_ID);
  w.writeString("Watchman");
  w.writeU8(0);

  writeTextMessage(
    w,
    22,
    `Connected to Node.js 7.72 Test Server as ${template.name} (RSA-1024 + XTEA). Type /help for commands.`
  );

  w.writeU8(0xaa); // NPC greeting
  w.writeU32(1);
  w.writeString("Guide Alaric");
  w.writeU8(1);
  w.writePosition(NPC_POS);
  w.writeString("Hail! Click to walk, attack Watchman, right-click Backpack, or say /help.");

  sendEnc(socket, xteaKey, w.toBuffer());
  return { xteaKey, st };
}

function handleSlashCommand(w, st, cmdText) {
  const parts = cmdText.trim().split(/\s+/);
  const cmd = parts[0].toLowerCase();
  if (cmd === "/help") {
    writeTextMessage(
      w,
      22,
      "Commands: /day, /dusk, /night, /heal, /hit, /effect <1-24>, /reset, /respawn"
    );
    return true;
  }
  if (cmd === "/respawn") {
    st.playerPos = { ...SPAWN_POS };
    st.hp = st.template.stats.hpMax;
    st.mana = st.template.stats.manaMax;
    w.writeU8(0x64);
    w.writePosition(st.playerPos);
    writeMapArea(w, buildSliceTiles(st.playerPos, 0, AWARE_WIDTH, 0, AWARE_HEIGHT, st));
    writePlayerStats(w, st);
    w.writeU8(0x83);
    w.writePosition(st.playerPos);
    w.writeU8(12);
    writeTextMessage(w, 22, "Respawned at temple.");
    return true;
  }
  if (cmd === "/day") {
    writeWorldLight(w, 250, 215);
    writeTextMessage(w, 22, "World light set to Day (250).");
    return true;
  }
  if (cmd === "/dusk") {
    writeWorldLight(w, 110, 215);
    writeTextMessage(w, 22, "World light set to Dusk (110).");
    return true;
  }
  if (cmd === "/night") {
    writeWorldLight(w, 40, 215);
    writeTextMessage(w, 22, "World light set to Night (40).");
    return true;
  }
  if (cmd === "/heal") {
    st.hp = st.template.stats.hpMax;
    st.mana = st.template.stats.manaMax;
    writePlayerStats(w, st);
    w.writeU8(0x83); // MagicEffect
    w.writePosition(st.playerPos);
    w.writeU8(12); // blue shimmer
    w.writeU8(0x84); // AnimatedText
    w.writePosition(st.playerPos);
    w.writeU8(30); // green
    w.writeString("+FULL");
    writeTextMessage(w, 22, "HP and Mana restored.");
    return true;
  }
  if (cmd === "/hit") {
    const dmg = 25;
    st.hp = Math.max(10, st.hp - dmg);
    writePlayerStats(w, st);
    w.writeU8(0x83);
    w.writePosition(st.playerPos);
    w.writeU8(1); // blood
    w.writeU8(0x84);
    w.writePosition(st.playerPos);
    w.writeU8(180); // red
    w.writeString(`-${dmg}`);
    return true;
  }
  if (cmd === "/effect") {
    const id = Math.max(1, Math.min(24, Number.parseInt(parts[1] || "10", 10) || 10));
    w.writeU8(0x83);
    w.writePosition(st.playerPos);
    w.writeU8(id);
    writeTextMessage(w, 22, `Spawned MagicEffect #${id}.`);
    return true;
  }
  if (cmd === "/reset") {
    st.monsterHp = 100;
    w.writeU8(0x8c);
    w.writeU32(MONSTER_ID);
    w.writeU8(st.monsterHp);
    writeTextMessage(w, 22, "Watchman HP reset to 100%.");
    return true;
  }
  return false;
}

function handleGamePacket(socket, session, encFrame) {
  const remote = `${socket.remoteAddress}:${socket.remotePort}`;
  const { xteaKey, st } = session;
  const payload = xteaUnwrapPacket(xteaKey, encFrame);
  const r = new PacketReader(payload);
  const op = r.readU8();

  switch (op) {
    case 0x14: // Logout
      console.log(`[GAME] ${remote} LOGOUT char="${st.template.name}"`);
      socket.end();
      return;

    case 0x1e: // Ping
      sendEnc(socket, xteaKey, Buffer.from([0x1e]));
      return;

    case 0x64: { // AutoWalk
      const count = r.readU8();
      const steps = Array.from(r.readBytes(count, "AutoWalk steps"));
      console.log(`[GAME] ${remote} AUTOWALK count=${count}`);
      const w = new PacketWriter();
      for (const code of steps.slice(0, 16)) {
        let ok = true;
        if (code === 1) ok = appendCardinalStep(w, st, 1, 0, 0x66, 1);
        else if (code === 3) ok = appendCardinalStep(w, st, 0, -1, 0x65, 0);
        else if (code === 5) ok = appendCardinalStep(w, st, -1, 0, 0x68, 3);
        else if (code === 7) ok = appendCardinalStep(w, st, 0, 1, 0x67, 2);
        else if (code === 2) {
          ok = appendCardinalStep(w, st, 1, 0, 0x66, 1) && appendCardinalStep(w, st, 0, -1, 0x65, 0);
        } else if (code === 4) {
          ok = appendCardinalStep(w, st, -1, 0, 0x68, 3) && appendCardinalStep(w, st, 0, -1, 0x65, 0);
        } else if (code === 6) {
          ok = appendCardinalStep(w, st, -1, 0, 0x68, 3) && appendCardinalStep(w, st, 0, 1, 0x67, 2);
        } else if (code === 8) {
          ok = appendCardinalStep(w, st, 1, 0, 0x66, 1) && appendCardinalStep(w, st, 0, 1, 0x67, 2);
        }
        if (!ok) break;
      }
      const out = w.toBuffer();
      if (out.length > 0) sendEnc(socket, xteaKey, out);
      return;
    }

    case 0x65:
    case 0x66:
    case 0x67:
    case 0x68: { // Cardinal Walk
      const table = {
        0x65: [0, -1, 0],
        0x66: [1, 0, 1],
        0x67: [0, 1, 2],
        0x68: [-1, 0, 3],
      };
      const [dx, dy, dir] = table[op];
      const w = new PacketWriter();
      const moved = appendCardinalStep(w, st, dx, dy, op, dir);
      console.log(
        `[GAME] ${remote} WALK dir=${dir} ${moved ? "OK" : "BLOCKED"} pos=${st.playerPos.x},${st.playerPos.y},${st.playerPos.z}`
      );
      sendEnc(socket, xteaKey, w.toBuffer());
      return;
    }

    case 0x6a:
    case 0x6b:
    case 0x6c:
    case 0x6d: { // Diagonal Walk (NE, SE, SW, NW)
      const diag = {
        0x6a: [
          [1, 0, 0x66, 1],
          [0, -1, 0x65, 0],
        ],
        0x6b: [
          [1, 0, 0x66, 1],
          [0, 1, 0x67, 2],
        ],
        0x6c: [
          [-1, 0, 0x68, 3],
          [0, 1, 0x67, 2],
        ],
        0x6d: [
          [-1, 0, 0x68, 3],
          [0, -1, 0x65, 0],
        ],
      }[op];
      const w = new PacketWriter();
      const finalPos = {
        x: st.playerPos.x + diag[0][0] + diag[1][0],
        y: st.playerPos.y + diag[0][1] + diag[1][1],
        z: st.playerPos.z,
      };
      if (isBlocked(finalPos, st.monsterAlive)) {
        writeCancelWalk(w, diag[1][3]);
        writeTextMessage(w, 23, "Sorry, not possible.");
      } else {
        for (const [dx, dy, sliceOp, dir] of diag) {
          if (!appendCardinalStep(w, st, dx, dy, sliceOp, dir)) break;
        }
      }
      sendEnc(socket, xteaKey, w.toBuffer());
      return;
    }

    case 0x6f:
    case 0x70:
    case 0x71:
    case 0x72: { // Turn
      const dir = op - 0x6f;
      st.playerDir = dir;
      const w = new PacketWriter();
      w.writeU8(0x6b); // ChangeOnMap
      w.writePosition(st.playerPos);
      w.writeU8(playerStackPos(st));
      w.writeU16(0x0063); // CreatureTurn
      w.writeU32(PLAYER_ID);
      w.writeU8(dir);
      sendEnc(socket, xteaKey, w.toBuffer());
      return;
    }

    case 0x78: { // MoveItem
      const from = r.readPosition();
      const itemId = r.readU16();
      r.readU8(); // stackPos
      const to = r.readPosition();
      r.readU8(); // count

      const w = new PacketWriter();
      if (from.x === 0xffff && from.y >= 0x40 && from.y <= 0x4f) {
        const fromCid = from.y - 0x40;
        const slot = from.z;
        const list = fromCid === 1 ? st.corpseItems : st.backpackItems;
        if (slot < list.length) {
          const moved = list.splice(slot, 1)[0];
          w.writeU8(0x72); // ContainerRemoveItem
          w.writeU8(fromCid);
          w.writeU8(slot);
          if (to.x === 0xffff && to.y >= 1 && to.y <= 10) {
            const eqIdx = to.y - 1;
            const prev = st.inventory[eqIdx];
            st.inventory[eqIdx] = moved.id;
            if (prev !== null) {
              st.backpackItems.unshift({ id: prev });
              w.writeU8(0x70); // ContainerAddItem
              w.writeU8(0);
              writeItem(w, { id: prev });
            }
            w.writeU8(0x78); // InventorySetSlot
            w.writeU8(to.y);
            writeItem(w, moved);
          } else if (to.x === 0xffff && to.y === 0x40) {
            st.backpackItems.unshift(moved);
            w.writeU8(0x70);
            w.writeU8(0);
            writeItem(w, moved);
          } else {
            writeTextMessage(w, 21, `Dropped ${describeItem(moved.id)}.`);
          }
        }
      } else if (
        from.x === 0xffff &&
        from.y >= 1 &&
        from.y <= 10 &&
        to.x === 0xffff &&
        to.y >= 0x40 &&
        to.y <= 0x4f
      ) {
        const eqIdx = from.y - 1;
        const moved = st.inventory[eqIdx];
        if (moved !== null) {
          st.inventory[eqIdx] = null;
          st.backpackItems.unshift({ id: moved });
          w.writeU8(0x79); // InventoryClearSlot
          w.writeU8(from.y);
          w.writeU8(0x70); // ContainerAddItem
          w.writeU8(0);
          writeItem(w, { id: moved });
        }
      } else {
        writeTextMessage(w, 21, `Moved ${describeItem(itemId)}.`);
      }
      const out = w.toBuffer();
      if (out.length > 0) sendEnc(socket, xteaKey, out);
      return;
    }

    case 0x7d: { // RequestTrade
      r.readPosition();
      const itemId = r.readU16();
      r.readU8();
      r.readU32();
      const w = new PacketWriter();
      w.writeU8(0x7d);
      w.writeString(st.template.name);
      w.writeU8(1);
      writeItem(w, { id: itemId });
      w.writeU8(0x7e);
      w.writeString("Guide Alaric");
      w.writeU8(1);
      writeItem(w, { id: ITEM_FIRE_SWORD });
      sendEnc(socket, xteaKey, w.toBuffer());
      return;
    }

    case 0x7f:
    case 0x80: { // Accept / Reject Trade
      const w = new PacketWriter();
      w.writeU8(0x7f);
      writeTextMessage(w, 22, op === 0x7f ? "Trade accepted!" : "Trade cancelled.");
      sendEnc(socket, xteaKey, w.toBuffer());
      return;
    }

    case 0x82: { // UseItem
      const pos = r.readPosition();
      const itemId = r.readU16();
      r.readU8(); // stackPos
      r.readU8(); // index

      console.log(`[GAME] ${remote} USE item=${itemId} pos=${pos.x},${pos.y},${pos.z}`);
      const w = new PacketWriter();
      if (itemId === ITEM_BACKPACK) {
        st.backpackOpen = true;
        writeOpenBackpack(w, st);
      } else if (itemId === 4240) {
        writeOpenCorpse(w, st);
      } else if (itemId === 2478) {
        if (!st.chestLooted) {
          st.chestLooted = true;
          const mpa = { id: 3366 };
          st.backpackItems.push(mpa);
          if (st.backpackOpen) {
            w.writeU8(0x70);
            w.writeU8(0);
            writeItem(w, mpa);
          }
          w.writeU8(0x83);
          w.writePosition(pos);
          w.writeU8(12);
          writeTextMessage(w, 22, "You have found a magic plate armor.");
        } else {
          writeTextMessage(w, 21, "The chest is empty.");
        }
      } else if (itemId === 2815) {
        w.writeU8(0x96);
        w.writeU32(101);
        w.writeU16(2815);
        w.writeU16(512);
        w.writeString(st.scrollText);
        w.writeString("Guide Alaric");
      } else if (itemId === ITEM_TORCH_ON || itemId === ITEM_TORCH_OFF) {
        const newId = itemId === ITEM_TORCH_ON ? ITEM_TORCH_OFF : ITEM_TORCH_ON;
        if (pos.x === 0xffff && pos.y >= 1 && pos.y <= 10) {
          st.inventory[pos.y - 1] = newId;
          w.writeU8(0x78);
          w.writeU8(pos.y);
          w.writeU16(newId);
        }
        writeTextMessage(
          w,
          21,
          newId === ITEM_TORCH_ON ? "You light the torch." : "You extinguish the torch."
        );
      } else {
        writeTextMessage(w, 21, `You used ${describeItem(itemId)}.`);
      }
      sendEnc(socket, xteaKey, w.toBuffer());
      return;
    }

    case 0x83:
    case 0x84: { // UseItemWith / UseOnCreature (e.g. SD Rune 3155)
      r.readPosition();
      const itemId = r.readU16();
      r.readU8();
      let targetPos;
      if (op === 0x83) {
        targetPos = r.readPosition();
        r.readU16();
        r.readU8();
      } else {
        const tid = r.readU32();
        targetPos = tid === NPC_ID ? NPC_POS : MONSTER_POS;
      }
      const w = new PacketWriter();
      if (itemId === 3155) {
        w.writeU8(0x85);
        w.writePosition(st.playerPos);
        w.writePosition(targetPos);
        w.writeU8(10);
        w.writeU8(0x83);
        w.writePosition(targetPos);
        w.writeU8(17);
        w.writeU8(0x84);
        w.writePosition(targetPos);
        w.writeU8(180);
        w.writeString("-84");
        if (targetPos.x === MONSTER_POS.x && targetPos.y === MONSTER_POS.y && targetPos.z === MONSTER_POS.z) {
          applyDamageToWatchman(w, st, 84, false);
        }
      } else if (itemId === 3160) {
        st.hp = st.template.stats.hpMax;
        writePlayerStats(w, st);
        w.writeU8(0x83);
        w.writePosition(st.playerPos);
        w.writeU8(12);
        w.writeU8(0x84);
        w.writePosition(st.playerPos);
        w.writeU8(30);
        w.writeString("+FULL");
      } else {
        writeTextMessage(w, 21, `You used ${describeItem(itemId)} on target.`);
      }
      sendEnc(socket, xteaKey, w.toBuffer());
      return;
    }

    case 0x85: { // RotateItem
      r.readPosition();
      const itemId = r.readU16();
      const w = new PacketWriter();
      writeTextMessage(w, 21, `You rotated ${describeItem(itemId)}.`);
      sendEnc(socket, xteaKey, w.toBuffer());
      return;
    }

    case 0x89: { // EditTextResponse
      r.readU32();
      st.scrollText = r.readString();
      const w = new PacketWriter();
      writeTextMessage(w, 22, "Scroll text saved.");
      sendEnc(socket, xteaKey, w.toBuffer());
      return;
    }

    case 0x87: { // CloseContainer
      const cid = r.readU8();
      if (cid === 0) st.backpackOpen = false;
      sendEnc(socket, xteaKey, Buffer.from([0x6f, cid]));
      return;
    }

    case 0x8c: { // LookAt
      const lookPos = r.readPosition();
      let desc;
      if (lookPos.x === MONSTER_POS.x && lookPos.y === MONSTER_POS.y && lookPos.z === MONSTER_POS.z) {
        desc = `You see Watchman (HP ${st.monsterHp}%).`;
      } else if (lookPos.x === NPC_POS.x && lookPos.y === NPC_POS.y && lookPos.z === NPC_POS.z) {
        desc = "You see Guide Alaric. He smiles knowingly.";
      } else if (
        lookPos.x === st.playerPos.x &&
        lookPos.y === st.playerPos.y &&
        lookPos.z === st.playerPos.z
      ) {
        desc = `You see yourself (${st.template.name}).`;
      } else if (lookPos.x === 0xffff && lookPos.y >= 1 && lookPos.y <= 10) {
        const id = st.inventory[lookPos.y - 1];
        desc = id !== null ? `You see ${describeItem(id)}.` : "Nothing here.";
      } else {
        const tile = buildTile(lookPos, st);
        const topItem = [...tile].reverse().find((t) => t.kind === "item");
        desc = `You see ${topItem ? describeItem(topItem.id) : "nothing"} at (${lookPos.x}, ${lookPos.y}, ${lookPos.z}).`;
      }
      const w = new PacketWriter();
      writeTextMessage(w, 21, desc);
      sendEnc(socket, xteaKey, w.toBuffer());
      return;
    }

    case 0x96: { // Talk
      const mode = r.readU8();
      let channelId = null;
      let target = null;
      if (mode === 4 || mode === 6 || mode === 11 || mode === 13) {
        target = r.readString();
      } else if (mode === 5 || mode === 7 || mode === 10 || mode === 12 || mode === 14) {
        channelId = r.readU16();
      }
      const text = r.readString();
      const lower = text.trim().toLowerCase();
      console.log(`[GAME] ${remote} TALK char="${st.template.name}" mode=${mode} text="${text}"`);

      const w = new PacketWriter();
      const handledCmd = text.startsWith("/") && handleSlashCommand(w, st, text);
      if (lower === "/respawn") {
        sendEnc(socket, xteaKey, w.toBuffer());
        return;
      }
      w.writeU8(0xaa);
      w.writeU32(st.stmtId++);
      w.writeString(st.template.name);
      if (channelId !== null) {
        w.writeU8(5);
        w.writeU16(channelId);
      } else if (target !== null) {
        w.writeU8(4);
      } else {
        w.writeU8(1); // local say bubble
        w.writePosition(st.playerPos);
      }
      w.writeString(text);
      if (text.startsWith("/") && !handledCmd) {
        writeTextMessage(w, 22, "Unknown command. Type /help.");
      }

      // Spells with mana checks
      const distNpc = Math.max(Math.abs(st.playerPos.x - NPC_POS.x), Math.abs(st.playerPos.y - NPC_POS.y));
      const distMon = Math.max(Math.abs(st.playerPos.x - MONSTER_POS.x), Math.abs(st.playerPos.y - MONSTER_POS.y));
      if (lower === "exura") {
        if (st.mana < 25) writeTextMessage(w, 23, "You do not have enough mana.");
        else {
          st.mana -= 25;
          st.hp = Math.min(st.template.stats.hpMax, st.hp + 60);
          writePlayerStats(w, st);
          w.writeU8(0x83); w.writePosition(st.playerPos); w.writeU8(12);
          w.writeU8(0x84); w.writePosition(st.playerPos); w.writeU8(30); w.writeString("+60");
        }
      } else if (lower === "exura vita") {
        if (st.mana < 80) writeTextMessage(w, 23, "You do not have enough mana.");
        else {
          st.mana -= 80;
          st.hp = st.template.stats.hpMax;
          writePlayerStats(w, st);
          w.writeU8(0x83); w.writePosition(st.playerPos); w.writeU8(12);
          w.writeU8(0x84); w.writePosition(st.playerPos); w.writeU8(30); w.writeString("+FULL");
        }
      } else if (lower === "utani hur") {
        if (st.mana < 60) writeTextMessage(w, 23, "You do not have enough mana.");
        else {
          st.mana -= 60;
          st.speed = 300;
          st.playerIcons |= 0x40;
          writePlayerStats(w, st);
          w.writeU8(0x8f); w.writeU32(PLAYER_ID); w.writeU16(st.speed);
          w.writeU8(0xa2); w.writeU8(st.playerIcons);
          w.writeU8(0x83); w.writePosition(st.playerPos); w.writeU8(14);
        }
      } else if (lower === "utevo lux") {
        if (st.mana < 20) writeTextMessage(w, 23, "You do not have enough mana.");
        else {
          st.mana -= 20;
          writePlayerStats(w, st);
          w.writeU8(0x8d); w.writeU32(PLAYER_ID); w.writeU8(6); w.writeU8(215);
          w.writeU8(0x83); w.writePosition(st.playerPos); w.writeU8(12);
        }
      } else if (lower === "exori") {
        if (st.mana < 120) writeTextMessage(w, 23, "You do not have enough mana.");
        else {
          st.mana -= 120;
          writePlayerStats(w, st);
          w.writeU8(0x83); w.writePosition(st.playerPos); w.writeU8(4);
          if (st.monsterAlive && st.playerPos.z === 7 && distMon <= 2) {
            w.writeU8(0x84); w.writePosition(MONSTER_POS); w.writeU8(180); w.writeString("-35");
            applyDamageToWatchman(w, st, 35, false);
          }
        }
      } else if (lower === "exevo flam hur") {
        if (st.mana < 25) writeTextMessage(w, 23, "You do not have enough mana.");
        else {
          st.mana -= 25;
          writePlayerStats(w, st);
          w.writeU8(0x83); w.writePosition(MONSTER_POS); w.writeU8(6);
          if (st.monsterAlive && st.playerPos.z === 7) {
            w.writeU8(0x84); w.writePosition(MONSTER_POS); w.writeU8(198); w.writeString("-28");
            applyDamageToWatchman(w, st, 28, false);
          }
        }
      }

      // NPC dialog tree for Guide Alaric
      if (st.playerPos.z === 7 && distNpc <= 5 && channelId === null && target === null) {
        let reply = null;
        if (lower === "hi" || lower === "hello") {
          reply = `Greetings, ${st.template.name}! Ask me about a quest, heal, trade, or say bye.`;
        } else if (lower === "quest" || lower === "mission") {
          reply = "Descend the SW sewer grate to find the treasure chest in the cellar (z=8).";
        } else if (lower === "heal") {
          st.hp = st.template.stats.hpMax;
          st.mana = st.template.stats.manaMax;
          writePlayerStats(w, st);
          w.writeU8(0x83); w.writePosition(st.playerPos); w.writeU8(12);
          reply = "Be healed, brave adventurer.";
        } else if (lower === "trade") {
          w.writeU8(0x7e);
          w.writeString("Guide Alaric");
          w.writeU8(1);
          writeItem(w, { id: ITEM_FIRE_SWORD });
          reply = "Here is my finest blade.";
        } else if (lower === "bye") {
          reply = `Farewell, ${st.template.name}.`;
        }
        if (reply !== null) {
          w.writeU8(0xaa);
          w.writeU32(st.stmtId++);
          w.writeString("Guide Alaric");
          w.writeU8(1);
          w.writePosition(NPC_POS);
          w.writeString(reply);
        }
      }
      sendEnc(socket, xteaKey, w.toBuffer());
      return;
    }

    case 0x97: { // RequestChannels
      const w = new PacketWriter();
      w.writeU8(0xab);
      w.writeU8(3);
      for (const [cid, name] of [
        [5, "Game-Chat"],
        [6, "Trade"],
        [7, "Help"],
      ]) {
        w.writeU16(cid);
        w.writeString(name);
      }
      sendEnc(socket, xteaKey, w.toBuffer());
      return;
    }

    case 0x98: { // OpenChannel
      const cid = r.readU16();
      const name = cid === 6 ? "Trade" : cid === 7 ? "Help" : "Game-Chat";
      const w = new PacketWriter();
      w.writeU8(0xac);
      w.writeU16(cid);
      w.writeString(name);
      w.writeU8(0xaa);
      w.writeU32(st.stmtId++);
      w.writeString("Guide Alaric");
      w.writeU8(5);
      w.writeU16(cid);
      w.writeString(`Welcome to ${name}!`);
      sendEnc(socket, xteaKey, w.toBuffer());
      return;
    }

    case 0x9a: { // OpenPrivateChannel
      const target = r.readString();
      const w = new PacketWriter();
      w.writeU8(0xad);
      w.writeString(target);
      sendEnc(socket, xteaKey, w.toBuffer());
      return;
    }

    case 0xa3:
    case 0xa4:
    case 0xa5:
    case 0xa6:
    case 0xa7: { // Party actions
      st.playerParty = op === 0xa7 ? 0 : 3;
      const msgs = {
        0xa3: "Party invite sent.",
        0xa4: "You joined the party.",
        0xa5: "Party invite revoked.",
        0xa6: "Leadership passed.",
        0xa7: "You left the party.",
      };
      const w = new PacketWriter();
      w.writeU8(0x91);
      w.writeU32(PLAYER_ID);
      w.writeU8(st.playerParty);
      writeTextMessage(w, 22, msgs[op]);
      sendEnc(socket, xteaKey, w.toBuffer());
      return;
    }

    case 0xd2: { // RequestOutfit
      const w = new PacketWriter();
      w.writeU8(0xc8);
      w.writeU16(st.playerOutfit.lookType);
      w.writeU8(st.playerOutfit.head);
      w.writeU8(st.playerOutfit.body);
      w.writeU8(st.playerOutfit.legs);
      w.writeU8(st.playerOutfit.feet);
      w.writeU16(128);
      w.writeU16(134);
      sendEnc(socket, xteaKey, w.toBuffer());
      return;
    }

    case 0xd3: { // SetOutfit
      st.playerOutfit = {
        lookType: r.readU16(),
        head: r.readU8(),
        body: r.readU8(),
        legs: r.readU8(),
        feet: r.readU8(),
      };
      const w = new PacketWriter();
      w.writeU8(0x8e);
      w.writeU32(PLAYER_ID);
      w.writeOutfit(st.playerOutfit);
      sendEnc(socket, xteaKey, w.toBuffer());
      return;
    }

    case 0xe6: { // BugReport
      const report = r.readString();
      console.log(`[GAME] ${remote} BUGREPORT "${report}"`);
      const w = new PacketWriter();
      writeTextMessage(w, 22, "Thank you! Your bug report has been recorded.");
      sendEnc(socket, xteaKey, w.toBuffer());
      return;
    }

    case 0xdc: { // AddVip
      const name = r.readString();
      const w = new PacketWriter();
      w.writeU8(0xd2);
      w.writeU32(0x20000001);
      w.writeString(name);
      w.writeU8(1);
      writeTextMessage(w, 22, `Added ${name} to VIP list.`);
      sendEnc(socket, xteaKey, w.toBuffer());
      return;
    }

    case 0xa0: { // SetFightModes
      st.fightMode = r.readU8();
      st.chaseMode = r.readU8();
      st.safeMode = r.readU8();
      const modeName = st.fightMode === 1 ? "Offensive" : st.fightMode === 2 ? "Balanced" : "Defensive";
      const w = new PacketWriter();
      writeTextMessage(
        w,
        22,
        `Fight mode: ${modeName} | Chase: ${st.chaseMode} | Safe: ${st.safeMode}.`
      );
      sendEnc(socket, xteaKey, w.toBuffer());
      return;
    }

    case 0xa1: { // Attack
      const targetId = r.readU32();
      console.log(`[GAME] ${remote} ATTACK target=0x${targetId.toString(16)}`);
      const w = new PacketWriter();
      if (targetId === 0) {
        w.writeU8(0xa3); // CancelAttack
      } else {
        const targetPos = targetId === NPC_ID ? NPC_POS : MONSTER_POS;
        w.writeU8(0x86); // CreatureSquare
        w.writeU32(targetId);
        w.writeU8(180); // red ring

        w.writeU8(0x85); // DistanceShoot
        w.writePosition(st.playerPos);
        w.writePosition(targetPos);
        w.writeU8(3); // bolt missile

        w.writeU8(0x83); // MagicEffect
        w.writePosition(targetPos);
        w.writeU8(1); // blood

        w.writeU8(0x84); // AnimatedText
        w.writePosition(targetPos);
        w.writeU8(180); // red
        w.writeString("-37");

        if (targetId === MONSTER_ID && st.monsterAlive) {
          const dmg = st.fightMode === 1 ? 20 : st.fightMode === 2 ? 14 : 9;
          applyDamageToWatchman(w, st, dmg, true);
        }
      }
      sendEnc(socket, xteaKey, w.toBuffer());
      return;
    }

    case 0x69: // StopWalk
    case 0xbe: // CancelMove
      return;

    default:
      console.log(`[GAME] ${remote} unhandled opcode 0x${op.toString(16)}`);
  }
}

const gameServer = net.createServer((socket) => {
  const remote = `${socket.remoteAddress}:${socket.remotePort}`;
  const fb = new FrameBuffer();
  let session = null;

  const tickTimer = setInterval(() => {
    if (!session || socket.destroyed) return;
    const { xteaKey, st } = session;
    const w = new PacketWriter();
    let changed = false;
    if (st.hp > 0 && (st.hp < st.template.stats.hpMax || st.mana < st.template.stats.manaMax)) {
      st.hp = Math.min(st.template.stats.hpMax, st.hp + 5);
      st.mana = Math.min(st.template.stats.manaMax, st.mana + 10);
      writePlayerStats(w, st);
      changed = true;
    }
    if (st.respawnAt !== null && Date.now() >= st.respawnAt) {
      st.respawnAt = null;
      st.monsterAlive = true;
      st.monsterHp = 100;
      st.corpsePos = null;
      st.corpseItems = [];
      writeUpdateTile(w, MONSTER_POS, st);
      w.writeU8(0x8c);
      w.writeU32(MONSTER_ID);
      w.writeU8(100);
      changed = true;
    }
    if (changed) {
      try {
        sendEnc(socket, xteaKey, w.toBuffer());
      } catch {}
    }
  }, 2000);
  if (typeof tickTimer.unref === "function") tickTimer.unref();

  socket.on("data", (chunk) => {
    try {
      for (const frame of fb.push(chunk)) {
        if (!session) {
          session = handleGameLogin(socket, frame);
          if (!session) return;
        } else {
          handleGamePacket(socket, session, frame);
        }
      }
    } catch (err) {
      console.error(`[GAME] ${remote} ERROR: ${err.message}`);
      socket.destroy();
    }
  });
  socket.on("close", () => {
    clearInterval(tickTimer);
    if (session) {
      console.log(`[GAME] ${remote} DISCONNECTED char="${session.st.template.name}"`);
    }
  });
  socket.on("error", () => {});
});

// -----------------------------------------------------------------------------
// Startup
// -----------------------------------------------------------------------------

function listen(server, port, label) {
  return new Promise((resolve, reject) => {
    server.once("error", reject);
    server.listen(port, HOST, () => {
      server.removeListener("error", reject);
      console.log(`[${label}] listening on ${HOST}:${port}`);
      resolve();
    });
  });
}

async function main() {
  await listen(loginServer, LOGIN_PORT, "LOGIN");
  await listen(gameServer, GAME_PORT, "GAME");
  console.log("------------------------------------------------------------");
  console.log("Tibia 7.72 Node.js Test Server (RSA-1024 + XTEA, zero deps)");
  console.log(`Advertised game IP: ${PUBLIC_IP}:${GAME_PORT}`);
  console.log("Accounts (u32): 1  or  111111");
  console.log(`Password:       ${TEST_PASSWORD}`);
  console.log(`Characters:     ${Array.from(CHARACTER_TEMPLATES.keys()).join(", ")}`);
  console.log("------------------------------------------------------------");
}

for (const sig of ["SIGINT", "SIGTERM"]) {
  process.on(sig, () => {
    console.log(`\nReceived ${sig}, shutting down...`);
    loginServer.close();
    gameServer.close();
    process.exit(0);
  });
}

main().catch((err) => {
  console.error(`Fatal startup error: ${err.message}`);
  process.exit(1);
});
