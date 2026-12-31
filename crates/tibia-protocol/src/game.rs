use rand::RngCore;

use crate::codec::{
    Direction, ItemMetaLookup, ItemStack, Outfit, PacketReader, PacketWriter, Position,
};
use crate::crypto::{RSA_BLOCK_SIZE, RsaPrivateKey, RsaPublicKey, XteaKey};
use crate::error::ProtocolError;
use crate::profile::{GameLoginMode, ProtocolFeatures};

pub const PROTOCOL_GAME: u8 = 0x0A;

/// Game Server login request (`0x0A`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameLoginRequest {
    pub os_type: u16,
    pub client_version: u16,
    pub xtea_key: XteaKey,
    pub gamemaster: bool,
    pub account_number: u32,
    pub character_name: String,
    pub password: String,
}

impl GameLoginRequest {
    /// Encodes the Game Server login packet matching either:
    /// - `OuterVersion` (`7.72/Tibia.exe` VA `0x00413fe5..0x0041411c`, OTHire, TFS-7.72)
    /// - `InnerRsaVersion` (`go-tibia772/internal/network/domain/communication/login.go`)
    pub fn encode(
        &self,
        rsa: &RsaPublicKey,
        mode: GameLoginMode,
    ) -> Result<Vec<u8>, ProtocolError> {
        let mut block = [0u8; RSA_BLOCK_SIZE];
        rand::thread_rng().fill_bytes(&mut block);

        let mut inner = PacketWriter::with_capacity(96);
        inner.write_u8(0x00);
        inner.write_bytes(&self.xtea_key.to_bytes());
        if mode == GameLoginMode::InnerRsaVersion {
            inner.write_u16(self.os_type);
            inner.write_u16(self.client_version);
        }
        inner.write_u8(u8::from(self.gamemaster));
        inner.write_u32(self.account_number);
        inner.write_string(&self.character_name);
        inner.write_string(&self.password);

        let inner_bytes = inner.into_bytes();
        if inner_bytes.len() > RSA_BLOCK_SIZE {
            return Err(ProtocolError::InvalidRsaBlock(
                "game login credentials exceed 128-byte RSA block".to_owned(),
            ));
        }
        block[..inner_bytes.len()].copy_from_slice(&inner_bytes);
        let encrypted = rsa.encrypt_block_128(&block)?;

        let mut w = PacketWriter::with_capacity(5 + RSA_BLOCK_SIZE);
        w.write_u8(PROTOCOL_GAME);
        if mode == GameLoginMode::OuterVersion {
            w.write_u16(self.os_type);
            w.write_u16(self.client_version);
        }
        w.write_bytes(&encrypted);
        Ok(w.into_bytes())
    }

    /// Encodes a plaintext Game Server login request (Tibia <= 7.60, no RSA/XTEA).
    #[must_use]
    pub fn encode_plaintext(&self) -> Vec<u8> {
        let mut w = PacketWriter::with_capacity(64);
        w.write_u8(PROTOCOL_GAME);
        w.write_u16(self.os_type);
        w.write_u16(self.client_version);
        w.write_u8(u8::from(self.gamemaster));
        w.write_u32(self.account_number);
        w.write_string(&self.character_name);
        w.write_string(&self.password);
        w.into_bytes()
    }

    /// Server-side decoder (for tests and `DemoServer`).
    pub fn decode(
        packet: &[u8],
        rsa: &RsaPrivateKey,
        mode: GameLoginMode,
    ) -> Result<Self, ProtocolError> {
        let mut r = PacketReader::new(packet);
        let opcode = r.read_u8()?;
        if opcode != PROTOCOL_GAME {
            return Err(ProtocolError::UnsupportedOpcode {
                context: "GameLoginRequest",
                opcode,
            });
        }
        let (mut os_type, mut client_version) = (0u16, 0u16);
        if mode == GameLoginMode::OuterVersion {
            os_type = r.read_u16()?;
            client_version = r.read_u16()?;
        }
        let enc_slice = r.read_bytes(RSA_BLOCK_SIZE, "GameLoginRequest RSA block")?;
        let mut enc = [0u8; RSA_BLOCK_SIZE];
        enc.copy_from_slice(enc_slice);

        let dec = rsa.decrypt_block_128(&enc)?;
        let mut br = PacketReader::new(&dec);
        let lead = br.read_u8()?;
        if lead != 0 {
            return Err(ProtocolError::InvalidRsaBlock(format!(
                "expected leading 0x00 byte, got {lead:#04x}"
            )));
        }
        let key_slice = br.read_bytes(16, "GameLoginRequest XTEA key")?;
        let mut key_bytes = [0u8; 16];
        key_bytes.copy_from_slice(key_slice);
        if mode == GameLoginMode::InnerRsaVersion {
            os_type = br.read_u16()?;
            client_version = br.read_u16()?;
        }
        let gamemaster = br.read_u8()? != 0;
        let account_number = br.read_u32()?;
        let character_name = br.read_string()?;
        let password = br.read_string()?;

        Ok(Self {
            os_type,
            client_version,
            xtea_key: XteaKey::from_bytes(key_bytes),
            gamemaster,
            account_number,
            character_name,
            password,
        })
    }
}

