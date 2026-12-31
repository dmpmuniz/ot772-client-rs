use std::collections::HashMap;

use tibia_assets::{DatFile, ThingCategory, ThingId};
use tibia_protocol::{
    AwareRange, CreatureData, ItemMetaLookup, ItemStack, MapThingData, MapTileData, Outfit,
    ServerMessage,
};

use crate::automap::AutomapStore;
use crate::creature::{Creature, CreatureCache};
use crate::effects::EffectsState;
use crate::light::AmbientLight;
use crate::map::{ChunkedMapCache, TileThing};
use crate::player::{ChatEntry, ContainerState, PlayerState, VipEntry};

/// Adapter exposing `Tibia.dat` item flags to `tibia-protocol` wire decoders.
pub struct DatItemMetaLookup<'a> {
    dat: &'a DatFile,
}

impl<'a> DatItemMetaLookup<'a> {
    #[must_use]
    pub fn new(dat: &'a DatFile) -> Self {
        Self { dat }
    }
}

impl ItemMetaLookup for DatItemMetaLookup<'_> {
    fn has_extra_byte(&self, item_id: u16) -> bool {
        self.dat
            .get(ThingCategory::Item, ThingId(item_id as u32))
            .is_some_and(|t| {
                t.flags.stackable
                    || t.flags.fluid_container
                    || t.flags.fluid
                    || t.flags.has_charges
            })
    }
}

/// Active `Set Outfit` dialog state opened by `0xC8`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutfitDialogState {
    pub current: Outfit,
    pub first_looktype: u16,
    pub last_looktype: u16,
}

/// Active player-to-player / NPC trade session opened by `0x7D`/`0x7E`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TradeState {
    pub own_name: String,
    pub own_items: Vec<ItemStack>,
    pub counter_name: String,
    pub counter_items: Vec<ItemStack>,
}

/// Active readable/writable book, scroll, or house-list dialog (`0x96`/`0x97`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextDialogState {
    pub window_id: u32,
    pub item_id: u16,
    pub max_len: u16,
    pub text: String,
    pub writer: String,
    pub is_list: bool,
    pub list_kind: u8,
}

/// Active login queue notice (`0x16`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoginWaitState {
    pub message: String,
    pub wait_seconds: u8,
}

/// Entry tracked in the GM Rule Violations queue (RX `0xAE..0xB1`, channels `6`/`7`/`8`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleViolationEntry {
    pub channel_id: Option<u16>,
    pub reporter: Option<String>,
    pub cancelled: bool,
    pub locked: bool,
}

/// Complete client-side simulation state driven by [`ServerMessage`] events.
#[derive(Debug, Clone)]
pub struct WorldState {
    pub map: ChunkedMapCache,
    pub automap: AutomapStore,
    pub creatures: CreatureCache,
    pub player: PlayerState,
    pub ambient_light: AmbientLight,
    pub effects: EffectsState,
    pub creature_squares: HashMap<u32, u8>,
    pub outfit_dialog: Option<OutfitDialogState>,
    pub trade: Option<TradeState>,
    pub text_dialog: Option<TextDialogState>,
    pub login_wait: Option<LoginWaitState>,
    pub rule_violations: Vec<RuleViolationEntry>,
    pub gm_actions: [u8; 32],
    pub rule_violation_locked: bool,
    pub last_error: Option<String>,
    pub disconnected_error: Option<String>,
}

impl WorldState {
    #[must_use]
    pub fn new(aware_range: AwareRange) -> Self {
        Self {
            map: ChunkedMapCache::new(aware_range),
            automap: AutomapStore::new(),
            creatures: CreatureCache::new(),
            player: PlayerState::default(),
            ambient_light: AmbientLight::default(),
            effects: EffectsState::default(),
            creature_squares: HashMap::new(),
            outfit_dialog: None,
            trade: None,
            text_dialog: None,
            login_wait: None,
            rule_violations: Vec::new(),
            gm_actions: [0u8; 32],
            rule_violation_locked: false,
            last_error: None,
            disconnected_error: None,
        }
    }

