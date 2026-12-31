use std::io::ErrorKind;
use std::net::{Ipv4Addr, TcpListener, TcpStream, SocketAddr};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::codec::{
    Direction, ItemMetaLookup, ItemStack, Outfit, PacketReader, PacketWriter,
    Position,
};
use crate::crypto::{RsaPrivateKey, XteaKey};
use crate::error::ProtocolError;
use crate::framing::{read_frame, write_frame};
use crate::game::{CreatureData, GameLoginRequest, MapThingData, visible_floors, write_map_area};
use crate::login::{CharacterEntry, LoginRequest, LoginResponse};
use crate::profile::{AwareRange, GameLoginMode, ProtocolFeatures};

/// Self-contained localhost Tibia 7.72 Login + Game server for end-to-end
/// verification and offline interactive play using real `7.72` assets.
pub struct DemoServer772 {
    pub login_addr: SocketAddr,
    pub game_addr: SocketAddr,
    shutdown: Arc<AtomicBool>,
    handles: Vec<JoinHandle<()>>,
}

impl DemoServer772 {
    /// Starts both TCP listeners on `127.0.0.1` ephemeral ports using the standard OTServ RSA key.
    pub fn start(login_mode: GameLoginMode) -> Result<Self, ProtocolError> {
        let rsa = Arc::new(RsaPrivateKey::otserv_default());
        let shutdown = Arc::new(AtomicBool::new(false));

        let login_ln = TcpListener::bind("127.0.0.1:0")?;
        login_ln.set_nonblocking(true)?;
        let login_addr = login_ln.local_addr()?;

        let game_ln = TcpListener::bind("127.0.0.1:0")?;
        game_ln.set_nonblocking(true)?;
        let game_addr = game_ln.local_addr()?;

        let sd_login = Arc::clone(&shutdown);
        let rsa_login = Arc::clone(&rsa);
        let login_handle = thread::spawn(move || {
            while !sd_login.load(Ordering::Relaxed) {
                match login_ln.accept() {
                    Ok((stream, _)) => {
                        let _ = handle_login_conn(stream, &rsa_login, game_addr.port());
                    }
                    Err(e) if e.kind() == ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(10));
                    }
                    Err(_) => break,
                }
            }
        });

        let sd_game = Arc::clone(&shutdown);
        let rsa_game = Arc::clone(&rsa);
        let game_handle = thread::spawn(move || {
            while !sd_game.load(Ordering::Relaxed) {
                match game_ln.accept() {
                    Ok((stream, _)) => {
                        let sd = Arc::clone(&sd_game);
                        let rsa_c = Arc::clone(&rsa_game);
                        thread::spawn(move || {
                            let _ = handle_game_conn(stream, &rsa_c, login_mode, &sd);
                        });
                    }
                    Err(e) if e.kind() == ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(10));
                    }
                    Err(_) => break,
                }
            }
        });

        Ok(Self {
            login_addr,
            game_addr,
            shutdown,
            handles: vec![login_handle, game_handle],
        })
    }

    pub fn stop(mut self) {
        self.shutdown.store(true, Ordering::Relaxed);
        for h in self.handles.drain(..) {
            let _ = h.join();
        }
    }
}

impl Drop for DemoServer772 {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Relaxed);
        for h in self.handles.drain(..) {
            let _ = h.join();
        }
    }
}

fn handle_login_conn(
    mut stream: TcpStream,
    rsa: &RsaPrivateKey,
    game_port: u16,
) -> Result<(), ProtocolError> {
    stream.set_nonblocking(false)?;
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    let raw = read_frame(&mut stream)?;
    let req = LoginRequest::decode(&raw, rsa)?;

    let resp = LoginResponse::CharacterList {
        motd: Some("1\nWelcome to OpenTibia 7.72 Demo Server.".to_owned()),
        characters: vec![
            CharacterEntry {
                name: "Knight Demo".to_owned(),
                world: "Rustonia".to_owned(),
                ip: Ipv4Addr::LOCALHOST,
                port: game_port,
            },
            CharacterEntry {
                name: "Mage Demo".to_owned(),
                world: "Rustonia".to_owned(),
                ip: Ipv4Addr::LOCALHOST,
                port: game_port,
            },
        ],
        premium_days: 90,
    };
    let enc = req.xtea_key.wrap_packet(&resp.encode());
    write_frame(&mut stream, &enc)?;
    Ok(())
}

fn demo_features() -> ProtocolFeatures {
    ProtocolFeatures {
        has_outfit_addons: false,
        has_stamina: false,
        has_charges_flag: false,
        has_adler32: false,
        aware_range: AwareRange::classic_772(),
    }
}

const PLAYER_ID: u32 = 0x1000_0001;
const NPC_ID: u32 = 0x1000_0002;
const MONSTER_ID: u32 = 0x1000_0003;
const NPC_POS: Position = Position::new(32002, 32001, 7);
const MONSTER_POS: Position = Position::new(31997, 32001, 7);

struct DemoItemMetaLookup;

impl ItemMetaLookup for DemoItemMetaLookup {
    fn has_extra_byte(&self, item_id: u16) -> bool {
        item_id == 3031 // Gold coin (stackable)
    }
}

struct DemoState {
    player_name: String,
    player_outfit: Outfit,
    player_pos: Position,
    player_dir: Direction,
    inventory: [Option<u16>; 10],
    backpack_open: bool,
    backpack_items: Vec<ItemStack>,
    scroll_text: String,
    hp: u16,
    hp_max: u16,
    mana: u16,
    mana_max: u16,
    exp: u32,
    speed: u16,
    chest_looted: bool,
    monster_alive: bool,
    monster_hp: u8,
    corpse_pos: Option<Position>,
    corpse_items: Vec<ItemStack>,
    respawn_at: Option<Instant>,
    fight_mode: u8,
    chase_mode: u8,
    safe_mode: u8,
    player_icons: u8,
    stmt_id: u32,
}

impl DemoState {
    fn new(char_name: &str) -> Self {
        let is_mage = char_name.eq_ignore_ascii_case("Mage Demo");
        let mut inventory = [None; 10];
        inventory[2] = Some(2854); // Slot 3: Backpack
        inventory[4] = Some(3412); // Slot 5: Right hand (Wooden Shield)
        inventory[5] = Some(2921); // Slot 6: Left hand (Lit Torch)
        Self {
            player_name: if is_mage {
                "Mage Demo".to_owned()
            } else {
                "Knight Demo".to_owned()
            },
            player_outfit: if is_mage {
                Outfit {
                    look_type: 130,
                    head: 95,
                    body: 86,
                    legs: 79,
                    feet: 114,
                    addons: 0,
                    look_type_ex: 0,
                }
            } else {
                Outfit {
                    look_type: 131,
                    head: 78,
                    body: 94,
                    legs: 114,
                    feet: 115,
                    addons: 0,
                    look_type_ex: 0,
                }
            },
            player_pos: Position::new(32000, 32000, 7),
            player_dir: Direction::South,
            inventory,
            backpack_open: false,
            backpack_items: vec![
                ItemStack::simple(3264),         // Sword
                ItemStack::simple(3003),         // Rope
                ItemStack { id: 3031, count_or_subtype: 42 }, // 42 Gold Coins (stackable extra byte)
                ItemStack::simple(3155),         // Sudden Death Rune (multi_use, no extra byte in 7.72)
                ItemStack::simple(2815),         // Readable scroll (writable)
                ItemStack::simple(3280),         // Fire Sword
            ],
            scroll_text: "Welcome to Rustonia 7.72!\nStairs UP at east courtyard lead to the Watchtower (z=6).\nSewer grate SW leads to the dungeon cellar (z=8).".to_owned(),
            hp: 460,
            hp_max: 500,
            mana: 185,
            mana_max: 240,
            exp: 1_450_000,
            speed: 340,
            chest_looted: false,
            monster_alive: true,
            monster_hp: 64,
            corpse_pos: None,
            corpse_items: Vec::new(),
            respawn_at: None,
            fight_mode: 1,
            chase_mode: 0,
            safe_mode: 1,
            player_icons: 0xC0, // Haste + Battle swords visible in states bar
            stmt_id: 2,
        }
    }
}