/// Decoded creature appearance inside map packets (`0x61` / `0x62` / `0x63`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CreatureData {
    Unknown {
        remove_id: u32,
        id: u32,
        name: String,
        health_percent: u8,
        direction: Direction,
        outfit: Outfit,
        light_level: u8,
        light_color: u8,
        speed: u16,
        skull: u8,
        party: u8,
    },
    Known {
        id: u32,
        health_percent: u8,
        direction: Direction,
        outfit: Outfit,
        light_level: u8,
        light_color: u8,
        speed: u16,
        skull: u8,
        party: u8,
    },
    Turn {
        id: u32,
        direction: Direction,
    },
}

/// One element on a decoded map tile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MapThingData {
    Item(ItemStack),
    Creature(CreatureData),
}

/// Decoded contents for a single absolute world tile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MapTileData {
    pub pos: Position,
    pub things: Vec<MapThingData>,
}

/// Player vital stats (`0xA0`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PlayerStatsData {
    pub hp: u16,
    pub hp_max: u16,
    pub capacity: u16,
    pub experience: u32,
    pub level: u16,
    pub level_percent: u8,
    pub mana: u16,
    pub mana_max: u16,
    pub magic_level: u8,
    pub magic_level_percent: u8,
    pub soul: u8,
    /// Only present in protocol 7.80+.
    pub stamina: Option<u16>,
}

/// One skill entry in `0xA1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SkillData {
    pub level: u8,
    pub percent: u8,
}

/// Client -> Server game messages (classic 7.72 opcodes).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClientMessage {
    Logout,
    Ping,
    AutoWalk(Vec<u8>),
    Walk(Direction),
    StopWalk,
    Turn(Direction),
    MoveItem {
        from: Position,
        item_id: u16,
        stack_pos: u8,
        to: Position,
        count: u8,
    },
    RequestTrade {
        pos: Position,
        item_id: u16,
        stack_pos: u8,
        player_id: u32,
    },
    InspectTrade {
        counter_offer: bool,
        index: u8,
    },
    AcceptTrade,
    RejectTrade,
    UseItem {
        pos: Position,
        item_id: u16,
        stack_pos: u8,
        index: u8,
    },
    UseItemWith {
        from: Position,
        item_id: u16,
        from_stack_pos: u8,
        to: Position,
        to_item_id: u16,
        to_stack_pos: u8,
    },
    UseOnCreature {
        pos: Position,
        item_id: u16,
        stack_pos: u8,
        creature_id: u32,
    },
    RotateItem {
        pos: Position,
        item_id: u16,
        stack_pos: u8,
    },
    CloseContainer(u8),
    UpContainer(u8),
    EditTextResponse {
        window_id: u32,
        text: String,
    },
    EditListResponse {
        kind: u8,
        window_id: u32,
        text: String,
    },
    LookAt {
        pos: Position,
        item_id: u16,
        stack_pos: u8,
    },
    Talk {
        mode: u8,
        target: Option<String>,
        channel: Option<u16>,
        text: String,
    },
    RequestChannels,
    OpenChannel(u16),
    CloseChannel(u16),
    OpenPrivateChannel(String),
    ProcessRuleViolation(String),
    CloseRuleViolation(String),
    CancelRuleViolation,
    CreatePrivateChannel,
    ChannelInvite(String),
    ChannelExclude(String),
    SetFightModes {
        fight_mode: u8,
        chase_mode: u8,
        safe_mode: u8,
    },
    Attack(u32),
    Follow(u32),
    InviteParty(u32),
    JoinParty(u32),
    RevokePartyInvite(u32),
    PassPartyLeadership(u32),
    LeaveParty,
    CancelMove,
    RequestOutfit,
    SetOutfit {
        outfit: Outfit,
        has_addons: bool,
    },
    AddVip(String),
    RemoveVip(u32),
    BugReport(String),
    RuleViolationAction {
        target_name: String,
        reason: u8,
        action: u8,
        comment: String,
        statement_id: u32,
        ip_banishment: bool,
    },
}