    /// Stores the 32-byte GM punishment bitmask from RX `0x0B` (`GMActions`).
    pub fn apply_gm_actions(&mut self, mask: [u8; 32]) {
        self.gm_actions = mask;
    }

    /// Handles RX `0xAE` (`OpenRuleViolation`).
    pub fn apply_rule_violation_open(&mut self, channel: u16) {
        self.rule_violation_locked = false;
        if !self.rule_violations.iter().any(|r| r.channel_id == Some(channel)) {
            self.rule_violations.push(RuleViolationEntry {
                channel_id: Some(channel),
                reporter: None,
                cancelled: false,
                locked: false,
            });
        }
        self.player.open_channel(channel, "Rule Violations".to_owned());
    }

    /// Handles RX `0xAF` (`RemoveRuleViolation`).
    pub fn apply_rule_violation_remove(&mut self, name: String) {
        self.rule_violations
            .retain(|r| r.reporter.as_deref() != Some(name.as_str()));
        self.player.close_private_channel(&name);
    }

    /// Handles RX `0xB0` (`CancelRuleViolation`).
    pub fn apply_rule_violation_cancel(&mut self, name: String) {
        if let Some(entry) = self
            .rule_violations
            .iter_mut()
            .find(|r| r.reporter.as_deref() == Some(name.as_str()))
        {
            entry.cancelled = true;
        } else {
            self.rule_violations.push(RuleViolationEntry {
                channel_id: None,
                reporter: Some(name),
                cancelled: true,
                locked: false,
            });
        }
    }

    /// Handles RX `0xB1` (`LockRuleViolation`).
    pub fn apply_rule_violation_lock(&mut self) {
        self.rule_violation_locked = true;
        for entry in &mut self.rule_violations {
            entry.locked = true;
        }
    }

    /// Advances active visual effect, missile, floating text, speech bubble, and walk timers.
    pub fn tick(&mut self, dt_ms: u32) {
        self.effects.tick(dt_ms);
        self.creatures.tick(dt_ms);
    }

    /// Applies one decoded server message to the world state.
    pub fn apply_message(&mut self, msg: ServerMessage) {
        self.apply_message_with_dat(msg, None);
    }

