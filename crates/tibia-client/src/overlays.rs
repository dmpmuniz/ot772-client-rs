use tibia_protocol::{Direction, Outfit, Position};

use crate::renderer::Rect;

/// Active console tab in the bottom panel.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum ConsoleTab {
    #[default]
    Default,
    ServerLog,
    Channel(u16),
    Private(String),
}

/// Actions dispatched by the classic right-click popup context menu (`Skins[169..=176]`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PopupAction {
    Look,
    Use,
    UseWith,
    Rotate,
    TradeWith,
    Attack(u32),
    Follow(u32),
    SetOutfit,
    MessagePlayer(String),
    AddVip(String),
    RemoveVip(u32),
    InviteParty(u32),
    JoinParty(u32),
    LeaveParty,
    AddMark(Position),
    Cancel,
}

/// Open right-click context menu positioned in window pixel space.
#[derive(Debug, Clone)]
pub struct PopupMenuState {
    pub x: i32,
    pub y: i32,
    pub target_pos: Option<Position>,
    pub target_item: Option<(Position, u16, u8)>,
    pub items: Vec<(String, PopupAction)>,
}

/// Crosshair targeting mode entered from `"Use with..."` or `"Trade with..."`.
#[derive(Debug, Clone)]
pub enum TargetingKind {
    None,
    UseWith {
        from: Position,
        item_id: u16,
        stack_pos: u8,
    },
    TradeWith {
        from: Position,
        item_id: u16,
        stack_pos: u8,
    },
}

/// Active client-initiated modal dialog rendered centered over the game area.
#[derive(Debug, Clone, Default)]
pub enum ActiveOverlay {
    #[default]
    None,
    Options,
    Help,
    Channels {
        selected: usize,
        private_name: String,
    },
    Hotkeys {
        /// `0` = Normal, `1` = Shift, `2` = Ctrl.
        tab: u8,
        /// `0..12` = F1..F12 within the active tab.
        selected: usize,
    },
    MoveQty {
        from: Position,
        item_id: u16,
        stack_pos: u8,
        to: Position,
        count: u8,
        max_count: u8,
    },
    AddVip {
        name: String,
    },
    AddMark {
        pos: Position,
        icon: u8,
        description: String,
    },
    IgnoreList {
        input: String,
        selected: usize,
    },
    BugReport {
        text: String,
    },
    /// Player report modal (`Ctrl+R`, TX `0x9B`/`0x9D`).
    RuleViolationReport {
        text: String,
    },
    /// GM Rule Violation queue & banishment modal (`Ctrl+Y`, TX `0x9B`/`0x9C`/`0xE7`).
    RuleViolationList {
        selected: usize,
        reason_idx: usize,
        action_idx: usize,
        comment: String,
        ip_ban: bool,
    },
}

/// Mutable draft state for server-driven `Set Outfit` (`0xC8`) dialog.
#[derive(Debug, Clone)]
pub struct OutfitEditorState {
    pub draft: Outfit,
    pub preview_dir: Direction,
    /// `0=Head, 1=Primary, 2=Secondary, 3=Detail`.
    pub active_part: u8,
}

/// Hit-test rectangles for extended HUD widgets, modals, Trade, VIP, and popup menus.
#[derive(Debug, Clone, Default)]
pub struct OverlayLayout {
    // Dynamic console tabs & toolbar icons
    pub console_tabs: Vec<(ConsoleTab, Rect)>,
    pub open_channels_btn: Option<Rect>,
    pub close_channel_btn: Option<Rect>,
    pub ignore_btn: Option<Rect>,
    pub server_msgs_btn: Option<Rect>,

    // VIP mini-window
    pub vip_add_btn: Option<Rect>,
    pub vip_entries: Vec<(u32, String, Rect)>,

    // Trade mini-window
    pub trade_accept_btn: Option<Rect>,
    pub trade_reject_btn: Option<Rect>,

    // Options modal extra widgets
    pub opt_classic_ctrl_chk: Option<Rect>,
    pub opt_light_chk: Option<Rect>,
    pub opt_names_chk: Option<Rect>,
    pub opt_hotkeys_btn: Option<Rect>,
    pub opt_save_automap_btn: Option<Rect>,

    // Set Outfit modal (`0xC8`)
    pub outfit_prev_btn: Option<Rect>,
    pub outfit_next_btn: Option<Rect>,
    pub outfit_rotate_btn: Option<Rect>,
    pub outfit_part_btns: Vec<(u8, Rect)>,
    pub outfit_color_cells: Vec<(u8, Rect)>,
    pub outfit_ok_btn: Option<Rect>,
    pub outfit_cancel_btn: Option<Rect>,

    // Channels modal
    pub channel_rows: Vec<(usize, Rect)>,
    pub channel_open_btn: Option<Rect>,
    pub channel_cancel_btn: Option<Rect>,

    // Hotkeys modal
    pub hotkey_tabs: Vec<(u8, Rect)>,
    pub hotkey_rows: Vec<(usize, Rect)>,
    pub hotkey_autosend_chk: Option<Rect>,
    pub hotkey_ok_btn: Option<Rect>,
    pub hotkey_cancel_btn: Option<Rect>,

    // EditText / EditList modal
    pub text_ok_btn: Option<Rect>,
    pub text_cancel_btn: Option<Rect>,

    // Move Quantity modal
    pub qty_minus_btn: Option<Rect>,
    pub qty_plus_btn: Option<Rect>,
    pub qty_slider_rect: Option<Rect>,
    pub qty_ok_btn: Option<Rect>,
    pub qty_cancel_btn: Option<Rect>,

    // Add VIP / Add Mark modals
    pub add_vip_ok_btn: Option<Rect>,
    pub add_vip_cancel_btn: Option<Rect>,
    pub mark_icon_btns: Vec<(u8, Rect)>,
    pub mark_ok_btn: Option<Rect>,
    pub mark_cancel_btn: Option<Rect>,

    // Ignore List, Bug Report & Death modals
    pub ignore_rows: Vec<(usize, Rect)>,
    pub ignore_add_btn: Option<Rect>,
    pub ignore_remove_btn: Option<Rect>,
    pub ignore_ok_btn: Option<Rect>,
    pub bug_ok_btn: Option<Rect>,
    pub bug_cancel_btn: Option<Rect>,
    pub death_ok_btn: Option<Rect>,

    // Rule Violation modals (`CLI-13` / `PRO-03`)
    pub rv_ok_btn: Option<Rect>,
    pub rv_cancel_btn: Option<Rect>,
    pub rv_rows: Vec<(usize, Rect)>,
    pub rv_reason_prev_btn: Option<Rect>,
    pub rv_reason_next_btn: Option<Rect>,
    pub rv_action_prev_btn: Option<Rect>,
    pub rv_action_next_btn: Option<Rect>,
    pub rv_ip_ban_chk: Option<Rect>,
    pub rv_process_btn: Option<Rect>,
    pub rv_close_btn: Option<Rect>,
    pub rv_ban_btn: Option<Rect>,

    // Right-click popup menu
    pub popup_entries: Vec<(PopupAction, Rect)>,
}