impl ClientMessage {
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut w = PacketWriter::with_capacity(32);
        match self {
            Self::Logout => w.write_u8(0x14),
            Self::Ping => w.write_u8(0x1E),
            Self::AutoWalk(steps) => {
                w.write_u8(0x64);
                w.write_u8(steps.len() as u8);
                w.write_bytes(steps);
            }
            Self::Walk(dir) => {
                let op = match dir {
                    Direction::North => 0x65,
                    Direction::East => 0x66,
                    Direction::South => 0x67,
                    Direction::West => 0x68,
                    Direction::NorthEast => 0x6A,
                    Direction::SouthEast => 0x6B,
                    Direction::SouthWest => 0x6C,
                    Direction::NorthWest => 0x6D,
                };
                w.write_u8(op);
            }
            Self::StopWalk => w.write_u8(0x69),
            Self::Turn(dir) => {
                let op = match dir {
                    Direction::North => 0x6F,
                    Direction::East => 0x70,
                    Direction::South => 0x71,
                    Direction::West => 0x72,
                    _ => 0x71,
                };
                w.write_u8(op);
            }
            Self::MoveItem {
                from,
                item_id,
                stack_pos,
                to,
                count,
            } => {
                w.write_u8(0x78);
                w.write_position(*from);
                w.write_u16(*item_id);
                w.write_u8(*stack_pos);
                w.write_position(*to);
                w.write_u8(*count);
            }
            Self::RequestTrade {
                pos,
                item_id,
                stack_pos,
                player_id,
            } => {
                w.write_u8(0x7D);
                w.write_position(*pos);
                w.write_u16(*item_id);
                w.write_u8(*stack_pos);
                w.write_u32(*player_id);
            }
            Self::InspectTrade {
                counter_offer,
                index,
            } => {
                w.write_u8(0x7E);
                w.write_u8(u8::from(*counter_offer));
                w.write_u8(*index);
            }
            Self::AcceptTrade => w.write_u8(0x7F),
            Self::RejectTrade => w.write_u8(0x80),
            Self::UseItem {
                pos,
                item_id,
                stack_pos,
                index,
            } => {
                w.write_u8(0x82);
                w.write_position(*pos);
                w.write_u16(*item_id);
                w.write_u8(*stack_pos);
                w.write_u8(*index);
            }
            Self::UseItemWith {
                from,
                item_id,
                from_stack_pos,
                to,
                to_item_id,
                to_stack_pos,
            } => {
                w.write_u8(0x83);
                w.write_position(*from);
                w.write_u16(*item_id);
                w.write_u8(*from_stack_pos);
                w.write_position(*to);
                w.write_u16(*to_item_id);
                w.write_u8(*to_stack_pos);
            }
            Self::UseOnCreature {
                pos,
                item_id,
                stack_pos,
                creature_id,
            } => {
                w.write_u8(0x84);
                w.write_position(*pos);
                w.write_u16(*item_id);
                w.write_u8(*stack_pos);
                w.write_u32(*creature_id);
            }
            Self::RotateItem {
                pos,
                item_id,
                stack_pos,
            } => {
                w.write_u8(0x85);
                w.write_position(*pos);
                w.write_u16(*item_id);
                w.write_u8(*stack_pos);
            }
            Self::CloseContainer(cid) => {
                w.write_u8(0x87);
                w.write_u8(*cid);
            }
            Self::UpContainer(cid) => {
                w.write_u8(0x88);
                w.write_u8(*cid);
            }
            Self::EditTextResponse { window_id, text } => {
                w.write_u8(0x89);
                w.write_u32(*window_id);
                w.write_string(text);
            }
            Self::EditListResponse {
                kind,
                window_id,
                text,
            } => {
                w.write_u8(0x8A);
                w.write_u8(*kind);
                w.write_u32(*window_id);
                w.write_string(text);
            }
            // Verified in 7.72/Tibia.exe SendLookAt (0x4065e0): 9 bytes total.
            Self::LookAt {
                pos,
                item_id,
                stack_pos,
            } => {
                w.write_u8(0x8C);
                w.write_position(*pos);
                w.write_u16(*item_id);
                w.write_u8(*stack_pos);
            }
            Self::Talk {
                mode,
                target,
                channel,
                text,
            } => {
                w.write_u8(0x96);
                w.write_u8(*mode);
                if let Some(t) = target {
                    w.write_string(t);
                } else if let Some(ch) = channel {
                    w.write_u16(*ch);
                }
                w.write_string(text);
            }
            Self::RequestChannels => w.write_u8(0x97),
            Self::OpenChannel(id) => {
                w.write_u8(0x98);
                w.write_u16(*id);
            }
            Self::CloseChannel(id) => {
                w.write_u8(0x99);
                w.write_u16(*id);
            }
            Self::OpenPrivateChannel(name) => {
                w.write_u8(0x9A);
                w.write_string(name);
            }
            Self::ProcessRuleViolation(reporter_name) => {
                w.write_u8(0x9B);
                w.write_string(reporter_name);
            }
            Self::CloseRuleViolation(reporter_name) => {
                w.write_u8(0x9C);
                w.write_string(reporter_name);
            }
            Self::CancelRuleViolation => w.write_u8(0x9D),
            Self::CreatePrivateChannel => w.write_u8(0xAA),
            Self::ChannelInvite(name) => {
                w.write_u8(0xAB);
                w.write_string(name);
            }
            Self::ChannelExclude(name) => {
                w.write_u8(0xAC);
                w.write_string(name);
            }
            Self::SetFightModes {
                fight_mode,
                chase_mode,
                safe_mode,
            } => {
                w.write_u8(0xA0);
                w.write_u8(*fight_mode);
                w.write_u8(*chase_mode);
                w.write_u8(*safe_mode);
            }
            Self::Attack(id) => {
                w.write_u8(0xA1);
                w.write_u32(*id);
            }
            Self::Follow(id) => {
                w.write_u8(0xA2);
                w.write_u32(*id);
            }
            Self::InviteParty(id) => {
                w.write_u8(0xA3);
                w.write_u32(*id);
            }
            Self::JoinParty(id) => {
                w.write_u8(0xA4);
                w.write_u32(*id);
            }
            Self::RevokePartyInvite(id) => {
                w.write_u8(0xA5);
                w.write_u32(*id);
            }
            Self::PassPartyLeadership(id) => {
                w.write_u8(0xA6);
                w.write_u32(*id);
            }
            Self::LeaveParty => w.write_u8(0xA7),
            Self::CancelMove => w.write_u8(0xBE),
            Self::RequestOutfit => w.write_u8(0xD2),
            Self::SetOutfit { outfit, has_addons } => {
                w.write_u8(0xD3);
                w.write_outfit(*outfit, *has_addons);
            }
            Self::AddVip(name) => {
                w.write_u8(0xDC);
                w.write_string(name);
            }
            Self::RemoveVip(id) => {
                w.write_u8(0xDD);
                w.write_u32(*id);
            }
            Self::BugReport(msg) => {
                w.write_u8(0xE6);
                w.write_string(msg);
            }
            // Verified in 7.72/Tibia.exe SendRuleViolationAction (0x40a0f0): statement_id is u32.
            Self::RuleViolationAction {
                target_name,
                reason,
                action,
                comment,
                statement_id,
                ip_banishment,
            } => {
                w.write_u8(0xE7);
                w.write_string(target_name);
                w.write_u8(*reason);
                w.write_u8(*action);
                w.write_string(comment);
                w.write_u32(*statement_id);
                w.write_u8(u8::from(*ip_banishment));
            }
        }
        w.into_bytes()
    }
}