    /// Applies one decoded server message using `Tibia.dat` flags (when provided)
    /// to insert newly created or moved things at the classic stack priority.
    pub fn apply_message_with_dat(&mut self, msg: ServerMessage, dat: Option<&DatFile>) {
        match msg {
            ServerMessage::SelfAppear {
                player_id,
                beat,
                can_report_bugs,
            } => {
                self.player.id = player_id;
                self.player.beat_ms = beat;
                self.player.can_report_bugs = can_report_bugs;
            }
            ServerMessage::GmActions(mask) => {
                self.apply_gm_actions(mask);
            }
            ServerMessage::LoginError(e) => {
                if self.player.id != 0 {
                    self.disconnected_error = Some(e.clone());
                }
                self.last_error = Some(e);
            }
            ServerMessage::LoginWait {
                message,
                wait_seconds,
            } => {
                self.login_wait = Some(LoginWaitState {
                    message,
                    wait_seconds,
                });
            }
            ServerMessage::LoginInfo(text) => self.player.push_chat(ChatEntry {
                sender: None,
                mode: 19,
                text,
                is_server_log: true,
            }),
            ServerMessage::Ping => {}
            ServerMessage::MapDescription { origin, tiles } => {
                self.player.position = origin;
                self.map.advance_tick();
                self.apply_tile_list(tiles, dat);
                if let Some(c) = self.creatures.get_mut(self.player.id)
                    && c.pos != origin
                {
                    c.pos = origin;
                    c.cancel_walk();
                }
            }
            ServerMessage::MapSlice { new_pos, tiles, .. } => {
                self.player.position = new_pos;
                self.map.advance_tick();
                self.apply_tile_list(tiles, dat);
            }
            ServerMessage::FloorChange { new_pos, tiles, .. } => {
                self.player.position = new_pos;
                self.map.advance_tick();
                self.apply_tile_list(tiles, dat);
            }
            ServerMessage::UpdateTile { pos, things } => {
                self.map.advance_tick();
                let tick = self.map.tick;
                let converted: Vec<TileThing> = things
                    .into_iter()
                    .map(|t| self.ingest_thing(pos, t))
                    .collect();
                let tile = self.map.get_tile_mut(pos);
                tile.clear(tick);
                for thing in converted {
                    tile.push(thing, tick);
                }
                if let Some(dat) = dat {
                    apply_hang_orientation(tile, dat);
                }
                self.record_automap_tile(pos, dat);
            }
            ServerMessage::CreateOnMap { pos, thing } => {
                let tick = self.map.tick;
                let converted = self.ingest_thing(pos, thing);
                insert_with_priority(self.map.get_tile_mut(pos), converted, dat, tick);
            }
            ServerMessage::ChangeOnMap {
                pos,
                stack_pos,
                thing,
            } => {
                let tick = self.map.tick;
                let converted = self.ingest_thing(pos, thing);
                let tile = self.map.get_tile_mut(pos);
                if (stack_pos as usize) < tile.things.len() {
                    tile.things[stack_pos as usize] = converted;
                } else {
                    tile.push(converted, tick);
                }
                if let Some(dat) = dat {
                    apply_hang_orientation(tile, dat);
                }
                tile.last_live_tick = tick;
            }
            ServerMessage::DeleteOnMap { pos, stack_pos } => {
                let tick = self.map.tick;
                let tile = self.map.get_tile_mut(pos);
                tile.remove_at(stack_pos as usize, tick);
                if let Some(dat) = dat {
                    apply_hang_orientation(tile, dat);
                }
            }
            ServerMessage::MoveCreature {
                from,
                stack_pos,
                to,
            } => {
                let tick = self.map.tick;
                let from_tile = self.map.get_tile_mut(from);
                let removed_id = if matches!(
                    from_tile.things.get(stack_pos as usize),
                    Some(TileThing::Creature(_))
                ) {
                    match from_tile.remove_at(stack_pos as usize, tick) {
                        Some(TileThing::Creature(id)) => Some(id),
                        _ => None,
                    }
                } else if let Some(idx) = from_tile
                    .things
                    .iter()
                    .position(|t| matches!(t, TileThing::Creature(_)))
                {
                    match from_tile.remove_at(idx, tick) {
                        Some(TileThing::Creature(id)) => Some(id),
                        _ => None,
                    }
                } else {
                    None
                };
                if let Some(id) = removed_id {
                    let tile_ground_speed = |p: tibia_protocol::Position| {
                        self.map.get_tile(p).and_then(|tile| {
                            tile.static_items().find_map(|it| {
                                dat.and_then(|d| {
                                    d.get(ThingCategory::Item, ThingId(it.id as u32))
                                        .and_then(|t| t.flags.ground_speed)
                                })
                            })
                        })
                    };
                    let ground_speed = tile_ground_speed(to)
                        .or_else(|| tile_ground_speed(from))
                        .unwrap_or(150);
                    if let Some(cr) = self.creatures.get_mut(id) {
                        cr.start_walk(from, to, ground_speed);
                    }
                    if id == self.player.id {
                        self.player.position = to;
                    }
                    let dest_tile = self.map.get_tile_mut(to);
                    dest_tile.things.retain(|t| *t != TileThing::Creature(id));
                    insert_with_priority(dest_tile, TileThing::Creature(id), dat, tick);
                }
            }
            ServerMessage::ContainerOpen {
                cid,
                item_id,
                name,
                capacity,
                has_parent,
                items,
            } => {
                self.player.containers.insert(
                    cid,
                    ContainerState {
                        cid,
                        item_id,
                        name,
                        capacity,
                        has_parent,
                        items,
                    },
                );
            }
            ServerMessage::ContainerClose { cid } => {
                self.player.containers.remove(&cid);
            }
            ServerMessage::ContainerAddItem { cid, item } => {
                if let Some(c) = self.player.containers.get_mut(&cid) {
                    c.items.insert(0, item);
                }
            }
            ServerMessage::ContainerUpdateItem { cid, slot, item } => {
                if let Some(c) = self.player.containers.get_mut(&cid)
                    && let Some(entry) = c.items.get_mut(slot as usize)
                {
                    *entry = item;
                }
            }
            ServerMessage::ContainerRemoveItem { cid, slot } => {
                if let Some(c) = self.player.containers.get_mut(&cid)
                    && (slot as usize) < c.items.len()
                {
                    c.items.remove(slot as usize);
                }
            }
            ServerMessage::InventorySetSlot { slot, item } => {
                self.player.set_inventory(slot, Some(item));
            }
            ServerMessage::InventoryClearSlot { slot } => {
                self.player.set_inventory(slot, None);
            }
            ServerMessage::WorldLight { level, color } => {
                self.ambient_light = AmbientLight { level, color };
            }
            ServerMessage::CreatureHealth { id, health_percent } => {
                if let Some(c) = self.creatures.get_mut(id) {
                    c.health_percent = health_percent;
                }
            }
            ServerMessage::CreatureLight { id, level, color } => {
                if let Some(c) = self.creatures.get_mut(id) {
                    c.light_level = level;
                    c.light_color = color;
                }
            }
            ServerMessage::CreatureOutfit { id, outfit } => {
                if let Some(c) = self.creatures.get_mut(id) {
                    c.outfit = outfit;
                }
            }
            ServerMessage::CreatureSpeed { id, speed } => {
                if let Some(c) = self.creatures.get_mut(id) {
                    c.speed = speed;
                }
            }
            ServerMessage::CreatureSkull { id, skull } => {
                if let Some(c) = self.creatures.get_mut(id) {
                    c.skull = skull;
                }
            }
            ServerMessage::CreatureParty { id, shield } => {
                if let Some(c) = self.creatures.get_mut(id) {
                    c.party = shield;
                }
            }
            ServerMessage::PlayerStats(stats) => self.player.stats = stats,
            ServerMessage::PlayerSkills(skills) => self.player.skills = skills,
            ServerMessage::PlayerIcons(icons) => self.player.icons = icons,
            ServerMessage::CancelAttack => {
                if let Some(prev) = self.player.attack_target.take() {
                    self.creature_squares.remove(&prev);
                }
            }
            ServerMessage::Talk {
                sender,
                mode,
                channel,
                pos,
                text,
                ..
            } => {
                let entry = ChatEntry {
                    sender: Some(sender.clone()),
                    mode,
                    text: text.clone(),
                    is_server_log: false,
                };
                if let Some(ch_id) = channel {
                    if let Some(ch) = self.player.channels.iter_mut().find(|c| c.id == Some(ch_id))
                    {
                        ch.push_message(entry);
                        ch.unread = true;
                    } else {
                        self.player.open_channel(ch_id, format!("Channel #{ch_id}"));
                        if let Some(ch) = self.player.channels.last_mut() {
                            ch.push_message(entry);
                            ch.unread = true;
                        }
                    }
                } else if matches!(mode, 4..=6) {
                    if let Some(ch) = self.player.channels.iter_mut().find(|c| {
                        c.private_target
                            .as_deref()
                            .is_some_and(|t| t.eq_ignore_ascii_case(&sender))
                    }) {
                        ch.push_message(entry);
                        ch.unread = true;
                    } else {
                        self.player.open_private_channel(sender);
                        if let Some(ch) = self.player.channels.last_mut() {
                            ch.push_message(entry);
                            ch.unread = true;
                        }
                    }
                } else {
                    if let Some(p) = pos {
                        self.effects.push_speech_bubble(sender, p, text);
                    }
                    self.player.push_chat(entry);
                }
            }
            ServerMessage::TextMessage { mode, text } => {
                self.player.push_chat(ChatEntry {
                    sender: None,
                    mode,
                    text,
                    is_server_log: true,
                });
            }
            ServerMessage::CancelWalk(dir) => {
                if let Some(c) = self.creatures.get_mut(self.player.id) {
                    c.direction = dir;
                    c.cancel_walk();
                }
            }
            ServerMessage::MagicEffect { pos, effect_id } => {
                self.effects.push_magic_effect(pos, effect_id);
            }
            ServerMessage::AnimatedText { pos, color, text } => {
                self.effects.push_animated_text(pos, color, text);
            }
            ServerMessage::DistanceShoot {
                from,
                to,
                missile_id,
            } => {
                self.effects.push_missile(from, to, missile_id);
            }
            ServerMessage::CreatureSquare { id, color } => {
                self.creature_squares.insert(id, color);
                self.player.attack_target = Some(id);
            }
            ServerMessage::TradeOffer { own, name, items } => {
                let trade = self.trade.get_or_insert_with(TradeState::default);
                if own {
                    trade.own_name = name;
                    trade.own_items = items;
                } else {
                    trade.counter_name = name;
                    trade.counter_items = items;
                }
            }
            ServerMessage::TradeClose => {
                self.trade = None;
            }
            ServerMessage::EditText {
                window_id,
                item_id,
                max_len,
                text,
                writer,
            } => {
                self.text_dialog = Some(TextDialogState {
                    window_id,
                    item_id,
                    max_len,
                    text,
                    writer,
                    is_list: false,
                    list_kind: 0,
                });
            }
            ServerMessage::EditList {
                kind,
                window_id,
                text,
            } => {
                self.text_dialog = Some(TextDialogState {
                    window_id,
                    item_id: 0,
                    max_len: 4096,
                    text,
                    writer: "List".to_owned(),
                    is_list: true,
                    list_kind: kind,
                });
            }
            ServerMessage::ChannelList(list) => {
                self.player.available_channels = list;
            }
            ServerMessage::OpenChannel { id, name }
            | ServerMessage::OpenOwnChannel { id, name } => {
                self.player.open_channel(id, name);
            }
            ServerMessage::OpenPrivateChannel(name) => {
                self.player.open_private_channel(name);
            }
            ServerMessage::CloseChannel(id) => {
                self.player.close_channel(id);
            }
            ServerMessage::OutfitDialog {
                current,
                first_looktype,
                last_looktype,
            } => {
                self.outfit_dialog = Some(OutfitDialogState {
                    current,
                    first_looktype,
                    last_looktype,
                });
            }
            ServerMessage::VipAdd { id, name, online } => {
                self.player.vips.insert(id, VipEntry { id, name, online });
            }
            ServerMessage::VipStatus { id, online } => {
                if let Some(v) = self.player.vips.get_mut(&id) {
                    v.online = online;
                }
            }
            ServerMessage::OpenRuleViolation(channel) => {
                self.apply_rule_violation_open(channel);
            }
            ServerMessage::RemoveRuleViolation(name) => {
                self.apply_rule_violation_remove(name);
            }
            ServerMessage::CancelRuleViolation(name) => {
                self.apply_rule_violation_cancel(name);
            }
            ServerMessage::LockRuleViolation => {
                self.apply_rule_violation_lock();
            }
        }
    }