fn wall_id_at(dx: i32, dy: i32) -> Option<u16> {
    // Ground-floor support walls for the NE watchtower (`z=6` covers dx=1..=4, dy=-4..=-1),
    // leaving an open doorway at (3, -1) leading directly to the stairs at (3, -2).
    match (dx, dy) {
        (1, -3) | (1, -2) | (1, -1) => return Some(1270),
        (2, -1) => return Some(1271),
        _ => {}
    }
    if dx.abs() > 4 || dy.abs() > 4 {
        return None;
    }
    if dx.abs() != 4 && dy.abs() != 4 {
        return None;
    }
    if dx == 0 || dy == 0 {
        return None; // cardinal doorways
    }
    match (dx, dy) {
        (-4, -4) => Some(1272), // NW corner pillar joining N + W brick walls
        (4, 4) => Some(1274),   // SE L-corner joining E + S brick walls
        (4, -4) => Some(1271),  // NE corner horizontal meeting top of east wall
        (-4, 4) => Some(1270),  // SW corner vertical meeting left of south wall
        (_, -4) | (_, 4) => Some(1271), // North / South horizontal brick walls
        (-4, _) | (4, _) => Some(1270), // West / East vertical brick walls
        _ => None,
    }
}

fn pond_border_id_at(dx: i32, dy: i32) -> Option<u16> {
    match (dx, dy) {
        (7, 1) => Some(4676), // NW inner corner
        (8, 1) => Some(4668), // N bank
        (9, 1) => Some(4677), // NE inner corner
        (7, 2) => Some(4671), // W bank
        (9, 2) => Some(4669), // E bank
        (7, 3) => Some(4678), // SW inner corner
        (8, 3) => Some(4670), // S bank
        (9, 3) => Some(4679), // SE inner corner
        _ => None,
    }
}

fn statue_id_at(dx: i32, dy: i32) -> Option<u16> {
    match (dx, dy) {
        (-1, -3) | (-1, 3) => Some(2063), // flaming torch statue (left)
        (1, 3) => Some(2065),             // flaming torch statue (right)
        _ => None,
    }
}

fn tree_id_at(dx: i32, dy: i32) -> Option<u16> {
    match (dx, dy) {
        (-7, -3) => Some(3614),
        (8, -3) => Some(3617),
        (-7, 4) => Some(3621),
        (7, -6) => Some(3615),
        (-8, 1) => Some(3625),
        _ => None,
    }
}

fn is_pond_at(dx: i32, dy: i32) -> bool {
    (7..=9).contains(&dx) && (1..=3).contains(&dy)
}

fn is_demo_blocked(pos: Position, monster_alive: bool) -> bool {
    let dx = pos.x as i32 - 32000;
    let dy = pos.y as i32 - 32000;
    match pos.z {
        6 => !(1..=4).contains(&dx) || !(-4..=-1).contains(&dy) || dx == 1 || dx == 4 || dy == -4,
        7 => {
            if dx.abs() > 14 || dy.abs() > 14 {
                return true;
            }
            wall_id_at(dx, dy).is_some()
                || statue_id_at(dx, dy).is_some()
                || tree_id_at(dx, dy).is_some()
                || is_pond_at(dx, dy)
                || pos == NPC_POS
                || (monster_alive && pos == MONSTER_POS)
        }
        8 => !(-4..=0).contains(&dx) || !(0..=4).contains(&dy) || (dx == -1 && dy == 2),
        _ => true,
    }
}

fn floor_transition(pos: Position) -> Option<Position> {
    match (pos.x as i32 - 32000, pos.y as i32 - 32000, pos.z) {
        (3, -2, 7) => Some(Position::new(32003, 31997, 6)),
        (3, -1, 6) => Some(Position::new(32003, 31999, 7)),
        (-3, 2, 7) => Some(Position::new(31997, 32002, 8)),
        (-3, 1, 8) => Some(Position::new(31997, 32003, 7)),
        _ => None,
    }
}

fn write_demo_item(w: &mut PacketWriter, it: ItemStack) {
    w.write_u16(it.id);
    if it.id == 3031 {
        w.write_u8(it.count_or_subtype.max(1));
    }
}