/// Server -> Client game messages decoded from one game packet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServerMessage {
    SelfAppear {
        player_id: u32,
        beat: u16,
        can_report_bugs: bool,
    },
    GmActions([u8; 32]),
    LoginError(String),
    LoginInfo(String),
    LoginWait {
        message: String,
        wait_seconds: u8,
    },
    Ping,
    MapDescription {
        origin: Position,
        tiles: Vec<MapTileData>,
    },
    MapSlice {
        direction: Direction,
        new_pos: Position,
        tiles: Vec<MapTileData>,
    },
    UpdateTile {
        pos: Position,
        things: Vec<MapThingData>,
    },
    CreateOnMap {
        pos: Position,
        thing: MapThingData,
    },
    ChangeOnMap {
        pos: Position,
        stack_pos: u8,
        thing: MapThingData,
    },
    DeleteOnMap {
        pos: Position,
        stack_pos: u8,
    },
    MoveCreature {
        from: Position,
        stack_pos: u8,
        to: Position,
    },
    ContainerOpen {
        cid: u8,
        item_id: u16,
        name: String,
        capacity: u8,
        has_parent: bool,
        items: Vec<ItemStack>,
    },
    ContainerClose {
        cid: u8,
    },
    ContainerAddItem {
        cid: u8,
        item: ItemStack,
    },
    ContainerUpdateItem {
        cid: u8,
        slot: u8,
        item: ItemStack,
    },
    ContainerRemoveItem {
        cid: u8,
        slot: u8,
    },
    InventorySetSlot {
        slot: u8,
        item: ItemStack,
    },
    InventoryClearSlot {
        slot: u8,
    },
    TradeOffer {
        own: bool,
        name: String,
        items: Vec<ItemStack>,
    },
    TradeClose,
    WorldLight {
        level: u8,
        color: u8,
    },
    MagicEffect {
        pos: Position,
        effect_id: u8,
    },
    AnimatedText {
        pos: Position,
        color: u8,
        text: String,
    },
    DistanceShoot {
        from: Position,
        to: Position,
        missile_id: u8,
    },
    CreatureSquare {
        id: u32,
        color: u8,
    },
    CreatureHealth {
        id: u32,
        health_percent: u8,
    },
    CreatureLight {
        id: u32,
        level: u8,
        color: u8,
    },
    CreatureOutfit {
        id: u32,
        outfit: Outfit,
    },
    CreatureSpeed {
        id: u32,
        speed: u16,
    },
    CreatureSkull {
        id: u32,
        skull: u8,
    },
    CreatureParty {
        id: u32,
        shield: u8,
    },
    EditText {
        window_id: u32,
        item_id: u16,
        max_len: u16,
        text: String,
        writer: String,
    },
    EditList {
        kind: u8,
        window_id: u32,
        text: String,
    },
    PlayerStats(PlayerStatsData),
    PlayerSkills([SkillData; 7]),
    PlayerIcons(u8),
    CancelAttack,
    Talk {
        statement_id: u32,
        sender: String,
        mode: u8,
        channel: Option<u16>,
        pos: Option<Position>,
        /// Optional `u32` timestamp present when `mode == 6` (`TALK_GAMEMASTER_REQUEST`, `0x410b40`).
        report_time: Option<u32>,
        text: String,
    },
    ChannelList(Vec<(u16, String)>),
    OpenChannel {
        id: u16,
        name: String,
    },
    OpenPrivateChannel(String),
    OpenRuleViolation(u16),
    RemoveRuleViolation(String),
    CancelRuleViolation(String),
    LockRuleViolation,
    OpenOwnChannel {
        id: u16,
        name: String,
    },
    CloseChannel(u16),
    TextMessage {
        mode: u8,
        text: String,
    },
    CancelWalk(Direction),
    FloorChange {
        up: bool,
        new_pos: Position,
        tiles: Vec<MapTileData>,
    },
    OutfitDialog {
        current: Outfit,
        first_looktype: u16,
        last_looktype: u16,
    },
    VipAdd {
        id: u32,
        name: String,
        online: bool,
    },
    VipStatus {
        id: u32,
        online: bool,
    },
}

/// Computes classic Tibia floor traversal order visible from player floor `z`.
#[must_use]
pub fn visible_floors(z: u8) -> Vec<u8> {
    if z <= 7 {
        (0..=7).rev().collect()
    } else {
        let low = z.saturating_sub(2);
        let high = (z + 2).min(15);
        (low..=high).collect()
    }
}