    fn apply_tile_list(&mut self, tiles: Vec<MapTileData>, dat: Option<&DatFile>) {
        let tick = self.map.tick;
        for td in tiles {
            let converted: Vec<TileThing> = td
                .things
                .into_iter()
                .map(|t| self.ingest_thing(td.pos, t))
                .collect();
            let tile = self.map.get_tile_mut(td.pos);
            tile.clear(tick);
            for th in converted {
                tile.push(th, tick);
            }
            if let Some(dat) = dat {
                apply_hang_orientation(tile, dat);
            }
            self.record_automap_tile(td.pos, dat);
        }
    }

    fn record_automap_tile(&mut self, pos: tibia_protocol::Position, dat: Option<&DatFile>) {
        let Some(dat) = dat else {
            return;
        };
        let Some(tile) = self.map.get_tile(pos) else {
            return;
        };
        let mut color = None;
        let mut cost = 100u8;
        let mut blocked = false;
        for it in tile.static_items() {
            if let Some(meta) = dat.get(ThingCategory::Item, ThingId(it.id as u32)) {
                if meta.flags.not_walkable {
                    blocked = true;
                }
                if let Some(spd) = meta.flags.ground_speed {
                    cost = spd.clamp(1, 249) as u8;
                }
                if let Some(c) = meta.flags.minimap_color {
                    color = Some(c.min(215) as u8);
                }
            }
        }
        if let Some(c) = color {
            let final_cost = if blocked {
                crate::automap::AUTOMAP_BLOCKED_COST
            } else {
                cost
            };
            self.automap.record_tile_with_cost(pos, c, final_cost);
        }
    }