fn build_demo_tile(pos: Position, st: &DemoState) -> Vec<MapThingData> {
    let mut things = Vec::new();
    let dx = pos.x as i32 - 32000;
    let dy = pos.y as i32 - 32000;

    match pos.z {
        6 => {
            if (1..=4).contains(&dx) && (-4..=-1).contains(&dy) {
                let ground_id = if dx == 3 && dy == -1 { 433 } else { 416 };
                things.push(MapThingData::Item(ItemStack::simple(ground_id)));
                if dx == 1 || dx == 4 || dy == -4 {
                    let wid = match (dx, dy) {
                        (1, -4) => 1272,
                        (_, -4) => 1271,
                        _ => 1270,
                    };
                    things.push(MapThingData::Item(ItemStack::simple(wid)));
                } else if dx == 2 && dy == -3 {
                    things.push(MapThingData::Item(ItemStack::simple(2063)));
                }
            }
        }
        7 => {
            let under_es_wall = ((dx == 4 && (-3..=4).contains(&dy))
                || (dy == 4 && (-3..=4).contains(&dx)))
                && dx != 0
                && dy != 0;
            let ground_id = if is_pond_at(dx, dy) {
                4608
            } else if under_es_wall {
                431
            } else if dx.abs() <= 3 && dy.abs() <= 3 {
                if dx.abs() == 3 || dy.abs() == 3 { 431 } else { 430 }
            } else if dx == 0 || dy == 0 {
                408
            } else {
                4526
            };
            things.push(MapThingData::Item(ItemStack::simple(ground_id)));

            if let Some(bid) = pond_border_id_at(dx, dy) {
                things.push(MapThingData::Item(ItemStack::simple(bid)));
            }
            if let Some(wid) = wall_id_at(dx, dy) {
                things.push(MapThingData::Item(ItemStack::simple(wid)));
            }
            if let Some(sid) = statue_id_at(dx, dy) {
                things.push(MapThingData::Item(ItemStack::simple(sid)));
            }
            if let Some(tid) = tree_id_at(dx, dy) {
                things.push(MapThingData::Item(ItemStack::simple(tid)));
            }
            if dx == 3 && dy == -2 {
                things.push(MapThingData::Item(ItemStack::simple(1947)));
            } else if dx == -3 && dy == 2 {
                things.push(MapThingData::Item(ItemStack::simple(435)));
            }
        }
        8 if (-5..=1).contains(&dx) && (-1..=5).contains(&dy) => {
            things.push(MapThingData::Item(ItemStack::simple(410)));
            if dx == -5 || dx == 1 || dy == -1 || dy == 5 {
                let wid = match (dx, dy) {
                    (-5, -1) => 1272,
                    (1, 5) => 1274,
                    (_, -1) | (_, 5) => 1271,
                    _ => 1270,
                };
                things.push(MapThingData::Item(ItemStack::simple(wid)));
            } else if (dx == -4 && dy == 0) || (dx == 0 && dy == 0) || (dx == -2 && dy == 4) {
                things.push(MapThingData::Item(ItemStack::simple(2063)));
            } else if dx == -3 && dy == 1 {
                things.push(MapThingData::Item(ItemStack::simple(1947)));
            } else if dx == -1 && dy == 2 {
                things.push(MapThingData::Item(ItemStack::simple(2478)));
            }
        }
        _ => {}
    }

    if things.is_empty() {
        return things;
    }

    if pos == st.player_pos {
        let hp_pct = ((st.hp as u32 * 100) / st.hp_max.max(1) as u32).clamp(0, 100) as u8;
        things.push(MapThingData::Creature(CreatureData::Unknown {
            remove_id: 0,
            id: PLAYER_ID,
            name: st.player_name.clone(),
            health_percent: hp_pct,
            direction: st.player_dir,
            outfit: st.player_outfit,
            light_level: 3,
            light_color: 215,
            speed: st.speed,
            skull: 0,
            party: 4, // Leader shield on Guide Alaric
        }));
    }
    if pos == NPC_POS {
        things.push(MapThingData::Creature(CreatureData::Unknown {
            remove_id: 0,
            id: NPC_ID,
            name: "Guide Alaric".to_owned(),
            health_percent: 100,
            direction: Direction::West,
            outfit: Outfit {
                look_type: 128,
                head: 38,
                body: 79,
                legs: 57,
                feet: 76,
                addons: 0,
                look_type_ex: 0,
            },
            light_level: 0,
            light_color: 0,
            speed: 180,
            skull: 0,
            party: 0,
        }));
    }
    if st.monster_alive && pos == MONSTER_POS {
        things.push(MapThingData::Creature(CreatureData::Unknown {
            remove_id: 0,
            id: MONSTER_ID,
            name: "Watchman".to_owned(),
            health_percent: st.monster_hp,
            direction: Direction::East,
            outfit: Outfit {
                look_type: 129,
                head: 114,
                body: 88,
                legs: 114,
                feet: 77,
                addons: 0,
                look_type_ex: 0,
            },
            light_level: 0,
            light_color: 0,
            speed: 190,
            skull: 3, // White skull on Watchman
            party: 0,
        }));
    }

    // Common items follow creatures in 7.72 wire order (`AddObject` `0x4b88f0`).
    if st.corpse_pos == Some(pos) {
        things.push(MapThingData::Item(ItemStack::simple(4240)));
    }

    things
}

fn player_stack_pos(st: &DemoState) -> u8 {
    build_demo_tile(st.player_pos, st)
        .iter()
        .position(|t| matches!(t, MapThingData::Creature(CreatureData::Unknown { id: PLAYER_ID, .. })))
        .unwrap_or(1) as u8
}

#[allow(clippy::too_many_arguments)]
fn build_slice_tiles(
    center: Position,
    range: AwareRange,
    i0: i32,
    i1: i32,
    j0: i32,
    j1: i32,
    st: &DemoState,
) -> Vec<Vec<MapThingData>> {
    let x0 = center.x as i32 - range.left;
    let y0 = center.y as i32 - range.top;
    let mut out = Vec::new();
    for fz in visible_floors(center.z) {
        let dz = center.z as i32 - fz as i32;
        for i in i0..i1 {
            for j in j0..j1 {
                let p = Position {
                    x: (x0 + i + dz) as u16,
                    y: (y0 + j + dz) as u16,
                    z: fz,
                };
                out.push(build_demo_tile(p, st));
            }
        }
    }
    out
}

fn send_enc(stream: &mut TcpStream, key: &XteaKey, payload: &[u8]) -> Result<(), ProtocolError> {
    let enc = key.wrap_packet(payload);
    write_frame(stream, &enc)
}

#[allow(clippy::too_many_arguments)]
fn append_step(
    w: &mut PacketWriter,
    st: &mut DemoState,
    dx: i32,
    dy: i32,
    slice_op: u8,
    range: AwareRange,
    features: ProtocolFeatures,
    meta: &dyn ItemMetaLookup,
) -> bool {
    let (dir, facing) = match slice_op {
        0x65 => (0u8, Direction::North),
        0x66 => (1, Direction::East),
        0x67 => (2, Direction::South),
        _ => (3, Direction::West),
    };
    st.player_dir = facing;
    let old_pos = st.player_pos;
    let new_pos = old_pos.offset(dx, dy);
    if is_demo_blocked(new_pos, st.monster_alive) {
        w.write_u8(0xB5);
        w.write_u8(dir);
        w.write_u8(0xB4);
        w.write_u8(23);
        w.write_string("Sorry, not possible.");
        return false;
    }
    let old_stack_pos = player_stack_pos(st);
    if let Some(dest) = floor_transition(new_pos) {
        st.player_pos = dest;
        w.write_u8(0x64);
        w.write_position(dest);
        let tiles = build_slice_tiles(
            dest,
            range,
            0,
            range.width() as i32,
            0,
            range.height() as i32,
            st,
        );
        write_map_area(w, &tiles, features, meta);
        w.write_u8(0x82);
        w.write_u8(if dest.z >= 8 { 0 } else { 110 });
        w.write_u8(215);
        return true;
    }
    let (i0, i1, j0, j1) = match slice_op {
        0x65 => (0, range.width() as i32, 0, 1),
        0x66 => (
            range.width() as i32 - 1,
            range.width() as i32,
            0,
            range.height() as i32,
        ),
        0x67 => (0, range.width() as i32, range.height() as i32 - 1, range.height() as i32),
        _ => (0, 1, 0, range.height() as i32),
    };
    st.player_pos = new_pos;

    w.write_u8(0x6D);
    w.write_position(old_pos);
    w.write_u8(old_stack_pos);
    w.write_position(new_pos);

    w.write_u8(slice_op);
    let slice_tiles = build_slice_tiles(new_pos, range, i0, i1, j0, j1, st);
    write_map_area(w, &slice_tiles, features, meta);
    true
}

fn write_player_stats(w: &mut PacketWriter, st: &DemoState) {
    w.write_u8(0xA0);
    w.write_u16(st.hp);
    w.write_u16(st.hp_max);
    w.write_u16(620);
    w.write_u32(st.exp);
    w.write_u16(42);
    w.write_u8(65);
    w.write_u16(st.mana);
    w.write_u16(st.mana_max);
    w.write_u8(5);
    w.write_u8(40);
    w.write_u8(100);
}

fn write_update_tile(
    w: &mut PacketWriter,
    pos: Position,
    st: &DemoState,
    features: ProtocolFeatures,
    meta: &dyn ItemMetaLookup,
) {
    w.write_u8(0x69);
    w.write_position(pos);
    let tile = build_demo_tile(pos, st);
    write_map_area(w, &[tile], features, meta);
}

fn write_open_backpack(w: &mut PacketWriter, st: &DemoState) {
    w.write_u8(0x6E);
    w.write_u8(0); // cid 0
    w.write_u16(2854);
    w.write_string("Backpack");
    w.write_u8(20);
    w.write_u8(0); // no parent
    w.write_u8(st.backpack_items.len() as u8);
    for it in &st.backpack_items {
        write_demo_item(w, *it);
    }
}