/// Decodes all [`ServerMessage`] values inside one decrypted game packet.
///
/// `current_pos` is updated in place as `0x64`, `0x65..0x68`, `0xBE`, and `0xBF`
/// are decoded so chained map updates within the same packet track the player correctly.
pub fn decode_server_packet(
    payload: &[u8],
    features: ProtocolFeatures,
    meta: &dyn ItemMetaLookup,
    current_pos: &mut Position,
) -> Result<Vec<ServerMessage>, ProtocolError> {
    let mut r = PacketReader::new(payload);
    let mut out = Vec::new();
    let range = features.aware_range;
    let w = range.width() as i32;
    let h = range.height() as i32;

    while r.remaining() > 0 {
        let op = r.read_u8()?;
        let msg = match op {
            0x0A => {
                let player_id = r.read_u32()?;
                let beat = r.read_u16()?;
                let can_report_bugs = r.read_u8()? != 0;
                ServerMessage::SelfAppear {
                    player_id,
                    beat,
                    can_report_bugs,
                }
            }
            0x0B => {
                // GMActions (0x40c000): 32 bytes of punishment bitmasks
                let raw = r.read_bytes(32, "GMActions")?;
                let mut actions = [0u8; 32];
                actions.copy_from_slice(raw);
                ServerMessage::GmActions(actions)
            }
            0x14 => ServerMessage::LoginError(r.read_string()?),
            0x15 => ServerMessage::LoginInfo(r.read_string()?),
            0x16 => ServerMessage::LoginWait {
                message: r.read_string()?,
                wait_seconds: r.read_u8()?,
            },
            0x1E => ServerMessage::Ping,
            0x64 => {
                let origin = r.read_position()?;
                *current_pos = origin;
                let tiles = read_map_area(
                    &mut r,
                    origin,
                    range.left,
                    range.top,
                    0,
                    w,
                    0,
                    h,
                    &visible_floors(origin.z),
                    features,
                    meta,
                )?;
                ServerMessage::MapDescription { origin, tiles }
            }
            0x65 => {
                let new_pos = current_pos.offset(0, -1);
                *current_pos = new_pos;
                let tiles = read_map_area(
                    &mut r,
                    new_pos,
                    range.left,
                    range.top,
                    0,
                    w,
                    0,
                    1,
                    &visible_floors(new_pos.z),
                    features,
                    meta,
                )?;
                ServerMessage::MapSlice {
                    direction: Direction::North,
                    new_pos,
                    tiles,
                }
            }
            0x66 => {
                let new_pos = current_pos.offset(1, 0);
                *current_pos = new_pos;
                let tiles = read_map_area(
                    &mut r,
                    new_pos,
                    range.left,
                    range.top,
                    w - 1,
                    w,
                    0,
                    h,
                    &visible_floors(new_pos.z),
                    features,
                    meta,
                )?;
                ServerMessage::MapSlice {
                    direction: Direction::East,
                    new_pos,
                    tiles,
                }
            }
            0x67 => {
                let new_pos = current_pos.offset(0, 1);
                *current_pos = new_pos;
                let tiles = read_map_area(
                    &mut r,
                    new_pos,
                    range.left,
                    range.top,
                    0,
                    w,
                    h - 1,
                    h,
                    &visible_floors(new_pos.z),
                    features,
                    meta,
                )?;
                ServerMessage::MapSlice {
                    direction: Direction::South,
                    new_pos,
                    tiles,
                }
            }
            0x68 => {
                let new_pos = current_pos.offset(-1, 0);
                *current_pos = new_pos;
                let tiles = read_map_area(
                    &mut r,
                    new_pos,
                    range.left,
                    range.top,
                    0,
                    1,
                    0,
                    h,
                    &visible_floors(new_pos.z),
                    features,
                    meta,
                )?;
                ServerMessage::MapSlice {
                    direction: Direction::West,
                    new_pos,
                    tiles,
                }
            }
            0x69 => {
                let pos = r.read_position()?;
                let (things, _skip) = read_single_tile(&mut r, features, meta)?;
                ServerMessage::UpdateTile { pos, things }
            }
            0x6A => {
                let pos = r.read_position()?;
                let thing = read_map_thing(&mut r, features, meta)?;
                ServerMessage::CreateOnMap { pos, thing }
            }
            0x6B => {
                let pos = r.read_position()?;
                let stack_pos = r.read_u8()?;
                let thing = read_map_thing(&mut r, features, meta)?;
                ServerMessage::ChangeOnMap {
                    pos,
                    stack_pos,
                    thing,
                }
            }
            0x6C => {
                let pos = r.read_position()?;
                let stack_pos = r.read_u8()?;
                ServerMessage::DeleteOnMap { pos, stack_pos }
            }
            0x6D => {
                let from = r.read_position()?;
                let stack_pos = r.read_u8()?;
                let to = r.read_position()?;
                ServerMessage::MoveCreature {
                    from,
                    stack_pos,
                    to,
                }
            }
            0x6E => {
                let cid = r.read_u8()?;
                let item_id = r.read_u16()?;
                let name = r.read_string()?;
                let capacity = r.read_u8()?;
                let has_parent = r.read_u8()? != 0;
                let count = r.read_u8()? as usize;
                let mut items = Vec::with_capacity(count);
                for _ in 0..count {
                    items.push(r.read_item(meta)?);
                }
                ServerMessage::ContainerOpen {
                    cid,
                    item_id,
                    name,
                    capacity,
                    has_parent,
                    items,
                }
            }
            0x6F => ServerMessage::ContainerClose { cid: r.read_u8()? },
            0x70 => ServerMessage::ContainerAddItem {
                cid: r.read_u8()?,
                item: r.read_item(meta)?,
            },
            0x71 => ServerMessage::ContainerUpdateItem {
                cid: r.read_u8()?,
                slot: r.read_u8()?,
                item: r.read_item(meta)?,
            },
            0x72 => ServerMessage::ContainerRemoveItem {
                cid: r.read_u8()?,
                slot: r.read_u8()?,
            },
            0x78 => ServerMessage::InventorySetSlot {
                slot: r.read_u8()?,
                item: r.read_item(meta)?,
            },
            0x79 => ServerMessage::InventoryClearSlot { slot: r.read_u8()? },
            0x7D | 0x7E => {
                let own = op == 0x7D;
                let name = r.read_string()?;
                let count = r.read_u8()? as usize;
                let mut items = Vec::with_capacity(count);
                for _ in 0..count {
                    items.push(r.read_item(meta)?);
                }
                ServerMessage::TradeOffer { own, name, items }
            }
            0x7F => ServerMessage::TradeClose,
            0x82 => ServerMessage::WorldLight {
                level: r.read_u8()?,
                color: r.read_u8()?,
            },
            0x83 => ServerMessage::MagicEffect {
                pos: r.read_position()?,
                effect_id: r.read_u8()?,
            },
            0x84 => ServerMessage::AnimatedText {
                pos: r.read_position()?,
                color: r.read_u8()?,
                text: r.read_string()?,
            },
            0x85 => ServerMessage::DistanceShoot {
                from: r.read_position()?,
                to: r.read_position()?,
                missile_id: r.read_u8()?,
            },
            0x86 => ServerMessage::CreatureSquare {
                id: r.read_u32()?,
                color: r.read_u8()?,
            },
            0x8C => ServerMessage::CreatureHealth {
                id: r.read_u32()?,
                health_percent: r.read_u8()?,
            },
            0x8D => ServerMessage::CreatureLight {
                id: r.read_u32()?,
                level: r.read_u8()?,
                color: r.read_u8()?,
            },
            0x8E => ServerMessage::CreatureOutfit {
                id: r.read_u32()?,
                outfit: r.read_outfit(features.has_outfit_addons)?,
            },
            0x8F => ServerMessage::CreatureSpeed {
                id: r.read_u32()?,
                speed: r.read_u16()?,
            },
            0x90 => ServerMessage::CreatureSkull {
                id: r.read_u32()?,
                skull: r.read_u8()?,
            },
            0x91 => ServerMessage::CreatureParty {
                id: r.read_u32()?,
                shield: r.read_u8()?,
            },
            0x96 => ServerMessage::EditText {
                window_id: r.read_u32()?,
                item_id: r.read_u16()?,
                max_len: r.read_u16()?,
                text: r.read_string()?,
                writer: r.read_string()?,
            },
            0x97 => ServerMessage::EditList {
                kind: r.read_u8()?,
                window_id: r.read_u32()?,
                text: r.read_string()?,
            },
            0xA0 => {
                let hp = r.read_u16()?;
                let hp_max = r.read_u16()?;
                let capacity = r.read_u16()?;
                let experience = r.read_u32()?;
                let level = r.read_u16()?;
                let level_percent = r.read_u8()?;
                let mana = r.read_u16()?;
                let mana_max = r.read_u16()?;
                let magic_level = r.read_u8()?;
                let magic_level_percent = r.read_u8()?;
                let soul = r.read_u8()?;
                let stamina = if features.has_stamina {
                    Some(r.read_u16()?)
                } else {
                    None
                };
                ServerMessage::PlayerStats(PlayerStatsData {
                    hp,
                    hp_max,
                    capacity,
                    experience,
                    level,
                    level_percent,
                    mana,
                    mana_max,
                    magic_level,
                    magic_level_percent,
                    soul,
                    stamina,
                })
            }
            0xA1 => {
                let mut skills = [SkillData::default(); 7];
                for s in &mut skills {
                    s.level = r.read_u8()?;
                    s.percent = r.read_u8()?;
                }
                ServerMessage::PlayerSkills(skills)
            }
            0xA2 => ServerMessage::PlayerIcons(r.read_u8()?),
            0xA3 => ServerMessage::CancelAttack,
            0xAA => {
                let statement_id = r.read_u32()?;
                let sender = r.read_string()?;
                let mode = r.read_u8()?;
                let (channel, pos, report_time) = match mode {
                    1..=3 | 16 | 17 => (None, Some(r.read_position()?), None),
                    5 | 10 | 12 | 14 => (Some(r.read_u16()?), None, None),
                    6 => (None, None, Some(r.read_u32()?)),
                    _ => (None, None, None),
                };
                let text = r.read_string()?;
                ServerMessage::Talk {
                    statement_id,
                    sender,
                    mode,
                    channel,
                    pos,
                    report_time,
                    text,
                }
            }
            0xAB => {
                let count = r.read_u8()? as usize;
                let mut channels = Vec::with_capacity(count);
                for _ in 0..count {
                    let id = r.read_u16()?;
                    let name = r.read_string()?;
                    channels.push((id, name));
                }
                ServerMessage::ChannelList(channels)
            }
            0xAC => ServerMessage::OpenChannel {
                id: r.read_u16()?,
                name: r.read_string()?,
            },
            0xAD => ServerMessage::OpenPrivateChannel(r.read_string()?),
            0xAE => ServerMessage::OpenRuleViolation(r.read_u16()?),
            0xAF => ServerMessage::RemoveRuleViolation(r.read_string()?),
            0xB0 => ServerMessage::CancelRuleViolation(r.read_string()?),
            0xB1 => ServerMessage::LockRuleViolation,
            0xB2 => ServerMessage::OpenOwnChannel {
                id: r.read_u16()?,
                name: r.read_string()?,
            },
            0xB3 => ServerMessage::CloseChannel(r.read_u16()?),
            0xB4 => ServerMessage::TextMessage {
                mode: r.read_u8()?,
                text: r.read_string()?,
            },
            0xB5 => ServerMessage::CancelWalk(Direction::from_u8(r.read_u8()?)?),
            // Verified in go-tibia772 internal/game/domain/creature/notify.go:154-166
            0xBE => {
                let mut new_pos = *current_pos;
                new_pos.z = new_pos.z.saturating_sub(1);
                new_pos.x = new_pos.x.saturating_add(1);
                new_pos.y = new_pos.y.saturating_add(1);
                *current_pos = new_pos;
                let floors = if new_pos.z == 7 {
                    (0..=5).rev().collect()
                } else if new_pos.z > 7 {
                    vec![new_pos.z - 2]
                } else {
                    vec![]
                };
                let tiles = read_map_area(
                    &mut r,
                    new_pos,
                    range.left,
                    range.top,
                    0,
                    w,
                    0,
                    h,
                    &floors,
                    features,
                    meta,
                )?;
                ServerMessage::FloorChange {
                    up: true,
                    new_pos,
                    tiles,
                }
            }
            0xBF => {
                let mut new_pos = *current_pos;
                new_pos.z = (new_pos.z + 1).min(15);
                new_pos.x = new_pos.x.saturating_sub(1);
                new_pos.y = new_pos.y.saturating_sub(1);
                *current_pos = new_pos;
                let floors = if new_pos.z == 8 {
                    vec![8, 9, 10]
                } else if new_pos.z > 8 && new_pos.z + 2 <= 15 {
                    vec![new_pos.z + 2]
                } else {
                    vec![]
                };
                let tiles = read_map_area(
                    &mut r,
                    new_pos,
                    range.left,
                    range.top,
                    0,
                    w,
                    0,
                    h,
                    &floors,
                    features,
                    meta,
                )?;
                ServerMessage::FloorChange {
                    up: false,
                    new_pos,
                    tiles,
                }
            }
            0xC8 => ServerMessage::OutfitDialog {
                current: r.read_outfit(features.has_outfit_addons)?,
                first_looktype: r.read_u16()?,
                last_looktype: r.read_u16()?,
            },
            0xD2 => ServerMessage::VipAdd {
                id: r.read_u32()?,
                name: r.read_string()?,
                online: r.read_u8()? != 0,
            },
            0xD3 => ServerMessage::VipStatus {
                id: r.read_u32()?,
                online: true,
            },
            0xD4 => ServerMessage::VipStatus {
                id: r.read_u32()?,
                online: false,
            },
            _ => {
                return Err(ProtocolError::UnsupportedOpcode {
                    context: "ServerMessage",
                    opcode: op,
                });
            }
        };
        out.push(msg);
    }

    Ok(out)
}