    fn ingest_thing(&mut self, pos: tibia_protocol::Position, thing: MapThingData) -> TileThing {
        match thing {
            MapThingData::Item(it) => TileThing::Item(it),
            MapThingData::Creature(cd) => match cd {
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
                    if remove_id != 0 {
                        self.creatures.remove(remove_id);
                    }
                    if let Some(old_pos) = self.creatures.get(id).map(|c| c.pos)
                        && old_pos != pos
                    {
                        self.map
                            .get_tile_mut(old_pos)
                            .things
                            .retain(|t| *t != TileThing::Creature(id));
                    }
                    let prev_walk = self
                        .creatures
                        .get(id)
                        .filter(|c| c.pos == pos)
                        .map(|c| {
                            (
                                c.walk_offset_x,
                                c.walk_offset_y,
                                c.walk_start_x,
                                c.walk_start_y,
                                c.walk_elapsed_ms,
                                c.walk_duration_ms,
                                c.walk_cooldown_ms,
                            )
                        })
                        .unwrap_or((0.0, 0.0, 0.0, 0.0, 0, 0, 0));
                    self.creatures.insert(Creature {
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
                        pos,
                        walk_offset_x: prev_walk.0,
                        walk_offset_y: prev_walk.1,
                        walk_start_x: prev_walk.2,
                        walk_start_y: prev_walk.3,
                        walk_elapsed_ms: prev_walk.4,
                        walk_duration_ms: prev_walk.5,
                        walk_cooldown_ms: prev_walk.6,
                    });
                    TileThing::Creature(id)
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
                    if let Some(old_pos) = self.creatures.get(id).map(|c| c.pos)
                        && old_pos != pos
                    {
                        self.map
                            .get_tile_mut(old_pos)
                            .things
                            .retain(|t| *t != TileThing::Creature(id));
                    }
                    let (name, prev_walk) = self
                        .creatures
                        .get(id)
                        .map(|c| {
                            let w = if c.pos == pos {
                                (
                                    c.walk_offset_x,
                                    c.walk_offset_y,
                                    c.walk_start_x,
                                    c.walk_start_y,
                                    c.walk_elapsed_ms,
                                    c.walk_duration_ms,
                                    c.walk_cooldown_ms,
                                )
                            } else {
                                (0.0, 0.0, 0.0, 0.0, 0, 0, 0)
                            };
                            (c.name.clone(), w)
                        })
                        .unwrap_or_else(|| (format!("Creature#{id}"), (0.0, 0.0, 0.0, 0.0, 0, 0, 0)));
                    self.creatures.insert(Creature {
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
                        pos,
                        walk_offset_x: prev_walk.0,
                        walk_offset_y: prev_walk.1,
                        walk_start_x: prev_walk.2,
                        walk_start_y: prev_walk.3,
                        walk_elapsed_ms: prev_walk.4,
                        walk_duration_ms: prev_walk.5,
                        walk_cooldown_ms: prev_walk.6,
                    });
                    TileThing::Creature(id)
                }
                CreatureData::Turn { id, direction } => {
                    if let Some(c) = self.creatures.get_mut(id) {
                        c.direction = direction;
                        c.pos = pos;
                    }
                    TileThing::Creature(id)
                }
            },
        }
    }
}