fn write_open_corpse(w: &mut PacketWriter, st: &DemoState) {
    w.write_u8(0x6E);
    w.write_u8(1); // cid 1
    w.write_u16(4240);
    w.write_string("Dead Human");
    w.write_u8(10);
    w.write_u8(0);
    w.write_u8(st.corpse_items.len() as u8);
    for it in &st.corpse_items {
        write_demo_item(w, *it);
    }
}

fn apply_damage_to_watchman(
    resp: &mut PacketWriter,
    st: &mut DemoState,
    dmg: u8,
    counterattack: bool,
    features: ProtocolFeatures,
    meta: &dyn ItemMetaLookup,
) {
    if !st.monster_alive {
        return;
    }
    if st.monster_hp <= dmg {
        st.monster_alive = false;
        st.monster_hp = 0;
        st.corpse_pos = Some(MONSTER_POS);
        st.corpse_items = vec![
            ItemStack { id: 3031, count_or_subtype: 25 },
            ItemStack::simple(3160),
        ];
        st.respawn_at = Some(Instant::now() + Duration::from_secs(10));
        st.exp += 150;
        resp.write_u8(0x8C);
        resp.write_u32(MONSTER_ID);
        resp.write_u8(0);
        resp.write_u8(0xA3);
        write_update_tile(resp, MONSTER_POS, st, features, meta);
        write_player_stats(resp, st);
        resp.write_u8(0xB4);
        resp.write_u8(22);
        resp.write_string("You gained 150 experience points.");
        resp.write_u8(0xB4);
        resp.write_u8(21);
        resp.write_string("Loot of a watchman: 25 gold coins, an ultimate healing rune.");
    } else {
        st.monster_hp -= dmg;
        resp.write_u8(0x8C);
        resp.write_u32(MONSTER_ID);
        resp.write_u8(st.monster_hp);
        if counterattack && st.hp > 0 {
            let retal = 18u16;
            st.hp = st.hp.saturating_sub(retal);
            resp.write_u8(0x83);
            resp.write_position(st.player_pos);
            resp.write_u8(1);
            resp.write_u8(0x84);
            resp.write_position(st.player_pos);
            resp.write_u8(180);
            resp.write_string("-18");
            write_player_stats(resp, st);
            if st.hp == 0 {
                resp.write_u8(0xA3);
                resp.write_u8(0xB4);
                resp.write_u8(23);
                resp.write_string("You are dead.");
            }
        }
    }
}

fn describe_item(id: u16) -> &'static str {
    match id {
        102 | 4526 => "grass",
        103 | 104 | 408 => "stone paving",
        410 => "dark stone floor",
        416 => "light stone paving",
        430 | 431 => "temple stone floor",
        1270 | 1271 | 1272 | 1274 => "a brick wall",
        1083 | 1112 | 1113 | 1114 | 1116 => "a stone wall",
        2063 | 2065 => "a lit statue brazier",
        2478 => "a treasure chest",
        2854 => "a backpack (Vol:20)",
        2920 => "a torch",
        2921 => "a lit torch",
        3003 => "a rope",
        3264 => "a sword (Atk:14 Def:12)",
        3280 => "a fire sword (Atk:35 Def:20)",
        3366 => "a magic plate armor (Arm:17)",
        3412 => "a wooden shield (Def:14)",
        3608 | 3614 | 3615 | 3617 | 3621 | 3625 => "a tree",
        433 | 435 => "a trapdoor",
        1946 | 1947 | 1950 => "stone stairs",
        2346 => "a wooden chair",
        2815 => "a parchment scroll",
        3031 => "gold coins",
        3155 => "a sudden death rune",
        3160 => "an ultimate healing rune",
        4240 => "a dead human",
        4608 => "shallow water",
        4668..=4679 => "a grassy shoreline",
        _ => "an object",
    }
}