#[allow(clippy::too_many_arguments)]
fn read_map_area(
    r: &mut PacketReader<'_>,
    center: Position,
    origin_dx: i32,
    origin_dy: i32,
    i0: i32,
    i1: i32,
    j0: i32,
    j1: i32,
    floors: &[u8],
    features: ProtocolFeatures,
    meta: &dyn ItemMetaLookup,
) -> Result<Vec<MapTileData>, ProtocolError> {
    let x0 = center.x as i32 - origin_dx;
    let y0 = center.y as i32 - origin_dy;
    let mut skip = 0i32;
    let mut tiles = Vec::new();

    for &fz in floors {
        let dz = center.z as i32 - fz as i32;
        for i in i0..i1 {
            for j in j0..j1 {
                let pos = Position {
                    x: (x0 + i + dz).clamp(0, u16::MAX as i32) as u16,
                    y: (y0 + j + dz).clamp(0, u16::MAX as i32) as u16,
                    z: fz,
                };
                if skip > 0 {
                    skip -= 1;
                    tiles.push(MapTileData {
                        pos,
                        things: Vec::new(),
                    });
                    continue;
                }
                let (things, new_skip) = read_single_tile(r, features, meta)?;
                skip = new_skip;
                tiles.push(MapTileData { pos, things });
            }
        }
    }
    Ok(tiles)
}

