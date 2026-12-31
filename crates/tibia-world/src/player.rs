use std::collections::BTreeMap;

use tibia_protocol::{ItemStack, PlayerStatsData, Position, SkillData};

/// Open container window tracked on the client.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContainerState {
    pub cid: u8,
    pub item_id: u16,
    pub name: String,
    pub capacity: u8,
    pub has_parent: bool,
    pub items: Vec<ItemStack>,
}

/// One line displayed in the classic chat/server console.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatEntry {
    pub sender: Option<String>,
    pub mode: u8,
    pub text: String,
    pub is_server_log: bool,
}

/// Entry tracked in the player's VIP buddy list (`0xD2`/`0xD3`/`0xD4`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VipEntry {
    pub id: u32,
    pub name: String,
    pub online: bool,
}

/// Open public or private chat tab in the bottom console.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatChannel {
    pub id: Option<u16>,
    pub private_target: Option<String>,
    pub name: String,
    pub messages: Vec<ChatEntry>,
    pub unread: bool,
}

impl ChatChannel {
    pub fn push_message(&mut self, entry: ChatEntry) {
        const MAX_CHAT_LINES: usize = 200;
        if self.messages.len() >= MAX_CHAT_LINES {
            self.messages.remove(0);
        }
        self.messages.push(entry);
    }
}

/// Local player state synced from the Game Server.
#[derive(Debug, Clone)]
pub struct PlayerState {
    pub id: u32,
    pub position: Position,
    pub beat_ms: u16,
    pub can_report_bugs: bool,
    pub stats: PlayerStatsData,
    pub skills: [SkillData; 7],
    pub icons: u8,
    /// Equipment slots `1..=10` stored at index `slot - 1`.
    pub inventory: [Option<ItemStack>; 10],
    pub containers: BTreeMap<u8, ContainerState>,
    pub chat_log: Vec<ChatEntry>,
    pub channels: Vec<ChatChannel>,
    pub available_channels: Vec<(u16, String)>,
    pub vips: BTreeMap<u32, VipEntry>,
    pub attack_target: Option<u32>,
    /// Fight mode: `1` = Offensive, `2` = Balanced, `3` = Defensive.
    pub fight_mode: u8,
    /// Chase mode: `0` = Stand, `1` = Chase.
    pub chase_mode: u8,
    /// Safe mode: `0` = Free PvP, `1` = Secure.
    pub safe_mode: u8,
}

impl Default for PlayerState {
    fn default() -> Self {
        Self {
            id: 0,
            position: Position::default(),
            beat_ms: 50,
            can_report_bugs: false,
            stats: PlayerStatsData::default(),
            skills: [SkillData::default(); 7],
            icons: 0,
            inventory: [None; 10],
            containers: BTreeMap::new(),
            chat_log: Vec::new(),
            channels: Vec::new(),
            available_channels: Vec::new(),
            vips: BTreeMap::new(),
            attack_target: None,
            fight_mode: 1,
            chase_mode: 0,
            safe_mode: 1,
        }
    }
}

impl PlayerState {
    pub fn set_inventory(&mut self, slot: u8, item: Option<ItemStack>) {
        if (1..=10).contains(&slot) {
            self.inventory[(slot - 1) as usize] = item;
        }
    }

    #[must_use]
    pub fn inventory_slot(&self, slot: u8) -> Option<ItemStack> {
        if (1..=10).contains(&slot) {
            self.inventory[(slot - 1) as usize]
        } else {
            None
        }
    }

    pub fn push_chat(&mut self, entry: ChatEntry) {
        const MAX_CHAT_LINES: usize = 200;
        if self.chat_log.len() >= MAX_CHAT_LINES {
            self.chat_log.remove(0);
        }
        self.chat_log.push(entry);
    }

    pub fn open_channel(&mut self, id: u16, name: String) {
        if let Some(ch) = self.channels.iter_mut().find(|c| c.id == Some(id)) {
            ch.name = name;
            return;
        }
        self.channels.push(ChatChannel {
            id: Some(id),
            private_target: None,
            name,
            messages: Vec::new(),
            unread: false,
        });
    }

    pub fn open_private_channel(&mut self, target: String) {
        if self
            .channels
            .iter()
            .any(|c| c.private_target.as_deref().is_some_and(|t| t.eq_ignore_ascii_case(&target)))
        {
            return;
        }
        self.channels.push(ChatChannel {
            id: None,
            private_target: Some(target.clone()),
            name: target,
            messages: Vec::new(),
            unread: false,
        });
    }

    pub fn close_channel(&mut self, id: u16) {
        self.channels.retain(|c| c.id != Some(id));
    }

    pub fn close_private_channel(&mut self, target: &str) {
        self.channels.retain(|c| {
            !c.private_target
                .as_deref()
                .is_some_and(|t| t.eq_ignore_ascii_case(target))
        });
    }
}