fn handle_game_conn(
    mut stream: TcpStream,
    rsa: &RsaPrivateKey,
    login_mode: GameLoginMode,
    shutdown: &AtomicBool,
) -> Result<(), ProtocolError> {
    stream.set_nonblocking(false)?;
    stream.set_read_timeout(Some(Duration::from_millis(250)))?;
    let raw = read_frame(&mut stream)?;
    let req = GameLoginRequest::decode(&raw, rsa, login_mode)?;
    let key = req.xtea_key;
    let features = demo_features();
    let range = features.aware_range;
    let meta: &dyn ItemMetaLookup = &DemoItemMetaLookup;

    let mut st = DemoState::new(&req.character_name);

    // Send initial world snapshot packet.
    let mut w = PacketWriter::with_capacity(1024);
    w.write_u8(0x0A);
    w.write_u32(PLAYER_ID);
    w.write_u16(50);
    w.write_u8(1);

    w.write_u8(0x64);
    w.write_position(st.player_pos);
    let tiles = build_slice_tiles(
        st.player_pos,
        range,
        0,
        range.width() as i32,
        0,
        range.height() as i32,
        &st,
    );
    write_map_area(&mut w, &tiles, features, meta);

    // 0xA0 PlayerStats
    write_player_stats(&mut w, &st);

    // 0xA1 PlayerSkills
    w.write_u8(0xA1);
    for (lvl, pct) in [(18, 22), (35, 10), (74, 81), (20, 5), (15, 0), (72, 44), (31, 60)] {
        w.write_u8(lvl);
        w.write_u8(pct);
    }

    // 0x78 Inventory slots
    for (i, item) in st.inventory.iter().enumerate() {
        if let Some(id) = item {
            w.write_u8(0x78);
            w.write_u8((i + 1) as u8);
            w.write_u16(*id);
        }
    }

    // 0x82 WorldLight (dusk ambiance so torches glow clearly)
    w.write_u8(0x82);
    w.write_u8(110);
    w.write_u8(215);

    // 0xA2 PlayerIcons (Haste + Battle swords)
    w.write_u8(0xA2);
    w.write_u8(st.player_icons);

    // 0xD2 VIP list entries
    w.write_u8(0xD2);
    w.write_u32(NPC_ID);
    w.write_string("Guide Alaric");
    w.write_u8(1);
    w.write_u8(0xD2);
    w.write_u32(MONSTER_ID);
    w.write_string("Watchman");
    w.write_u8(0);

    // 0xB4 Server message + 0xAA Welcome Talk
    w.write_u8(0xB4);
    w.write_u8(22);
    w.write_string("Connected to local 7.72 demo server (RSA-1024 + XTEA).");

    w.write_u8(0xAA);
    w.write_u32(1);
    w.write_string("Guide Alaric");
    w.write_u8(1);
    w.write_position(NPC_POS);
    w.write_string("Hail, adventurer! Click to walk, attack Watchman, or right-click Backpack.");

    send_enc(&mut stream, &key, w.as_slice())?;

    let mut last_tick = Instant::now();
    while !shutdown.load(Ordering::Relaxed) {
        if last_tick.elapsed() >= Duration::from_secs(2) {
            last_tick = Instant::now();
            let mut tick_w = PacketWriter::with_capacity(64);
            if st.hp > 0 && (st.hp < st.hp_max || st.mana < st.mana_max) {
                st.hp = (st.hp + 5).min(st.hp_max);
                st.mana = (st.mana + 10).min(st.mana_max);
                write_player_stats(&mut tick_w, &st);
            }
            if let Some(ra) = st.respawn_at
                && Instant::now() >= ra
            {
                st.respawn_at = None;
                st.monster_alive = true;
                st.monster_hp = 100;
                st.corpse_pos = None;
                st.corpse_items.clear();
                write_update_tile(&mut tick_w, MONSTER_POS, &st, features, meta);
                tick_w.write_u8(0x8C);
                tick_w.write_u32(MONSTER_ID);
                tick_w.write_u8(100);
            }
            if !tick_w.as_slice().is_empty() {
                let _ = send_enc(&mut stream, &key, tick_w.as_slice());
            }
        }
        let enc_req = match read_frame(&mut stream) {
            Ok(b) => b,
            Err(ProtocolError::Io(e))
                if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) =>
            {
                continue;
            }
            Err(_) => break,
        };
        let payload = key.unwrap_packet(&enc_req)?;
        let mut r = PacketReader::new(&payload);
        let op = r.read_u8()?;

        match op {
            0x14 => break,
            0x1E => send_enc(&mut stream, &key, &[0x1E])?,
            0x64 => {
                // AutoWalk: u8 count + [u8; count] (1=E,2=NE,3=N,4=NW,5=W,6=SW,7=S,8=SE)
                let count = r.read_u8()? as usize;
                let steps = r.read_bytes(count, "AutoWalk steps")?.to_vec();
                let mut resp = PacketWriter::with_capacity(512);
                for code in steps.into_iter().take(16) {
                    let ok = match code {
                        1 => append_step(&mut resp, &mut st, 1, 0, 0x66, range, features, meta),
                        3 => append_step(&mut resp, &mut st, 0, -1, 0x65, range, features, meta),
                        5 => append_step(&mut resp, &mut st, -1, 0, 0x68, range, features, meta),
                        7 => append_step(&mut resp, &mut st, 0, 1, 0x67, range, features, meta),
                        2 => {
                            append_step(&mut resp, &mut st, 1, 0, 0x66, range, features, meta)
                                && append_step(&mut resp, &mut st, 0, -1, 0x65, range, features, meta)
                        }
                        4 => {
                            append_step(&mut resp, &mut st, -1, 0, 0x68, range, features, meta)
                                && append_step(&mut resp, &mut st, 0, -1, 0x65, range, features, meta)
                        }
                        6 => {
                            append_step(&mut resp, &mut st, -1, 0, 0x68, range, features, meta)
                                && append_step(&mut resp, &mut st, 0, 1, 0x67, range, features, meta)
                        }
                        8 => {
                            append_step(&mut resp, &mut st, 1, 0, 0x66, range, features, meta)
                                && append_step(&mut resp, &mut st, 0, 1, 0x67, range, features, meta)
                        }
                        _ => true,
                    };
                    if !ok {
                        break;
                    }
                }
                if !resp.as_slice().is_empty() {
                    send_enc(&mut stream, &key, resp.as_slice())?;
                }
            }
            0x65..=0x68 => {
                let (dx, dy) = match op {
                    0x65 => (0, -1),
                    0x66 => (1, 0),
                    0x67 => (0, 1),
                    _ => (-1, 0),
                };
                let mut resp = PacketWriter::with_capacity(512);
                let _ = append_step(&mut resp, &mut st, dx, dy, op, range, features, meta);
                send_enc(&mut stream, &key, resp.as_slice())?;
            }
            0x6A..=0x6D => {
                let diag = match op {
                    0x6A => ((1, 0, 0x66), (0, -1, 0x65)),
                    0x6B => ((1, 0, 0x66), (0, 1, 0x67)),
                    0x6C => ((-1, 0, 0x68), (0, 1, 0x67)),
                    _ => ((-1, 0, 0x68), (0, -1, 0x65)),
                };
                let mut resp = PacketWriter::with_capacity(512);
                let target = st.player_pos.offset(diag.0.0 + diag.1.0, diag.0.1 + diag.1.1);
                if is_demo_blocked(target, st.monster_alive) {
                    resp.write_u8(0xB5);
                    resp.write_u8(diag.1.2 - 0x65);
                    resp.write_u8(0xB4);
                    resp.write_u8(23);
                    resp.write_string("Sorry, not possible.");
                } else if append_step(&mut resp, &mut st, diag.0.0, diag.0.1, diag.0.2, range, features, meta) {
                    let _ = append_step(&mut resp, &mut st, diag.1.0, diag.1.1, diag.1.2, range, features, meta);
                }
                send_enc(&mut stream, &key, resp.as_slice())?;
            }
            0x6F..=0x72 => {
                let dir = op - 0x6F;
                st.player_dir = match dir {
                    0 => Direction::North,
                    1 => Direction::East,
                    2 => Direction::South,
                    _ => Direction::West,
                };
                let sp = player_stack_pos(&st);
                let mut resp = PacketWriter::with_capacity(16);
                resp.write_u8(0x6B);
                resp.write_position(st.player_pos);
                resp.write_u8(sp);
                resp.write_u16(0x0063);
                resp.write_u32(PLAYER_ID);
                resp.write_u8(dir);
                send_enc(&mut stream, &key, resp.as_slice())?;
            }
            0x78 => {
                // MoveItem: support moving between containers (cid=0 Backpack, cid=1 Dead Human) and inventory slots 1..=10
                let from = r.read_position()?;
                let item_id = r.read_u16()?;
                let _stack_pos = r.read_u8()?;
                let to = r.read_position()?;
                let _count = r.read_u8()?;
                let mut resp = PacketWriter::with_capacity(64);
                if from.x == 0xFFFF && (0x40..=0x4F).contains(&from.y) {
                    let from_cid = (from.y - 0x40) as u8;
                    let slot = from.z as usize;
                    let moved = if from_cid == 0 && slot < st.backpack_items.len() {
                        Some(st.backpack_items.remove(slot))
                    } else if from_cid == 1 && slot < st.corpse_items.len() {
                        Some(st.corpse_items.remove(slot))
                    } else {
                        None
                    };
                    if let Some(moved) = moved {
                        resp.write_u8(0x72);
                        resp.write_u8(from_cid);
                        resp.write_u8(slot as u8);
                        if to.x == 0xFFFF && (1..=10).contains(&to.y) {
                            let eq_idx = (to.y - 1) as usize;
                            if let Some(prev) = st.inventory[eq_idx].replace(moved.id) {
                                let prev_it = ItemStack::simple(prev);
                                st.backpack_items.insert(0, prev_it);
                                resp.write_u8(0x70);
                                resp.write_u8(0);
                                write_demo_item(&mut resp, prev_it);
                            }
                            resp.write_u8(0x78);
                            resp.write_u8(to.y as u8);
                            write_demo_item(&mut resp, moved);
                        } else if to.x == 0xFFFF && to.y == 0x40 {
                            st.backpack_items.insert(0, moved);
                            resp.write_u8(0x70);
                            resp.write_u8(0);
                            write_demo_item(&mut resp, moved);
                        } else {
                            resp.write_u8(0xB4);
                            resp.write_u8(21);
                            resp.write_string(&format!("Dropped {}.", describe_item(moved.id)));
                        }
                    }
                } else if from.x == 0xFFFF && (1..=10).contains(&from.y) && to.x == 0xFFFF && (0x40..=0x4F).contains(&to.y) {
                    let eq_idx = (from.y - 1) as usize;
                    if let Some(moved) = st.inventory[eq_idx].take() {
                        let it = ItemStack::simple(moved);
                        st.backpack_items.insert(0, it);
                        resp.write_u8(0x79);
                        resp.write_u8(from.y as u8);
                        resp.write_u8(0x70);
                        resp.write_u8(0);
                        write_demo_item(&mut resp, it);
                    }
                } else {
                    resp.write_u8(0xB4);
                    resp.write_u8(21);
                    resp.write_string(&format!("Moved {}.", describe_item(item_id)));
                }
                if !resp.as_slice().is_empty() {
                    send_enc(&mut stream, &key, resp.as_slice())?;
                }
            }
            0x82 => {
                // UseItem
                let pos = r.read_position()?;
                let item_id = r.read_u16()?;
                let _stack_pos = r.read_u8()?;
                let _idx = r.read_u8()?;
                let mut resp = PacketWriter::with_capacity(96);
                if item_id == 2854 {
                    st.backpack_open = true;
                    write_open_backpack(&mut resp, &st);
                } else if item_id == 4240 {
                    write_open_corpse(&mut resp, &st);
                } else if item_id == 2478 {
                    if !st.chest_looted {
                        st.chest_looted = true;
                        let mpa = ItemStack::simple(3366);
                        st.backpack_items.push(mpa);
                        if st.backpack_open {
                            resp.write_u8(0x70);
                            resp.write_u8(0);
                            write_demo_item(&mut resp, mpa);
                        }
                        resp.write_u8(0x83);
                        resp.write_position(pos);
                        resp.write_u8(12);
                        resp.write_u8(0xB4);
                        resp.write_u8(22);
                        resp.write_string("You have found a magic plate armor.");
                    } else {
                        resp.write_u8(0xB4);
                        resp.write_u8(21);
                        resp.write_string("The chest is empty.");
                    }
                } else if item_id == 2815 {
                    resp.write_u8(0x96);
                    resp.write_u32(101);
                    resp.write_u16(2815);
                    resp.write_u16(512);
                    resp.write_string(&st.scroll_text);
                    resp.write_string("Guide Alaric");
                } else if item_id == 2921 || item_id == 2920 {
                    let new_id = if item_id == 2921 { 2920 } else { 2921 };
                    if pos.x == 0xFFFF && (1..=10).contains(&pos.y) {
                        st.inventory[(pos.y - 1) as usize] = Some(new_id);
                        resp.write_u8(0x78);
                        resp.write_u8(pos.y as u8);
                        resp.write_u16(new_id);
                    }
                    resp.write_u8(0xB4);
                    resp.write_u8(21);
                    resp.write_string(if new_id == 2921 {
                        "You light the torch."
                    } else {
                        "You extinguish the torch."
                    });
                } else {
                    resp.write_u8(0xB4);
                    resp.write_u8(21);
                    resp.write_string(&format!("You used {}.", describe_item(item_id)));
                }
                send_enc(&mut stream, &key, resp.as_slice())?;
            }
            0x87 => {
                let cid = r.read_u8()?;
                if cid == 0 {
                    st.backpack_open = false;
                }
                send_enc(&mut stream, &key, &[0x6F, cid])?;
            }
            0x8C => {
                let look_pos = r.read_position()?;
                let _item_id = r.read_u16()?;
                let _stack_pos = r.read_u8()?;
                let desc = if look_pos == MONSTER_POS {
                    format!("You see Watchman (HP {}%).", st.monster_hp)
                } else if look_pos == NPC_POS {
                    "You see Guide Alaric. He smiles knowingly.".to_owned()
                } else if look_pos == st.player_pos {
                    "You see yourself. You are a knight.".to_owned()
                } else if look_pos.x == 0xFFFF && (1..=10).contains(&look_pos.y) {
                    if let Some(id) = st.inventory[(look_pos.y - 1) as usize] {
                        format!("You see {}.", describe_item(id))
                    } else {
                        "Nothing here.".to_owned()
                    }
                } else {
                    let tile = build_demo_tile(look_pos, &st);
                    let top_desc = tile
                        .iter()
                        .rev()
                        .find_map(|t| match t {
                            MapThingData::Item(it) => Some(describe_item(it.id)),
                            _ => None,
                        })
                        .unwrap_or("nothing");
                    format!("You see {} at ({}, {}, {}).", top_desc, look_pos.x, look_pos.y, look_pos.z)
                };
                let mut resp = PacketWriter::with_capacity(96);
                resp.write_u8(0xB4);
                resp.write_u8(21);
                resp.write_string(&desc);
                send_enc(&mut stream, &key, resp.as_slice())?;
            }
            0x7D => {
                let _pos = r.read_position()?;
                let item_id = r.read_u16()?;
                let _sp = r.read_u8()?;
                let _pid = r.read_u32()?;
                let mut resp = PacketWriter::with_capacity(96);
                resp.write_u8(0x7D);
                resp.write_string(&st.player_name);
                resp.write_u8(1);
                write_demo_item(&mut resp, ItemStack::simple(item_id));
                resp.write_u8(0x7E);
                resp.write_string("Guide Alaric");
                resp.write_u8(1);
                write_demo_item(&mut resp, ItemStack::simple(3280));
                send_enc(&mut stream, &key, resp.as_slice())?;
            }
            0x7F | 0x80 => {
                let mut resp = PacketWriter::with_capacity(64);
                resp.write_u8(0x7F);
                resp.write_u8(0xB4);
                resp.write_u8(22);
                resp.write_string(if op == 0x7F {
                    "Trade accepted!"
                } else {
                    "Trade cancelled."
                });
                send_enc(&mut stream, &key, resp.as_slice())?;
            }
            0x83 | 0x84 => {
                let _from = r.read_position()?;
                let item_id = r.read_u16()?;
                let _sp = r.read_u8()?;
                let target_pos = if op == 0x83 {
                    let tp = r.read_position()?;
                    let _ = r.read_u16()?;
                    let _ = r.read_u8()?;
                    tp
                } else {
                    let tid = r.read_u32()?;
                    if tid == NPC_ID { NPC_POS } else { MONSTER_POS }
                };
                let mut resp = PacketWriter::with_capacity(128);
                if item_id == 3155 {
                    resp.write_u8(0x85);
                    resp.write_position(st.player_pos);
                    resp.write_position(target_pos);
                    resp.write_u8(10);
                    resp.write_u8(0x83);
                    resp.write_position(target_pos);
                    resp.write_u8(17);
                    resp.write_u8(0x84);
                    resp.write_position(target_pos);
                    resp.write_u8(180);
                    resp.write_string("-84");
                    if target_pos == MONSTER_POS {
                        apply_damage_to_watchman(&mut resp, &mut st, 84, false, features, meta);
                    }
                } else if item_id == 3160 {
                    st.hp = st.hp_max;
                    write_player_stats(&mut resp, &st);
                    resp.write_u8(0x83);
                    resp.write_position(st.player_pos);
                    resp.write_u8(12);
                    resp.write_u8(0x84);
                    resp.write_position(st.player_pos);
                    resp.write_u8(30);
                    resp.write_string("+FULL");
                } else {
                    resp.write_u8(0xB4);
                    resp.write_u8(21);
                    resp.write_string(&format!("You used {} on target.", describe_item(item_id)));
                }
                send_enc(&mut stream, &key, resp.as_slice())?;
            }
            0x85 => {
                let _pos = r.read_position()?;
                let item_id = r.read_u16()?;
                let mut resp = PacketWriter::with_capacity(64);
                resp.write_u8(0xB4);
                resp.write_u8(21);
                resp.write_string(&format!("You rotated {}.", describe_item(item_id)));
                send_enc(&mut stream, &key, resp.as_slice())?;
            }
            0x89 => {
                let _wid = r.read_u32()?;
                st.scroll_text = r.read_string()?;
                let mut resp = PacketWriter::with_capacity(64);
                resp.write_u8(0xB4);
                resp.write_u8(22);
                resp.write_string("Scroll text saved.");
                send_enc(&mut stream, &key, resp.as_slice())?;
            }
            0x96 => {
                let mode = r.read_u8()?;
                let channel = if matches!(mode, 5 | 7 | 10 | 12 | 14) {
                    Some(r.read_u16()?)
                } else {
                    None
                };
                let target = if matches!(mode, 4 | 6) {
                    Some(r.read_string()?)
                } else {
                    None
                };
                let text = r.read_string()?;
                let lower = text.trim().to_ascii_lowercase();
                let mut resp = PacketWriter::with_capacity(256);
                if lower == "/respawn" {
                    st.player_pos = Position::new(32000, 32000, 7);
                    st.hp = st.hp_max;
                    st.mana = st.mana_max;
                    resp.write_u8(0x64);
                    resp.write_position(st.player_pos);
                    let tiles = build_slice_tiles(
                        st.player_pos,
                        range,
                        0,
                        range.width() as i32,
                        0,
                        range.height() as i32,
                        &st,
                    );
                    write_map_area(&mut resp, &tiles, features, meta);
                    write_player_stats(&mut resp, &st);
                    resp.write_u8(0x83);
                    resp.write_position(st.player_pos);
                    resp.write_u8(12);
                    resp.write_u8(0xB4);
                    resp.write_u8(22);
                    resp.write_string("Respawned at temple.");
                    send_enc(&mut stream, &key, resp.as_slice())?;
                    continue;
                }
                resp.write_u8(0xAA);
                resp.write_u32(st.stmt_id);
                st.stmt_id += 1;
                resp.write_string(&st.player_name);
                if let Some(ch) = channel {
                    resp.write_u8(5);
                    resp.write_u16(ch);
                } else if target.is_some() {
                    resp.write_u8(4);
                } else {
                    resp.write_u8(mode);
                    resp.write_position(st.player_pos);
                }
                resp.write_string(&text);

                // Spells with mana checks
                let dist_npc = ((st.player_pos.x as i32 - NPC_POS.x as i32).abs())
                    .max((st.player_pos.y as i32 - NPC_POS.y as i32).abs());
                let dist_mon = ((st.player_pos.x as i32 - MONSTER_POS.x as i32).abs())
                    .max((st.player_pos.y as i32 - MONSTER_POS.y as i32).abs());
                match lower.as_str() {
                    "exura" => {
                        if st.mana < 25 {
                            resp.write_u8(0xB4);
                            resp.write_u8(23);
                            resp.write_string("You do not have enough mana.");
                        } else {
                            st.mana -= 25;
                            st.hp = (st.hp + 60).min(st.hp_max);
                            write_player_stats(&mut resp, &st);
                            resp.write_u8(0x83);
                            resp.write_position(st.player_pos);
                            resp.write_u8(12);
                            resp.write_u8(0x84);
                            resp.write_position(st.player_pos);
                            resp.write_u8(30);
                            resp.write_string("+60");
                        }
                    }
                    "exura vita" => {
                        if st.mana < 80 {
                            resp.write_u8(0xB4);
                            resp.write_u8(23);
                            resp.write_string("You do not have enough mana.");
                        } else {
                            st.mana -= 80;
                            st.hp = st.hp_max;
                            write_player_stats(&mut resp, &st);
                            resp.write_u8(0x83);
                            resp.write_position(st.player_pos);
                            resp.write_u8(12);
                            resp.write_u8(0x84);
                            resp.write_position(st.player_pos);
                            resp.write_u8(30);
                            resp.write_string("+FULL");
                        }
                    }
                    "utani hur" => {
                        if st.mana < 60 {
                            resp.write_u8(0xB4);
                            resp.write_u8(23);
                            resp.write_string("You do not have enough mana.");
                        } else {
                            st.mana -= 60;
                            st.speed = 300;
                            st.player_icons |= 0x40;
                            write_player_stats(&mut resp, &st);
                            resp.write_u8(0x8F);
                            resp.write_u32(PLAYER_ID);
                            resp.write_u16(st.speed);
                            resp.write_u8(0xA2);
                            resp.write_u8(st.player_icons);
                            resp.write_u8(0x83);
                            resp.write_position(st.player_pos);
                            resp.write_u8(14);
                        }
                    }
                    "utevo lux" => {
                        if st.mana < 20 {
                            resp.write_u8(0xB4);
                            resp.write_u8(23);
                            resp.write_string("You do not have enough mana.");
                        } else {
                            st.mana -= 20;
                            write_player_stats(&mut resp, &st);
                            resp.write_u8(0x8D);
                            resp.write_u32(PLAYER_ID);
                            resp.write_u8(6);
                            resp.write_u8(215);
                            resp.write_u8(0x83);
                            resp.write_position(st.player_pos);
                            resp.write_u8(12);
                        }
                    }
                    "exori" => {
                        if st.mana < 120 {
                            resp.write_u8(0xB4);
                            resp.write_u8(23);
                            resp.write_string("You do not have enough mana.");
                        } else {
                            st.mana -= 120;
                            write_player_stats(&mut resp, &st);
                            resp.write_u8(0x83);
                            resp.write_position(st.player_pos);
                            resp.write_u8(4);
                            if st.monster_alive && st.player_pos.z == 7 && dist_mon <= 2 {
                                resp.write_u8(0x84);
                                resp.write_position(MONSTER_POS);
                                resp.write_u8(180);
                                resp.write_string("-35");
                                apply_damage_to_watchman(&mut resp, &mut st, 35, false, features, meta);
                            }
                        }
                    }
                    "exevo flam hur" => {
                        if st.mana < 25 {
                            resp.write_u8(0xB4);
                            resp.write_u8(23);
                            resp.write_string("You do not have enough mana.");
                        } else {
                            st.mana -= 25;
                            write_player_stats(&mut resp, &st);
                            resp.write_u8(0x83);
                            resp.write_position(MONSTER_POS);
                            resp.write_u8(6);
                            if st.monster_alive && st.player_pos.z == 7 {
                                resp.write_u8(0x84);
                                resp.write_position(MONSTER_POS);
                                resp.write_u8(198);
                                resp.write_string("-28");
                                apply_damage_to_watchman(&mut resp, &mut st, 28, false, features, meta);
                            }
                        }
                    }
                    _ => {}
                }

                // NPC dialog tree for Guide Alaric
                if st.player_pos.z == 7 && dist_npc <= 5 && channel.is_none() && target.is_none() {
                    let npc_reply = match lower.as_str() {
                        "hi" | "hello" => Some(format!(
                            "Greetings, {}! Ask me about a quest, heal, trade, or say bye.",
                            st.player_name
                        )),
                        "quest" | "mission" => Some(
                            "Descend the SW sewer grate to find the treasure chest in the cellar (z=8).".to_owned(),
                        ),
                        "heal" => {
                            st.hp = st.hp_max;
                            st.mana = st.mana_max;
                            write_player_stats(&mut resp, &st);
                            resp.write_u8(0x83);
                            resp.write_position(st.player_pos);
                            resp.write_u8(12);
                            Some("Be healed, brave adventurer.".to_owned())
                        }
                        "trade" => {
                            resp.write_u8(0x7E);
                            resp.write_string("Guide Alaric");
                            resp.write_u8(1);
                            write_demo_item(&mut resp, ItemStack::simple(3280));
                            Some("Here is my finest blade.".to_owned())
                        }
                        "bye" => Some(format!("Farewell, {}.", st.player_name)),
                        _ => None,
                    };
                    if let Some(reply) = npc_reply {
                        resp.write_u8(0xAA);
                        resp.write_u32(st.stmt_id);
                        st.stmt_id += 1;
                        resp.write_string("Guide Alaric");
                        resp.write_u8(1);
                        resp.write_position(NPC_POS);
                        resp.write_string(&reply);
                    }
                }
                send_enc(&mut stream, &key, resp.as_slice())?;
            }
            0x97 => {
                let mut resp = PacketWriter::with_capacity(96);
                resp.write_u8(0xAB);
                resp.write_u8(3);
                for (cid, name) in [(5u16, "Game-Chat"), (6, "Trade"), (7, "Help")] {
                    resp.write_u16(cid);
                    resp.write_string(name);
                }
                send_enc(&mut stream, &key, resp.as_slice())?;
            }
            0x98 => {
                let cid = r.read_u16()?;
                let name = match cid {
                    6 => "Trade",
                    7 => "Help",
                    _ => "Game-Chat",
                };
                let mut resp = PacketWriter::with_capacity(128);
                resp.write_u8(0xAC);
                resp.write_u16(cid);
                resp.write_string(name);
                resp.write_u8(0xAA);
                resp.write_u32(st.stmt_id);
                st.stmt_id += 1;
                resp.write_string("Guide Alaric");
                resp.write_u8(5);
                resp.write_u16(cid);
                resp.write_string(&format!("Welcome to {name}!"));
                send_enc(&mut stream, &key, resp.as_slice())?;
            }
            0x9A => {
                let target = r.read_string()?;
                let mut resp = PacketWriter::with_capacity(64);
                resp.write_u8(0xAD);
                resp.write_string(&target);
                send_enc(&mut stream, &key, resp.as_slice())?;
            }
            0xA3..=0xA7 => {
                let mut resp = PacketWriter::with_capacity(64);
                let msg = match op {
                    0xA3 => "Party invite sent.",
                    0xA4 => "You joined the party.",
                    0xA5 => "Party invite revoked.",
                    0xA6 => "Leadership passed.",
                    _ => "You left the party.",
                };
                resp.write_u8(0x91);
                resp.write_u32(PLAYER_ID);
                resp.write_u8(if op == 0xA7 { 0 } else { 3 });
                resp.write_u8(0xB4);
                resp.write_u8(22);
                resp.write_string(msg);
                send_enc(&mut stream, &key, resp.as_slice())?;
            }
            0xD2 => {
                let mut resp = PacketWriter::with_capacity(32);
                resp.write_u8(0xC8);
                resp.write_u16(st.player_outfit.look_type);
                resp.write_bytes(&[
                    st.player_outfit.head,
                    st.player_outfit.body,
                    st.player_outfit.legs,
                    st.player_outfit.feet,
                ]);
                resp.write_u16(128);
                resp.write_u16(134);
                send_enc(&mut stream, &key, resp.as_slice())?;
            }
            0xD3 => {
                st.player_outfit.look_type = r.read_u16()?;
                st.player_outfit.head = r.read_u8()?;
                st.player_outfit.body = r.read_u8()?;
                st.player_outfit.legs = r.read_u8()?;
                st.player_outfit.feet = r.read_u8()?;
                let mut resp = PacketWriter::with_capacity(32);
                resp.write_u8(0x8E);
                resp.write_u32(PLAYER_ID);
                resp.write_outfit(st.player_outfit, false);
                send_enc(&mut stream, &key, resp.as_slice())?;
            }
            0xE6 => {
                let _report = r.read_string()?;
                let mut resp = PacketWriter::with_capacity(64);
                resp.write_u8(0xB4);
                resp.write_u8(22);
                resp.write_string("Thank you! Your bug report has been recorded.");
                send_enc(&mut stream, &key, resp.as_slice())?;
            }
            0xDC => {
                let name = r.read_string()?;
                let mut resp = PacketWriter::with_capacity(64);
                resp.write_u8(0xD2);
                resp.write_u32(0x2000_0001);
                resp.write_string(&name);
                resp.write_u8(1);
                resp.write_u8(0xB4);
                resp.write_u8(22);
                resp.write_string(&format!("Added {name} to VIP list."));
                send_enc(&mut stream, &key, resp.as_slice())?;
            }
            0xA0 => {
                st.fight_mode = r.read_u8()?;
                st.chase_mode = r.read_u8()?;
                st.safe_mode = r.read_u8()?;
                let mode_name = match st.fight_mode {
                    1 => "Offensive",
                    2 => "Balanced",
                    _ => "Defensive",
                };
                let mut resp = PacketWriter::with_capacity(64);
                resp.write_u8(0xB4);
                resp.write_u8(22);
                resp.write_string(&format!(
                    "Fight mode: {mode_name} | Chase: {} | Safe: {}.",
                    st.chase_mode, st.safe_mode
                ));
                send_enc(&mut stream, &key, resp.as_slice())?;
            }
            0xA1 => {
                let target_id = r.read_u32()?;
                let mut resp = PacketWriter::with_capacity(128);
                if target_id == 0 {
                    resp.write_u8(0xA3); // CancelAttack
                } else {
                    let target_pos = if target_id == NPC_ID {
                        NPC_POS
                    } else {
                        MONSTER_POS
                    };
                    // 0x86 CreatureSquare (red target ring, color 180)
                    resp.write_u8(0x86);
                    resp.write_u32(target_id);
                    resp.write_u8(180);
                    // 0x85 DistanceShoot (bolt missile 3)
                    resp.write_u8(0x85);
                    resp.write_position(st.player_pos);
                    resp.write_position(target_pos);
                    resp.write_u8(3);
                    // 0x83 MagicEffect (draw blood 1)
                    resp.write_u8(0x83);
                    resp.write_position(target_pos);
                    resp.write_u8(1);
                    // 0x84 AnimatedText ("-37" red)
                    resp.write_u8(0x84);
                    resp.write_position(target_pos);
                    resp.write_u8(180);
                    resp.write_string("-37");
                    if target_id == MONSTER_ID && st.monster_alive {
                        let dmg = match st.fight_mode {
                            1 => 20u8,
                            2 => 14,
                            _ => 9,
                        };
                        apply_damage_to_watchman(&mut resp, &mut st, dmg, true, features, meta);
                    }
                }
                send_enc(&mut stream, &key, resp.as_slice())?;
            }
            _ => {}
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn demo_cellar_exit_and_watchtower_hatch_are_valid() {
        let dest = floor_transition(Position::new(31997, 32001, 8))
            .expect("cellar stairs exit should transition");
        assert_eq!(dest.z, 7);
        assert_ne!(dest, MONSTER_POS);
        assert_ne!(dest, NPC_POS);

        let st = DemoState::new("Knight Demo");
        let hatch = build_demo_tile(Position::new(32003, 31999, 6), &st);
        let grounds: Vec<u16> = hatch
            .iter()
            .filter_map(|t| match *t {
                MapThingData::Item(it) if matches!(it.id, 416 | 433) => Some(it.id),
                _ => None,
            })
            .collect();
        assert_eq!(grounds, vec![433]);

        let stairs = build_demo_tile(Position::new(32003, 31998, 7), &st);
        assert!(stairs
            .iter()
            .any(|t| matches!(*t, MapThingData::Item(it) if it.id == 1947)));
    }
}