fn read_single_tile(
    r: &mut PacketReader<'_>,
    features: ProtocolFeatures,
    meta: &dyn ItemMetaLookup,
) -> Result<(Vec<MapThingData>, i32), ProtocolError> {
    let mut things = Vec::new();
    while r.remaining() >= 2 {
        let peek = r.read_u16()?;
        if peek >= 0xFF00 {
            let skip = (peek & 0x00FF) as i32;
            return Ok((things, skip));
        }
        // Re-parse using peeked word.
        things.push(read_map_thing_with_first(r, peek, features, meta)?);
    }
    Ok((things, 0))
}

fn read_map_thing(
    r: &mut PacketReader<'_>,
    features: ProtocolFeatures,
    meta: &dyn ItemMetaLookup,
) -> Result<MapThingData, ProtocolError> {
    let first = r.read_u16()?;
    read_map_thing_with_first(r, first, features, meta)
}

fn read_map_thing_with_first(
    r: &mut PacketReader<'_>,
    first: u16,
    features: ProtocolFeatures,
    meta: &dyn ItemMetaLookup,
) -> Result<MapThingData, ProtocolError> {
    match first {
        0x0061 => {
            let remove_id = r.read_u32()?;
            let id = r.read_u32()?;
            let name = r.read_string()?;
            let health_percent = r.read_u8()?;
            let direction = Direction::from_u8(r.read_u8()?)?;
            let outfit = r.read_outfit(features.has_outfit_addons)?;
            let light_level = r.read_u8()?;
            let light_color = r.read_u8()?;
            let speed = r.read_u16()?;
            let skull = r.read_u8()?;
            let party = r.read_u8()?;
            Ok(MapThingData::Creature(CreatureData::Unknown {
                remove_id,
                id,
                name,
                health_percent,
                direction,
                outfit,
                light_level,
                light_color,
                speed,
                skull,
                party,
            }))
        }
        0x0062 => {
            let id = r.read_u32()?;
            let health_percent = r.read_u8()?;
            let direction = Direction::from_u8(r.read_u8()?)?;
            let outfit = r.read_outfit(features.has_outfit_addons)?;
            let light_level = r.read_u8()?;
            let light_color = r.read_u8()?;
            let speed = r.read_u16()?;
            let skull = r.read_u8()?;
            let party = r.read_u8()?;
            Ok(MapThingData::Creature(CreatureData::Known {
                id,
                health_percent,
                direction,
                outfit,
                light_level,
                light_color,
                speed,
                skull,
                party,
            }))
        }
        0x0063 => {
            let id = r.read_u32()?;
            let direction = Direction::from_u8(r.read_u8()?)?;
            Ok(MapThingData::Creature(CreatureData::Turn {
                id,
                direction,
            }))
        }
        item_id => {
            let count_or_subtype = if meta.has_extra_byte(item_id) {
                r.read_u8()?
            } else {
                1
            };
            Ok(MapThingData::Item(ItemStack {
                id: item_id,
                count_or_subtype,
            }))
        }
    }
}