/// Classic Tibia 7.72 `AddObject` (`0x4b88f0`) stack priority:
/// Ground(0) -> GroundBorder(1) -> OnBottom(2) -> OnTop(3) -> Creature(4) -> Common(5).
fn stack_priority(thing: TileThing, dat: &DatFile) -> u8 {
    match thing {
        TileThing::Creature(_) => 4,
        TileThing::Item(it) => match dat.get(ThingCategory::Item, ThingId(it.id as u32)) {
            Some(meta) if meta.flags.is_ground() => 0,
            Some(meta) if meta.flags.ground_border => 1,
            Some(meta) if meta.flags.on_bottom => 2,
            Some(meta) if meta.flags.on_top => 3,
            _ => 5,
        },
    }
}

fn insert_with_priority(
    tile: &mut crate::map::Tile,
    thing: TileThing,
    dat: Option<&DatFile>,
    tick: u64,
) {
    let Some(dat) = dat else {
        if tile.things.len() < 10 {
            tile.push(thing, tick);
        }
        return;
    };
    let prio = stack_priority(thing, dat);
    if prio == 0 && tile.things.first().is_some_and(|t| stack_priority(*t, dat) == 0) {
        tile.things[0] = thing;
        tile.last_live_tick = tick;
        apply_hang_orientation(tile, dat);
        return;
    }
    // Same-group insert before existing entries: Creatures stay before Common items,
    // and Common items insert LIFO (newest first, matching `0x4b88f0`).
    let idx = tile
        .things
        .iter()
        .position(|t| stack_priority(*t, dat) >= prio)
        .unwrap_or(tile.things.len());
    if idx < 10 {
        tile.things.insert(idx, thing);
        if tile.things.len() > 10 {
            tile.things.truncate(10);
        }
        tile.last_live_tick = tick;
        apply_hang_orientation(tile, dat);
    }
}

/// Propagates `HOOKSOUTH` (`0x12`) / `HOOKEAST` (`0x13`) orientation onto the first
/// `HANG` (`0x11`) item on `tile`, matching `OrderPoint` (`0x4b7de0`). Resets to `0`
/// when no hook wall is present so `ItemStack::simple`'s default `1` does not stick.
pub fn apply_hang_orientation(tile: &mut crate::map::Tile, dat: &DatFile) {
    let mut hang_idx: Option<usize> = None;
    let mut hook_flag: Option<u8> = None;
    for i in (0..tile.things.len()).rev() {
        if let TileThing::Item(it) = tile.things[i]
            && let Some(meta) = dat.get(ThingCategory::Item, ThingId(it.id as u32))
        {
            if meta.flags.hangable {
                hang_idx = Some(i);
            }
            if meta.flags.hook_south {
                hook_flag = Some(0x12);
            } else if meta.flags.hook_east {
                hook_flag = Some(0x13);
            }
        }
    }
    if let Some(idx) = hang_idx
        && let TileThing::Item(it) = &mut tile.things[idx]
    {
        it.count_or_subtype = hook_flag.unwrap_or(0);
    }
}