/// Helper used by server/tests to encode a sequence of map tiles with classic `0xFF` skip runs.
pub fn write_map_area(
    w: &mut PacketWriter,
    tiles: &[Vec<MapThingData>],
    features: ProtocolFeatures,
    meta: &dyn ItemMetaLookup,
) {
    let mut skip: i32 = -1;
    let flush_skip = |w: &mut PacketWriter, skip: &mut i32| {
        while *skip != -1 {
            if *skip >= 255 {
                w.write_u8(0xFF);
                w.write_u8(0xFF);
                // 0xFFFF encodes skip=255 extra tiles plus the current tile (256 tiles total).
                *skip -= 256;
            } else {
                w.write_u8(*skip as u8);
                w.write_u8(0xFF);
                *skip = -1;
            }
        }
    };

    for tile in tiles {
        if !tile.is_empty() {
            flush_skip(w, &mut skip);
            for thing in tile.iter().take(10) {
                write_map_thing(w, thing, features, meta);
            }
        }
        skip += 1;
    }
    flush_skip(w, &mut skip);
}

/// Encodes one item or creature entry for a tile update packet.
pub fn write_map_thing(
    w: &mut PacketWriter,
    thing: &MapThingData,
    features: ProtocolFeatures,
    meta: &dyn ItemMetaLookup,
) {
    match thing {
        MapThingData::Item(it) => w.write_item(*it, meta),
        MapThingData::Creature(c) => match c {
            CreatureData::Unknown {
                remove_id,
                id,
                name,
                health_percent,
                direction,
                outfit,
                light_level,
                light_color,
                speed,
                skull,
                party,
            } => {
                w.write_u16(0x0061);
                w.write_u32(*remove_id);
                w.write_u32(*id);
                w.write_string(name);
                w.write_u8(*health_percent);
                w.write_u8(*direction as u8);
                w.write_outfit(*outfit, features.has_outfit_addons);
                w.write_u8(*light_level);
                w.write_u8(*light_color);
                w.write_u16(*speed);
                w.write_u8(*skull);
                w.write_u8(*party);
            }
            CreatureData::Known {
                id,
                health_percent,
                direction,
                outfit,
                light_level,
                light_color,
                speed,
                skull,
                party,
            } => {
                w.write_u16(0x0062);
                w.write_u32(*id);
                w.write_u8(*health_percent);
                w.write_u8(*direction as u8);
                w.write_outfit(*outfit, features.has_outfit_addons);
                w.write_u8(*light_level);
                w.write_u8(*light_color);
                w.write_u16(*speed);
                w.write_u8(*skull);
                w.write_u8(*party);
            }
            CreatureData::Turn { id, direction } => {
                w.write_u16(0x0063);
                w.write_u32(*id);
                w.write_u8(*direction as u8);
            }
        },
    }
}
