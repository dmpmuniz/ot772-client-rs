use std::collections::VecDeque;
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Result;
use tibia_assets::{AssetProvider, ClassicAssetPack, ThingCategory, ThingId};
use tibia_protocol::{AwareRange, ClientMessage, Direction, Position, ServerMessage};
use tibia_world::{AutomapMark, AutomapStore, TileThing, WorldState, find_path};
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::window::{CursorIcon, Window, WindowId};

use crate::config::ClientConfig;
use crate::net::{ConnectConfig, NetSession};
use crate::overlays::{
    ActiveOverlay, ConsoleTab, OutfitEditorState, PopupAction, PopupMenuState, TargetingKind,
};
use crate::projection::ObliqueClassicProjection;
use crate::renderer::{
    ConsoleUiState, FrameBuffer, LoginModal, LoginScreenState, LoginUiLayout, SoftwareRenderer,
    UiLayout, ViewportMode, VisualStyle,
};
use crate::vulkan::{RenderBackend, VulkanSurfacePresenter};

/// Formal interaction state machine matching `DAT_0071c5e8` (`0..=11`) in
/// `Tibia.exe` 7.72 `Control.cpp` (`CLI-05`, `0x4e6e90`).
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum ActionState {
    #[default]
    None = 0,
    Walk = 1,
    Turn = 2,
    Look = 3,
    Use = 4,
    UseWith = 5,
    TradeWith = 6,
    Attack = 7,
    Drag = 8,
    Help = 9,
    ContextMenu = 10,
    Modal = 11,
}

impl ActionState {
    #[must_use]
    pub const fn cursor_icon(self) -> CursorIcon {
        match self {
            Self::UseWith | Self::TradeWith => CursorIcon::Crosshair,
            Self::Drag => CursorIcon::Grabbing,
            Self::Help => CursorIcon::Help,
            Self::Look => CursorIcon::ZoomIn,
            _ => CursorIcon::Default,
        }
    }
}

fn autowalk_code_to_dir(code: u8) -> Option<Direction> {
    match code {
        1 => Some(Direction::East),
        2 => Some(Direction::NorthEast),
        3 => Some(Direction::North),
        4 => Some(Direction::NorthWest),
        5 => Some(Direction::West),
        6 => Some(Direction::SouthWest),
        7 => Some(Direction::South),
        8 => Some(Direction::SouthEast),
        _ => None,
    }
}

fn fn_key_index(key: &Key) -> Option<usize> {
    match key {
        Key::Named(NamedKey::F1) => Some(0),
        Key::Named(NamedKey::F2) => Some(1),
        Key::Named(NamedKey::F3) => Some(2),
        Key::Named(NamedKey::F4) => Some(3),
        Key::Named(NamedKey::F5) => Some(4),
        Key::Named(NamedKey::F6) => Some(5),
        Key::Named(NamedKey::F7) => Some(6),
        Key::Named(NamedKey::F8) => Some(7),
        Key::Named(NamedKey::F9) => Some(8),
        Key::Named(NamedKey::F10) => Some(9),
        Key::Named(NamedKey::F11) => Some(10),
        Key::Named(NamedKey::F12) => Some(11),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy)]
struct DragSource {
    from: Position,
    item_id: u16,
    stack_pos: u8,
    count: u8,
    stackable: bool,
}

pub enum AppScreen {
    Login(LoginScreenState),
    InGame(NetSession),
}

pub struct ClientApp<'a> {
    world: WorldState,
    pack: &'a ClassicAssetPack,
    assets: &'a dyn AssetProvider,
    screen: AppScreen,
    login_cfg_template: ConnectConfig,
    login_cfg_cache: Option<ConnectConfig>,
    client_cfg: ClientConfig,
    config_path: PathBuf,
    automap_dir: PathBuf,
    renderer: SoftwareRenderer,
    projection: ObliqueClassicProjection,
    mode: ViewportMode,
    style: VisualStyle,
    console: ConsoleUiState,
    layout: UiLayout,
    login_layout: LoginUiLayout,
    modifiers: ModifiersState,
    cursor_px: (i32, i32),
    press_px: (i32, i32),
    drag_source: Option<DragSource>,
    resizing_console: bool,
    action_state: ActionState,
    mouse_move_tick: u64,
    anim_accum_ms: u32,
    fps_accum_frames: u32,
    fps_accum_ms: u32,
    autowalk_queue: VecDeque<Direction>,
    held_walk_dir: Option<Direction>,
    walk_pending_since: Option<Instant>,
    last_frame: Instant,
    backend: RenderBackend,
    window: Option<Arc<Window>>,
    vulkan: Option<VulkanSurfacePresenter>,
    surface: Option<softbuffer::Surface<Arc<Window>, Arc<Window>>>,
}

impl<'a> ClientApp<'a> {
    #[allow(clippy::too_many_arguments)]
    pub fn run_in_game(
        world: WorldState,
        pack: &'a ClassicAssetPack,
        assets: &'a dyn AssetProvider,
        net: NetSession,
        login_cfg_template: ConnectConfig,
        client_cfg: ClientConfig,
        config_path: PathBuf,
        mode: ViewportMode,
        style: VisualStyle,
        backend: RenderBackend,
    ) -> Result<()> {
        Self::run_screen(
            world,
            pack,
            assets,
            AppScreen::InGame(net),
            login_cfg_template,
            client_cfg,
            config_path,
            mode,
            style,
            backend,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn run_with_login(
        world: WorldState,
        pack: &'a ClassicAssetPack,
        assets: &'a dyn AssetProvider,
        login_state: LoginScreenState,
        login_cfg_template: ConnectConfig,
        client_cfg: ClientConfig,
        config_path: PathBuf,
        mode: ViewportMode,
        style: VisualStyle,
        backend: RenderBackend,
    ) -> Result<()> {
        Self::run_screen(
            world,
            pack,
            assets,
            AppScreen::Login(login_state),
            login_cfg_template,
            client_cfg,
            config_path,
            mode,
            style,
            backend,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn new_session(
        mut world: WorldState,
        pack: &'a ClassicAssetPack,
        assets: &'a dyn AssetProvider,
        screen: AppScreen,
        login_cfg_template: ConnectConfig,
        client_cfg: ClientConfig,
        config_path: PathBuf,
        mode: ViewportMode,
        style: VisualStyle,
        backend: RenderBackend,
    ) -> Self {
        let automap_dir = config_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(ClientConfig::default_config_dir);
        if let Ok(loaded) = AutomapStore::load_from_dir(&automap_dir) {
            world.automap = loaded;
        }
        let console = ConsoleUiState {
            classic_control: client_cfg.classic_control,
            show_light: client_cfg.show_light,
            show_names: client_cfg.show_names,
            config_snapshot: client_cfg.clone(),
            backend_label: match backend {
                RenderBackend::Vulkan => "VULKAN",
                RenderBackend::Cpu => "CPU",
            },
            ..ConsoleUiState::default()
        };
        Self {
            world,
            pack,
            assets,
            screen,
            login_cfg_template,
            login_cfg_cache: None,
            client_cfg,
            config_path,
            automap_dir,
            renderer: SoftwareRenderer::new(),
            projection: ObliqueClassicProjection::new(assets.tile_size_px() as f32),
            mode,
            style,
            console,
            layout: UiLayout::default(),
            login_layout: LoginUiLayout::default(),
            modifiers: ModifiersState::empty(),
            cursor_px: (0, 0),
            press_px: (0, 0),
            drag_source: None,
            resizing_console: false,
            action_state: ActionState::None,
            mouse_move_tick: 0,
            anim_accum_ms: 0,
            fps_accum_frames: 0,
            fps_accum_ms: 0,
            autowalk_queue: VecDeque::new(),
            held_walk_dir: None,
            walk_pending_since: None,
            last_frame: Instant::now(),
            backend,
            window: None,
            vulkan: None,
            surface: None,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn run_screen(
        world: WorldState,
        pack: &'a ClassicAssetPack,
        assets: &'a dyn AssetProvider,
        screen: AppScreen,
        login_cfg_template: ConnectConfig,
        client_cfg: ClientConfig,
        config_path: PathBuf,
        mode: ViewportMode,
        style: VisualStyle,
        backend: RenderBackend,
    ) -> Result<()> {
        let event_loop = EventLoop::new()?;
        let mut app = Self::new_session(
            world,
            pack,
            assets,
            screen,
            login_cfg_template,
            client_cfg,
            config_path,
            mode,
            style,
            backend,
        );
        event_loop.run_app(&mut app)?;
        app.shutdown();
        Ok(())
    }

    pub fn shutdown(mut self) {
        if self.world.automap.dirty {
            let _ = self.world.automap.save_to_dir(&self.automap_dir);
        }
        if let AppScreen::InGame(net) = self.screen {
            net.shutdown();
        }
    }

    fn sync_action_state(&mut self) {
        self.action_state = if self.console.popup.is_some() {
            ActionState::ContextMenu
        } else if !matches!(self.console.active_overlay, ActiveOverlay::None)
            || self.world.outfit_dialog.is_some()
            || self.world.text_dialog.is_some()
        {
            ActionState::Modal
        } else if matches!(self.console.targeting, TargetingKind::UseWith { .. }) {
            ActionState::UseWith
        } else if matches!(self.console.targeting, TargetingKind::TradeWith { .. }) {
            ActionState::TradeWith
        } else if self.drag_source.is_some() {
            ActionState::Drag
        } else if self.console.show_help_modal {
            ActionState::Help
        } else if self.modifiers.shift_key() {
            ActionState::Look
        } else {
            ActionState::None
        };
        if let Some(w) = &self.window {
            w.set_cursor(self.action_state.cursor_icon());
        }
    }

    fn reset_tooltip_timer(&mut self) {
        self.mouse_move_tick = self.console.anim_tick;
        self.console.tooltip_text = None;
    }

    fn compute_hover_tooltip(&self) -> Option<String> {
        let (px, py) = self.cursor_px;
        for &(fm, r) in &self.layout.fight_mode_btns {
            if r.contains(px, py) {
                return Some(match fm {
                    1 => "Full Attack",
                    2 => "Balanced",
                    _ => "Full Defense",
                }.to_owned());
            }
        }
        if self.layout.stand_btn.is_some_and(|r| r.contains(px, py)) {
            return Some("Stand while fighting".to_owned());
        }
        if self.layout.chase_btn.is_some_and(|r| r.contains(px, py)) {
            return Some("Chase opponent".to_owned());
        }
        if self.layout.safe_btn.is_some_and(|r| r.contains(px, py)) {
            return Some("Safe fight mode".to_owned());
        }
        if self.layout.stop_btn.is_some_and(|r| r.contains(px, py)) {
            return Some("Stop current action".to_owned());
        }
        if self.layout.options_btn.is_some_and(|r| r.contains(px, py)) {
            return Some("Options".to_owned());
        }
        if self.layout.help_btn.is_some_and(|r| r.contains(px, py)) {
            return Some("Help".to_owned());
        }
        if self.layout.skills_btn.is_some_and(|r| r.contains(px, py)) {
            return Some("Skills (Ctrl+S)".to_owned());
        }
        if self.layout.battle_btn.is_some_and(|r| r.contains(px, py)) {
            return Some("Battle (Ctrl+B)".to_owned());
        }
        if self.layout.vip_btn.is_some_and(|r| r.contains(px, py)) {
            return Some("VIP List (Ctrl+P)".to_owned());
        }
        if self.layout.logout_btn.is_some_and(|r| r.contains(px, py)) {
            return Some("Logout".to_owned());
        }
        if self.layout.minimap_zoom_in.is_some_and(|r| r.contains(px, py)) {
            return Some("Zoom in automap".to_owned());
        }
        if self.layout.minimap_zoom_out.is_some_and(|r| r.contains(px, py)) {
            return Some("Zoom out automap".to_owned());
        }
        if self.layout.minimap_floor_up.is_some_and(|r| r.contains(px, py)) {
            return Some("Move automap up".to_owned());
        }
        if self.layout.minimap_floor_down.is_some_and(|r| r.contains(px, py)) {
            return Some("Move automap down".to_owned());
        }
        if self.layout.minimap_centre.is_some_and(|r| r.contains(px, py)) {
            return Some("Centre automap".to_owned());
        }
        if self.layout.overlays.open_channels_btn.is_some_and(|r| r.contains(px, py)) {
            return Some("Open channel (Ctrl+O)".to_owned());
        }
        if self.layout.overlays.close_channel_btn.is_some_and(|r| r.contains(px, py)) {
            return Some("Close channel".to_owned());
        }
        if self.layout.overlays.ignore_btn.is_some_and(|r| r.contains(px, py)) {
            return Some("Ignore list (Ctrl+I)".to_owned());
        }
        if self.layout.overlays.server_msgs_btn.is_some_and(|r| r.contains(px, py)) {
            return Some("Show server messages".to_owned());
        }
        if self.layout.volume_btn.is_some_and(|r| r.contains(px, py)) {
            return Some(match self.console.speech_mode {
                2 => "Whisper",
                3 => "Yell",
                _ => "Say",
            }.to_owned());
        }
        None
    }

    pub fn tick_and_drain(&mut self, dt_ms: u32) -> bool {
        let dt_ms = dt_ms.clamp(1, 250);
        self.world.tick(dt_ms);
        self.anim_accum_ms = self.anim_accum_ms.saturating_add(dt_ms);
        if self.anim_accum_ms >= 100 {
            let steps = self.anim_accum_ms / 100;
            self.console.anim_tick = self.console.anim_tick.wrapping_add(steps as u64);
            self.anim_accum_ms %= 100;
        }
        self.fps_accum_ms = self.fps_accum_ms.saturating_add(dt_ms);
        if self.fps_accum_ms >= 500 {
            self.console.fps_value =
                (self.fps_accum_frames as f32 * 1000.0) / (self.fps_accum_ms as f32);
            self.fps_accum_frames = 0;
            self.fps_accum_ms = 0;
        }
        // `CLI-09` (`0x4469b0`): hover tooltip triggers after exactly 10 idle ticks.
        if self.console.tooltip_text.is_none()
            && self.console.anim_tick.saturating_sub(self.mouse_move_tick) >= 10
        {
            self.console.tooltip_text = self.compute_hover_tooltip();
        }
        self.sync_action_state();
        let dirty = self.drain_net();
        self.try_dispatch_next_walk();
        dirty
    }

    fn request_redraw(&self) {
        if let Some(w) = &self.window {
            w.request_redraw();
        }
    }

    fn try_dispatch_next_walk(&mut self) {
        if !matches!(self.screen, AppScreen::InGame(_)) {
            return;
        }
        if let Some(since) = self.walk_pending_since
            && since.elapsed() >= Duration::from_millis(600)
        {
            self.walk_pending_since = None;
        }
        if self.walk_pending_since.is_some()
            || self
                .world
                .creatures
                .get(self.world.player.id)
                .is_some_and(tibia_world::Creature::is_walking)
        {
            return;
        }
        if let Some(dir) = self.held_walk_dir.or_else(|| self.autowalk_queue.pop_front()) {
            self.walk_pending_since = Some(Instant::now());
            self.send_cmd(ClientMessage::Walk(dir));
        }
    }

    pub fn render_frame(&mut self, width: u32, height: u32) -> FrameBuffer {
        self.console.cursor_px = self.cursor_px;
        match &self.screen {
            AppScreen::Login(ls) => {
                let (frame, ll) = self.renderer.render_login_screen_sized(
                    self.assets,
                    ls,
                    width,
                    height,
                    self.mode,
                    self.style,
                );
                self.login_layout = ll;
                frame
            }
            AppScreen::InGame(_) => {
                let (frame, ui_layout) = self.renderer.render_sized(
                    &self.world,
                    self.assets,
                    &self.projection,
                    self.mode,
                    self.style,
                    &self.console,
                    width,
                    height,
                );
                self.layout = ui_layout;
                frame
            }
        }
    }

    pub fn web_mouse_move(&mut self, px: i32, py: i32) {
        self.cursor_px = (px, py);
        self.reset_tooltip_timer();
    }

    pub fn web_mouse_down(&mut self, px: i32, py: i32, button: u8) {
        self.cursor_px = (px, py);
        self.reset_tooltip_timer();
        if matches!(self.screen, AppScreen::InGame(_)) {
            if button == 0 {
                self.press_px = (px, py);
                self.drag_source = self.hit_item_at(px, py, true);
            } else if button == 2 {
                self.handle_right_click(px, py);
            }
        }
    }

    pub fn web_mouse_up(&mut self, px: i32, py: i32, button: u8) -> bool {
        self.cursor_px = (px, py);
        self.reset_tooltip_timer();
        if button != 0 {
            return false;
        }
        if matches!(self.screen, AppScreen::Login(_)) {
            return self.handle_login_click(px, py);
        }
        let drag_dist = (px - self.press_px.0).abs().max((py - self.press_px.1).abs());
        if let Some(src) = self.drag_source.take()
            && drag_dist > 3
        {
            let dst = self
                .hit_item_at(px, py, false)
                .map(|d| d.from)
                .or_else(|| self.viewport_pos_at(px, py))
                .or_else(|| {
                    self.layout
                        .equip_slots
                        .iter()
                        .find(|(_, r)| r.contains(px, py))
                        .map(|(s, _)| Position::new(0xFFFF, *s as u16, 0))
                });
            if let Some(to) = dst
                && to != src.from
            {
                if src.stackable && src.count > 1 && !self.modifiers.control_key() && !self.modifiers.shift_key() {
                    self.console.active_overlay = ActiveOverlay::MoveQty {
                        from: src.from,
                        item_id: src.item_id,
                        stack_pos: src.stack_pos,
                        to,
                        count: src.count,
                        max_count: src.count,
                    };
                    return false;
                }
                let count = if src.stackable && self.modifiers.control_key() {
                    src.count
                } else {
                    1
                };
                self.send_cmd(ClientMessage::MoveItem {
                    from: src.from,
                    item_id: src.item_id,
                    stack_pos: src.stack_pos,
                    to,
                    count,
                });
                return false;
            }
        } else {
            self.drag_source = None;
        }
        self.handle_left_click(px, py);
        false
    }

    pub fn web_wheel(&mut self, px: i32, py: i32, lines: i32) {
        if !matches!(self.screen, AppScreen::InGame(_)) || lines == 0 {
            return;
        }
        if let Some(r) = self.layout.battle_rect
            && r.contains(px, py)
        {
            self.console.battle_scroll = (self.console.battle_scroll as i32 - lines).max(0) as usize;
        } else if let Some(r) = self.layout.skills_rect
            && r.contains(px, py)
        {
            self.console.skills_scroll = (self.console.skills_scroll as i32 - lines).max(0) as usize;
        } else if let Some(r) = self.layout.console_rect
            && r.contains(px, py)
        {
            self.console.console_scroll = (self.console.console_scroll as i32 + lines).clamp(0, 200) as usize;
        }
    }

    pub fn web_key_up(&mut self, key: &str) {
        let dir = match key {
            "ArrowUp" => Some(Direction::North),
            "ArrowRight" => Some(Direction::East),
            "ArrowDown" => Some(Direction::South),
            "ArrowLeft" => Some(Direction::West),
            _ => None,
        };
        if let Some(d) = dir
            && self.held_walk_dir == Some(d)
        {
            self.held_walk_dir = None;
        } else if key.is_empty() {
            self.held_walk_dir = None;
        }
    }

    pub fn web_key(&mut self, key: &str, ctrl: bool, shift: bool) {
        if matches!(self.screen, AppScreen::Login(_)) {
            if let AppScreen::Login(ls) = &mut self.screen {
                match key {
                    "Tab" => ls.focused_field = (ls.focused_field + 1) % 4,
                    "Backspace" => match ls.focused_field {
                        0 => { ls.account.pop(); }
                        1 => { ls.password.pop(); }
                        2 => { ls.host.pop(); }
                        _ => { ls.port.pop(); }
                    },
                    "ArrowUp" => {
                        if let LoginModal::CharacterList { selected_idx, .. } = &mut ls.modal {
                            *selected_idx = selected_idx.saturating_sub(1);
                        }
                    }
                    "ArrowDown" => {
                        if let LoginModal::CharacterList { characters, selected_idx, .. } = &mut ls.modal
                            && !characters.is_empty()
                        {
                            *selected_idx = (*selected_idx + 1).min(characters.len() - 1);
                        }
                    }
                    "Enter" => {
                        let act = match &ls.modal {
                            LoginModal::None => { ls.modal = LoginModal::EnterGame; 0 }
                            LoginModal::EnterGame => 1,
                            LoginModal::CharacterList { .. } => 2,
                            _ => { ls.modal = LoginModal::None; 0 }
                        };
                        if act == 1 { self.try_login_auth(); }
                        else if act == 2 { self.try_enter_character(); }
                    }
                    "Escape" => {
                        ls.modal = if matches!(ls.modal, LoginModal::CharacterList { .. }) {
                            LoginModal::EnterGame
                        } else {
                            LoginModal::None
                        };
                    }
                    s if s.chars().count() == 1 && matches!(ls.modal, LoginModal::EnterGame) => {
                        match ls.focused_field {
                            0 => ls.account.push_str(s),
                            1 => ls.password.push_str(s),
                            2 => ls.host.push_str(s),
                            _ => ls.port.push_str(s),
                        }
                    }
                    _ => {}
                }
            }
            return;
        }

        // In-game keyboard dispatch shared with web browser mode.
        if let Some(dir) = match key {
            "ArrowUp" => Some(Direction::North),
            "ArrowRight" => Some(Direction::East),
            "ArrowDown" => Some(Direction::South),
            "ArrowLeft" => Some(Direction::West),
            _ => None,
        } {
            if ctrl {
                self.send_cmd(ClientMessage::Turn(dir));
            } else {
                self.autowalk_queue.clear();
                self.held_walk_dir = Some(dir);
                self.try_dispatch_next_walk();
            }
            return;
        }
        if let Some(fidx) = key.strip_prefix('F').and_then(|n| n.parse::<usize>().ok()).filter(|&n| (1..=12).contains(&n)).map(|n| n - 1) {
            let mod_bank = if ctrl { 2 } else if shift { 1 } else { 0 };
            let slot_idx = mod_bank * 12 + fidx;
            if let Some(hk) = self.client_cfg.hotkeys.get(slot_idx).cloned()
                && !hk.text.is_empty()
            {
                if hk.auto_send { self.submit_chat_line(hk.text); }
                else { self.console.input_buffer = hk.text; }
                return;
            }
            if mod_bank == 0 && fidx == 0 { self.toggle_viewport_mode(); }
            else if mod_bank == 0 && fidx == 1 { self.toggle_visual_style(); }
            return;
        }
        if self.handle_overlay_text_key(key) {
            return;
        }
        match key {
            "Escape" => {
                if self.console.popup.take().is_some() {
                } else if !matches!(self.console.targeting, TargetingKind::None) {
                    self.console.targeting = TargetingKind::None;
                } else if self.world.outfit_dialog.take().is_some() {
                    self.console.outfit_editor = None;
                } else if !matches!(self.console.active_overlay, ActiveOverlay::None) {
                    self.console.active_overlay = ActiveOverlay::None;
                } else if !self.autowalk_queue.is_empty() {
                    self.autowalk_queue.clear();
                    self.send_cmd(ClientMessage::CancelMove);
                } else if !self.console.input_buffer.is_empty() {
                    self.console.input_buffer.clear();
                } else if self.world.player.attack_target.take().is_some() {
                    self.send_cmd(ClientMessage::Attack(0));
                }
            }
            "Backspace" => { self.console.input_buffer.pop(); }
            "Enter" => {
                if !self.console.input_buffer.is_empty() {
                    let text = std::mem::take(&mut self.console.input_buffer);
                    self.submit_chat_line(text);
                }
            }
            " " => {
                if self.console.input_buffer.len() < 120 {
                    self.console.input_buffer.push(' ');
                }
            }
            s if ctrl && s.chars().count() == 1 => {
                self.handle_ctrl_shortcut(s);
            }
            s if s.chars().count() == 1 && self.console.input_buffer.len() < 120 => {
                self.console.input_buffer.push_str(s);
            }
            _ => {}
        }
    }

    fn handle_login_click(&mut self, px: i32, py: i32) -> bool {
        if let Some(r) = self.login_layout.exit_game_btn
            && r.contains(px, py)
        {
            return true;
        }
        if let Some(r) = self.login_layout.enter_game_btn
            && r.contains(px, py)
        {
            if let AppScreen::Login(ls) = &mut self.screen {
                ls.modal = LoginModal::EnterGame;
            }
            return false;
        }
        if let Some(r) = self.login_layout.options_btn
            && r.contains(px, py)
        {
            if let AppScreen::Login(ls) = &mut self.screen {
                ls.modal = LoginModal::Options;
            }
            return false;
        }
        if let Some(r) = self.login_layout.info_btn
            && r.contains(px, py)
        {
            if let AppScreen::Login(ls) = &mut self.screen {
                ls.modal = LoginModal::Info;
            }
            return false;
        }
        if let Some(r) = self.login_layout.opt_toggle_style_btn
            && r.contains(px, py)
        {
            self.toggle_visual_style();
            return false;
        }
        if let Some(r) = self.login_layout.opt_toggle_viewport_btn
            && r.contains(px, py)
        {
            self.toggle_viewport_mode();
            return false;
        }
        if let Some(r) = self.login_layout.cancel_btn
            && r.contains(px, py)
        {
            if let AppScreen::Login(ls) = &mut self.screen {
                ls.modal = if matches!(ls.modal, LoginModal::CharacterList { .. }) {
                    LoginModal::EnterGame
                } else {
                    LoginModal::None
                };
            }
            return false;
        }
        if let Some(r) = self.login_layout.ok_btn
            && r.contains(px, py)
        {
            let mode_kind = match &self.screen {
                AppScreen::Login(ls) => match &ls.modal {
                    LoginModal::EnterGame => 1,
                    LoginModal::CharacterList { .. } => 2,
                    _ => 3,
                },
                _ => 0,
            };
            match mode_kind {
                1 => self.try_login_auth(),
                2 => self.try_enter_character(),
                3 => {
                    if let AppScreen::Login(ls) = &mut self.screen {
                        ls.modal = LoginModal::None;
                    }
                }
                _ => {}
            }
            return false;
        }
        if let AppScreen::Login(ls) = &mut self.screen {
            for &(idx, r) in &self.login_layout.char_entries {
                if r.contains(px, py)
                    && let LoginModal::CharacterList { selected_idx, .. } = &mut ls.modal
                {
                    *selected_idx = idx;
                }
            }
            if let Some(r) = self.login_layout.account_field
                && r.contains(px, py)
            {
                ls.focused_field = 0;
            } else if let Some(r) = self.login_layout.password_field
                && r.contains(px, py)
            {
                ls.focused_field = 1;
            } else if let Some(r) = self.login_layout.host_field
                && r.contains(px, py)
            {
                ls.focused_field = 2;
            } else if let Some(r) = self.login_layout.port_field
                && r.contains(px, py)
            {
                ls.focused_field = 3;
            }
        }
        false
    }

    fn handle_ctrl_shortcut(&mut self, s: &str) -> bool {
        match s {
            "s" | "S" => {
                self.console.show_skills = !self.console.show_skills;
                true
            }
            "b" | "B" => {
                self.console.show_battle = !self.console.show_battle;
                true
            }
            "p" | "P" => {
                self.console.show_vip = !self.console.show_vip;
                true
            }
            "o" | "O" => {
                self.send_cmd(ClientMessage::RequestChannels);
                self.console.active_overlay = ActiveOverlay::Channels {
                    selected: 0,
                    private_name: String::new(),
                };
                true
            }
            "k" | "K" => {
                self.console.config_snapshot = self.client_cfg.clone();
                self.console.active_overlay = ActiveOverlay::Hotkeys { tab: 0, selected: 0 };
                true
            }
            "i" | "I" => {
                self.console.config_snapshot = self.client_cfg.clone();
                self.console.active_overlay = ActiveOverlay::IgnoreList {
                    input: String::new(),
                    selected: 0,
                };
                true
            }
            "z" | "Z" => {
                self.console.active_overlay = ActiveOverlay::BugReport {
                    text: String::new(),
                };
                true
            }
            "r" | "R" => {
                self.console.active_overlay = ActiveOverlay::RuleViolationReport {
                    text: String::new(),
                };
                true
            }
            "y" | "Y" => {
                self.console.active_overlay = ActiveOverlay::RuleViolationList {
                    selected: 0,
                    reason_idx: 0,
                    action_idx: 0,
                    comment: String::new(),
                    ip_ban: false,
                };
                true
            }
            _ => false,
        }
    }

    fn handle_overlay_text_key(&mut self, key: &str) -> bool {
        match &mut self.console.active_overlay {
            ActiveOverlay::IgnoreList { input, .. } => {
                match key {
                    "Escape" => self.console.active_overlay = ActiveOverlay::None,
                    "Backspace" => { input.pop(); }
                    " " => input.push(' '),
                    s if s.chars().count() == 1 && input.len() < 32 => input.push_str(s),
                    _ => {}
                }
                true
            }
            ActiveOverlay::BugReport { text }
            | ActiveOverlay::RuleViolationReport { text } => {
                match key {
                    "Escape" => self.console.active_overlay = ActiveOverlay::None,
                    "Backspace" => { text.pop(); }
                    " " => text.push(' '),
                    "Enter" => text.push('\n'),
                    s if s.chars().count() == 1 && text.len() < 240 => text.push_str(s),
                    _ => {}
                }
                true
            }
            ActiveOverlay::RuleViolationList { comment, .. } => {
                match key {
                    "Escape" => self.console.active_overlay = ActiveOverlay::None,
                    "Backspace" => { comment.pop(); }
                    " " => comment.push(' '),
                    s if s.chars().count() == 1 && comment.len() < 120 => comment.push_str(s),
                    _ => {}
                }
                true
            }
            _ => false,
        }
    }

    fn save_config(&mut self) {
        self.client_cfg.classic_control = self.console.classic_control;
        self.client_cfg.show_light = self.console.show_light;
        self.client_cfg.show_names = self.console.show_names;
        self.client_cfg.viewport_extended = matches!(self.mode, ViewportMode::ExtendedFogOfWar { .. });
        self.client_cfg.hd_enhanced = self.style == VisualStyle::HdEnhanced;
        self.console.config_snapshot = self.client_cfg.clone();
        let _ = self.client_cfg.save_to(&self.config_path);
    }

    fn frame_logical_size(&self) -> (u32, u32) {
        (1280, 720)
    }

    fn map_window_to_fb(&self, wx: f64, wy: f64) -> (i32, i32) {
        (wx as i32, wy as i32)
    }

    fn drain_net(&mut self) -> bool {
        let mut dirty = false;
        let mut cancel_walk = false;
        let mut clear_autowalk = false;
        let mut walk_ack = false;
        let mut opened_outfit = None;
        let mut opened_text = None;
        if let AppScreen::InGame(net) = &self.screen {
            while let Ok(msgs) = net.rx.try_recv() {
                for m in msgs {
                    match &m {
                        ServerMessage::CancelWalk { .. } => {
                            cancel_walk = true;
                            walk_ack = true;
                        }
                        ServerMessage::MoveCreature { .. } | ServerMessage::MapSlice { .. } => {
                            walk_ack = true;
                        }
                        ServerMessage::MapDescription { .. } | ServerMessage::FloorChange { .. } => {
                            walk_ack = true;
                            clear_autowalk = true;
                        }
                        _ => {}
                    }
                    if let ServerMessage::OutfitDialog { current, .. } = &m {
                        opened_outfit = Some(*current);
                    }
                    if let ServerMessage::EditText { text, .. } = &m {
                        opened_text = Some(text.clone());
                    }
                    if let ServerMessage::EditList { text, .. } = &m {
                        opened_text = Some(text.clone());
                    }
                    self.world.apply_message_with_dat(m, Some(&self.pack.dat));
                }
                dirty = true;
            }
        }
        if walk_ack {
            self.walk_pending_since = None;
        }
        if cancel_walk {
            self.held_walk_dir = None;
            self.autowalk_queue.clear();
        } else if clear_autowalk {
            self.autowalk_queue.clear();
        }
        if let Some(cur) = opened_outfit {
            self.console.outfit_editor = Some(OutfitEditorState {
                draft: cur,
                preview_dir: Direction::South,
                active_part: 0,
            });
        }
        if let Some(txt) = opened_text {
            self.console.text_draft = txt;
        }
        dirty
    }

    fn send_cmd(&self, cmd: ClientMessage) {
        if let AppScreen::InGame(net) = &self.screen {
            let _ = net.tx.send(cmd);
        }
    }

    fn toggle_mode(&mut self) {
        // Enhanced-only mode: keep full-bleed GPU viewport active.
        self.mode = ViewportMode::ExtendedFogOfWar { cols: 17, rows: 13 };
        self.style = VisualStyle::HdEnhanced;
    }

    fn toggle_viewport_mode(&mut self) {
        self.toggle_mode();
    }

    fn toggle_visual_style(&mut self) {
        self.toggle_mode();
    }

    fn draw(&mut self) {
        let Some(size) = self.window.as_ref().map(|w| w.inner_size()) else {
            return;
        };
        if size.width == 0 || size.height == 0 {
            return;
        }
        self.console.cursor_px = self.cursor_px;
        if matches!(self.screen, AppScreen::InGame(_))
            && let Some(vk) = self.vulkan.as_mut()
        {
            let (map_fb, ui_fb, spec, ui_layout) = self.renderer.render_composed_sized(
                &self.world,
                self.assets,
                &self.projection,
                self.mode,
                self.style,
                &self.console,
                size.width,
                size.height,
            );
            self.layout = ui_layout;
            self.fps_accum_frames = self.fps_accum_frames.saturating_add(1);
            vk.resize(size.width, size.height);
            if vk.present_composed(map_fb, ui_fb, spec).is_ok() {
                return;
            }
        }
        let fb = self.render_frame(size.width, size.height);
        self.fps_accum_frames = self.fps_accum_frames.saturating_add(1);
        let smooth = self.style == VisualStyle::HdEnhanced;
        if let Some(vk) = self.vulkan.as_mut() {
            vk.resize(size.width, size.height);
            if vk.present(&fb, smooth).is_ok() {
                return;
            }
        }
        if let Some(surface) = self.surface.as_mut()
            && let (Some(nz_w), Some(nz_h)) =
                (NonZeroU32::new(size.width), NonZeroU32::new(size.height))
            && surface.resize(nz_w, nz_h).is_ok()
            && let Ok(mut buf) = surface.buffer_mut()
        {
            fb.blit_to_xrgb_exact(&mut buf, size.width, size.height);
            let _ = buf.present();
        }
    }

    fn viewport_pos_at(&self, px: i32, py: i32) -> Option<Position> {
        let vr = self.layout.viewport_rect?;
        if !vr.contains(px, py)
            || vr.w <= 0
            || vr.h <= 0
            || self.layout.cols == 0
            || self.layout.rows == 0
        {
            return None;
        }
        let half_x = (self.layout.cols / 2) as i32;
        let half_y = (self.layout.rows / 2) as i32;
        if self.layout.map_uv_size.0 > 0.0 && self.layout.map_uv_size.1 > 0.0 {
            let tile_px = self.assets.tile_size_px().max(1) as f32;
            let u = (px - vr.x) as f32 / vr.w as f32;
            let v = (py - vr.y) as f32 / vr.h as f32;
            let mx = self.layout.map_uv_origin.0 + u * self.layout.map_uv_size.0;
            let my = self.layout.map_uv_origin.1 + v * self.layout.map_uv_size.1;
            let vx = (mx / tile_px).floor() as i32;
            let vy = (my / tile_px).floor() as i32;
            let vx = vx.clamp(0, self.layout.cols as i32 - 1);
            let vy = vy.clamp(0, self.layout.rows as i32 - 1);
            return Some(self.layout.center_pos.offset(vx - half_x, vy - half_y));
        }
        let vx = (((px - vr.x) * self.layout.cols as i32) / vr.w)
            .clamp(0, self.layout.cols as i32 - 1);
        let vy = (((py - vr.y) * self.layout.rows as i32) / vr.h)
            .clamp(0, self.layout.rows as i32 - 1);
        Some(self.layout.center_pos.offset(vx - half_x, vy - half_y))
    }

    fn creature_at_pos(&self, pos: Position) -> Option<u32> {
        let tile = self.world.map.get_tile(pos)?;
        tile.things.iter().rev().find_map(|t| match *t {
            TileThing::Creature(cid) => Some(cid),
            TileThing::Item(_) => None,
        })
    }

    fn hit_item_at(&self, px: i32, py: i32, only_moveable_on_map: bool) -> Option<DragSource> {
        for &(slot, rect) in &self.layout.equip_slots {
            if rect.contains(px, py)
                && let Some(it) = self.world.player.inventory_slot(slot)
            {
                let stackable = self
                    .assets
                    .thing(ThingCategory::Item, ThingId(it.id as u32))
                    .is_some_and(|m| m.flags.stackable);
                return Some(DragSource {
                    from: Position::new(0xFFFF, slot as u16, 0),
                    item_id: it.id,
                    stack_pos: 0,
                    count: if stackable { it.count_or_subtype.max(1) } else { 1 },
                    stackable,
                });
            }
        }
        for &(cid, slot, item_id, rect) in &self.layout.container_slots {
            if rect.contains(px, py) {
                let it = self
                    .world
                    .player
                    .containers
                    .get(&cid)
                    .and_then(|c| c.items.get(slot as usize))
                    .copied();
                let stackable = self
                    .assets
                    .thing(ThingCategory::Item, ThingId(item_id as u32))
                    .is_some_and(|m| m.flags.stackable);
                let count = if stackable {
                    it.map_or(1, |x| x.count_or_subtype.max(1))
                } else {
                    1
                };
                return Some(DragSource {
                    from: Position::new(0xFFFF, 0x40 + cid as u16, slot),
                    item_id,
                    stack_pos: slot,
                    count,
                    stackable,
                });
            }
        }
        if let Some(pos) = self.viewport_pos_at(px, py)
            && let Some(tile) = self.world.map.get_tile(pos)
        {
            // Classic 7.72 tile order: [Ground, Border, OnBottom, OnTop, Creature, CommonTop..CommonBottom].
            let is_top_layer = |id: u16| {
                self.assets
                    .thing(ThingCategory::Item, ThingId(id as u32))
                    .is_some_and(|m| {
                        m.flags.is_ground()
                            || m.flags.ground_border
                            || m.flags.on_bottom
                            || m.flags.on_top
                    })
            };
            let picked = if only_moveable_on_map {
                // `GetTopMoveObject` (`0x4b6a00`): first common item (skipping layers 0..=3 & creatures).
                tile.things.iter().enumerate().find_map(|(i, t)| match *t {
                    TileThing::Item(it) if !is_top_layer(it.id) => Some((i, it)),
                    _ => None,
                })
            } else {
                // `GetTopUseObject` (`0x4b73a0`): prefer `force_use`, then first non-splash common item,
                // then any common item, else last non-creature item.
                tile.things
                    .iter()
                    .enumerate()
                    .find_map(|(i, t)| match *t {
                        TileThing::Item(it)
                            if self
                                .assets
                                .thing(ThingCategory::Item, ThingId(it.id as u32))
                                .is_some_and(|m| m.flags.force_use) =>
                        {
                            Some((i, it))
                        }
                        _ => None,
                    })
                    .or_else(|| {
                        tile.things.iter().enumerate().find_map(|(i, t)| match *t {
                            TileThing::Item(it)
                                if !is_top_layer(it.id)
                                    && self
                                        .assets
                                        .thing(ThingCategory::Item, ThingId(it.id as u32))
                                        .is_none_or(|m| !m.flags.fluid) =>
                            {
                                Some((i, it))
                            }
                            _ => None,
                        })
                    })
                    .or_else(|| {
                        tile.things.iter().enumerate().find_map(|(i, t)| match *t {
                            TileThing::Item(it) if !is_top_layer(it.id) => Some((i, it)),
                            _ => None,
                        })
                    })
                    .or_else(|| {
                        tile.things.iter().enumerate().rev().find_map(|(i, t)| match *t {
                            TileThing::Item(it) => Some((i, it)),
                            TileThing::Creature(_) => None,
                        })
                    })
            };
            if let Some((idx, it)) = picked {
                let meta = self.assets.thing(ThingCategory::Item, ThingId(it.id as u32));
                if only_moveable_on_map {
                    let m = meta?;
                    if m.flags.is_ground() || m.flags.not_moveable {
                        return None;
                    }
                }
                let stackable = meta.is_some_and(|m| m.flags.stackable);
                return Some(DragSource {
                    from: pos,
                    item_id: it.id,
                    stack_pos: idx as u8,
                    count: if stackable { it.count_or_subtype.max(1) } else { 1 },
                    stackable,
                });
            }
        }
        None
    }

    fn open_popup_for_click(&mut self, px: i32, py: i32) {
        // 1. Minimap context menu -> Add Mark
        if let Some(mr) = self.layout.minimap_rect
            && mr.contains(px, py)
            && self.layout.minimap_cell > 0
        {
            let cell = self.layout.minimap_cell;
            let dx = (px - (mr.x + mr.w / 2)) / cell;
            let dy = (py - (mr.y + mr.h / 2)) / cell;
            let target = self.layout.minimap_center.offset(dx, dy);
            self.console.popup = Some(PopupMenuState {
                x: px,
                y: py,
                target_pos: Some(target),
                target_item: None,
                items: vec![
                    ("Add Mark".to_owned(), PopupAction::AddMark(target)),
                    ("Cancel".to_owned(), PopupAction::Cancel),
                ],
            });
            return;
        }

        // 2. VIP list entry context menu
        for (vid, vname, vr) in &self.layout.overlays.vip_entries {
            if vr.contains(px, py) {
                self.console.popup = Some(PopupMenuState {
                    x: px,
                    y: py,
                    target_pos: None,
                    target_item: None,
                    items: vec![
                        (format!("Message to {vname}"), PopupAction::MessagePlayer(vname.clone())),
                        ("Remove from VIP".to_owned(), PopupAction::RemoveVip(*vid)),
                        ("Cancel".to_owned(), PopupAction::Cancel),
                    ],
                });
                return;
            }
        }

        // 3. Item / creature / self context menu
        let mut items = Vec::new();
        let target_item = self.hit_item_at(px, py, false).map(|s| (s.from, s.item_id, s.stack_pos));
        let target_pos = self.viewport_pos_at(px, py);
        if let Some((_, item_id, _)) = target_item {
            let meta = self.assets.thing(ThingCategory::Item, ThingId(item_id as u32));
            items.push(("Look".to_owned(), PopupAction::Look));
            items.push(("Use".to_owned(), PopupAction::Use));
            if meta.is_some_and(|m| m.flags.multi_use) {
                items.push(("Use with...".to_owned(), PopupAction::UseWith));
            }
            if meta.is_some_and(|m| m.flags.rotateable) {
                items.push(("Rotate".to_owned(), PopupAction::Rotate));
            }
            items.push(("Trade with...".to_owned(), PopupAction::TradeWith));
        } else if target_pos.is_some() {
            items.push(("Look".to_owned(), PopupAction::Look));
        }

        if let Some(pos) = target_pos
            && let Some(cid) = self.creature_at_pos(pos)
        {
            if cid == self.world.player.id {
                items.push(("Set Outfit".to_owned(), PopupAction::SetOutfit));
                items.push(("Leave Party".to_owned(), PopupAction::LeaveParty));
            } else if let Some(cr) = self.world.creatures.get(cid) {
                let name = cr.name.clone();
                items.push(("Attack".to_owned(), PopupAction::Attack(cid)));
                items.push(("Follow".to_owned(), PopupAction::Follow(cid)));
                items.push((format!("Message to {name}"), PopupAction::MessagePlayer(name.clone())));
                items.push(("Add to VIP List".to_owned(), PopupAction::AddVip(name)));
                items.push(("Invite to Party".to_owned(), PopupAction::InviteParty(cid)));
                items.push(("Join Party".to_owned(), PopupAction::JoinParty(cid)));
            }
        }
        items.push(("Cancel".to_owned(), PopupAction::Cancel));
        self.console.popup = Some(PopupMenuState {
            x: px,
            y: py,
            target_pos,
            target_item,
            items,
        });
    }

    fn execute_popup_action(&mut self, action: PopupAction, popup: PopupMenuState) {
        match action {
            PopupAction::Look => {
                if let Some(pos) = popup.target_pos.or_else(|| popup.target_item.map(|x| x.0)) {
                    let (item_id, stack_pos) = popup
                        .target_item
                        .map(|x| (x.1, x.2))
                        .unwrap_or((0, 0));
                    self.send_cmd(ClientMessage::LookAt {
                        pos,
                        item_id,
                        stack_pos,
                    });
                }
            }
            PopupAction::Use => {
                if let Some((pos, item_id, stack_pos)) = popup.target_item {
                    self.send_cmd(ClientMessage::UseItem {
                        pos,
                        item_id,
                        stack_pos,
                        index: 0,
                    });
                }
            }
            PopupAction::UseWith => {
                if let Some((from, item_id, stack_pos)) = popup.target_item {
                    self.console.targeting = TargetingKind::UseWith {
                        from,
                        item_id,
                        stack_pos,
                    };
                }
            }
            PopupAction::Rotate => {
                if let Some((pos, item_id, stack_pos)) = popup.target_item {
                    self.send_cmd(ClientMessage::RotateItem {
                        pos,
                        item_id,
                        stack_pos,
                    });
                }
            }
            PopupAction::TradeWith => {
                if let Some((from, item_id, stack_pos)) = popup.target_item {
                    self.console.targeting = TargetingKind::TradeWith {
                        from,
                        item_id,
                        stack_pos,
                    };
                }
            }
            PopupAction::Attack(cid) => {
                self.world.player.attack_target = Some(cid);
                self.send_cmd(ClientMessage::Attack(cid));
            }
            PopupAction::Follow(cid) => {
                self.send_cmd(ClientMessage::Follow(cid));
            }
            PopupAction::SetOutfit => {
                self.send_cmd(ClientMessage::RequestOutfit);
            }
            PopupAction::MessagePlayer(name) => {
                self.world.player.open_private_channel(name.clone());
                self.console.active_tab = ConsoleTab::Private(name.clone());
                self.send_cmd(ClientMessage::OpenPrivateChannel(name));
            }
            PopupAction::AddVip(name) => {
                self.send_cmd(ClientMessage::AddVip(name));
            }
            PopupAction::RemoveVip(vid) => {
                self.world.player.vips.remove(&vid);
                self.send_cmd(ClientMessage::RemoveVip(vid));
            }
            PopupAction::InviteParty(cid) => self.send_cmd(ClientMessage::InviteParty(cid)),
            PopupAction::JoinParty(cid) => self.send_cmd(ClientMessage::JoinParty(cid)),
            PopupAction::LeaveParty => self.send_cmd(ClientMessage::LeaveParty),
            PopupAction::AddMark(pos) => {
                self.console.active_overlay = ActiveOverlay::AddMark {
                    pos,
                    icon: 0,
                    description: String::new(),
                };
            }
            PopupAction::Cancel => {}
        }
    }

    fn logout_to_login(&mut self) {
        if self.world.automap.dirty {
            let _ = self.world.automap.save_to_dir(&self.automap_dir);
        }
        let saved_automap = self.world.automap.clone();
        let old = std::mem::replace(
            &mut self.screen,
            AppScreen::Login(LoginScreenState {
                account: self.login_cfg_template.account_number.to_string(),
                password: String::new(),
                host: self.login_cfg_template.host.clone(),
                port: self.login_cfg_template.login_port.to_string(),
                focused_field: 0,
                status: "Logged out.".to_owned(),
                modal: LoginModal::None,
            }),
        );
        if let AppScreen::InGame(net) = old {
            net.shutdown();
        }
        if let Some(cfg) = &self.login_cfg_cache
            && let AppScreen::Login(ls) = &mut self.screen
        {
            ls.account = cfg.account_number.to_string();
            ls.host = cfg.host.clone();
            ls.port = cfg.login_port.to_string();
        }
        self.autowalk_queue.clear();
        self.held_walk_dir = None;
        self.walk_pending_since = None;
        self.drag_source = None;
        self.console.popup = None;
        self.console.targeting = TargetingKind::None;
        self.console.active_overlay = ActiveOverlay::None;
        self.console.outfit_editor = None;
        self.world = WorldState::new(AwareRange::classic_772());
        self.world.automap = saved_automap;
    }

    fn handle_left_click(&mut self, px: i32, py: i32) {
        // Death modal eats clicks until respawn.
        if self.world.player.id != 0 && self.world.player.stats.hp == 0 {
            if let Some(r) = self.layout.overlays.death_ok_btn
                && r.contains(px, py)
            {
                self.send_cmd(ClientMessage::Talk {
                    mode: 1,
                    target: None,
                    channel: None,
                    text: "/respawn".to_owned(),
                });
            }
            return;
        }

        // 0. Open popup menu eats the click first.
        if let Some(popup) = self.console.popup.take() {
            for (act, r) in &self.layout.overlays.popup_entries {
                if r.contains(px, py) {
                    self.execute_popup_action(act.clone(), popup);
                    return;
                }
            }
            return;
        }

        // 1. Crosshair targeting (`Use with...` / `Trade with...`).
        if !matches!(self.console.targeting, TargetingKind::None) {
            let kind = std::mem::replace(&mut self.console.targeting, TargetingKind::None);
            match kind {
                TargetingKind::UseWith {
                    from,
                    item_id,
                    stack_pos,
                } => {
                    if let Some(pos) = self.viewport_pos_at(px, py)
                        && let Some(cid) = self.creature_at_pos(pos)
                    {
                        self.send_cmd(ClientMessage::UseOnCreature {
                            pos: from,
                            item_id,
                            stack_pos,
                            creature_id: cid,
                        });
                    } else if let Some(dst) = self.hit_item_at(px, py, false) {
                        self.send_cmd(ClientMessage::UseItemWith {
                            from,
                            item_id,
                            from_stack_pos: stack_pos,
                            to: dst.from,
                            to_item_id: dst.item_id,
                            to_stack_pos: dst.stack_pos,
                        });
                    }
                }
                TargetingKind::TradeWith {
                    from,
                    item_id,
                    stack_pos,
                } => {
                    if let Some(pos) = self.viewport_pos_at(px, py)
                        && let Some(cid) = self.creature_at_pos(pos)
                    {
                        self.send_cmd(ClientMessage::RequestTrade {
                            pos: from,
                            item_id,
                            stack_pos,
                            player_id: cid,
                        });
                    }
                }
                TargetingKind::None => {}
            }
            return;
        }

        // 2. Server-driven Set Outfit dialog.
        if let Some(dlg) = self.world.outfit_dialog.clone() {
            let ol = &self.layout.overlays;
            if let Some(r) = ol.outfit_cancel_btn
                && r.contains(px, py)
            {
                self.world.outfit_dialog = None;
                self.console.outfit_editor = None;
                return;
            }
            if let Some(r) = ol.outfit_ok_btn
                && r.contains(px, py)
            {
                if let Some(ed) = self.console.outfit_editor.take() {
                    self.send_cmd(ClientMessage::SetOutfit {
                        outfit: ed.draft,
                        has_addons: false,
                    });
                }
                self.world.outfit_dialog = None;
                return;
            }
            let ed = self.console.outfit_editor.get_or_insert(OutfitEditorState {
                draft: dlg.current,
                preview_dir: Direction::South,
                active_part: 0,
            });
            if let Some(r) = ol.outfit_prev_btn
                && r.contains(px, py)
            {
                ed.draft.look_type = if ed.draft.look_type <= dlg.first_looktype {
                    dlg.last_looktype
                } else {
                    ed.draft.look_type - 1
                };
                return;
            }
            if let Some(r) = ol.outfit_next_btn
                && r.contains(px, py)
            {
                ed.draft.look_type = if ed.draft.look_type >= dlg.last_looktype {
                    dlg.first_looktype
                } else {
                    ed.draft.look_type + 1
                };
                return;
            }
            if let Some(r) = ol.outfit_rotate_btn
                && r.contains(px, py)
            {
                ed.preview_dir = match ed.preview_dir {
                    Direction::North => Direction::East,
                    Direction::East => Direction::South,
                    Direction::South => Direction::West,
                    _ => Direction::North,
                };
                return;
            }
            for &(part, r) in &ol.outfit_part_btns {
                if r.contains(px, py) {
                    ed.active_part = part;
                    return;
                }
            }
            for &(color_idx, r) in &ol.outfit_color_cells {
                if r.contains(px, py) {
                    match ed.active_part {
                        0 => ed.draft.head = color_idx,
                        1 => ed.draft.body = color_idx,
                        2 => ed.draft.legs = color_idx,
                        _ => ed.draft.feet = color_idx,
                    }
                    return;
                }
            }
            return;
        }

        // 3. Server-driven EditText / EditList dialog.
        if let Some(td) = self.world.text_dialog.clone() {
            if let Some(r) = self.layout.overlays.text_cancel_btn
                && r.contains(px, py)
            {
                self.world.text_dialog = None;
                self.console.text_draft.clear();
                return;
            }
            if let Some(r) = self.layout.overlays.text_ok_btn
                && r.contains(px, py)
            {
                let text = std::mem::take(&mut self.console.text_draft);
                self.send_cmd(if td.is_list {
                    ClientMessage::EditListResponse {
                        kind: td.list_kind,
                        window_id: td.window_id,
                        text,
                    }
                } else {
                    ClientMessage::EditTextResponse {
                        window_id: td.window_id,
                        text,
                    }
                });
                self.world.text_dialog = None;
                return;
            }
            return;
        }

        // 4. Client-initiated modals (`ActiveOverlay`).
        let ol = self.layout.overlays.clone();
        match &mut self.console.active_overlay {
            ActiveOverlay::None => {}
            ActiveOverlay::Options => {
                if let Some(r) = self.layout.opt_toggle_style_btn
                    && r.contains(px, py)
                {
                    self.toggle_visual_style();
                    return;
                }
                if let Some(r) = self.layout.opt_toggle_viewport_btn
                    && r.contains(px, py)
                {
                    self.toggle_viewport_mode();
                    return;
                }
                if let Some(r) = ol.opt_classic_ctrl_chk
                    && r.contains(px, py)
                {
                    self.console.classic_control = !self.console.classic_control;
                    return;
                }
                if let Some(r) = ol.opt_light_chk
                    && r.contains(px, py)
                {
                    self.console.show_light = !self.console.show_light;
                    return;
                }
                if let Some(r) = ol.opt_names_chk
                    && r.contains(px, py)
                {
                    self.console.show_names = !self.console.show_names;
                    return;
                }
                if let Some(r) = ol.opt_hotkeys_btn
                    && r.contains(px, py)
                {
                    self.console.active_overlay = ActiveOverlay::Hotkeys { tab: 0, selected: 0 };
                    return;
                }
                if let Some(r) = ol.opt_save_automap_btn
                    && r.contains(px, py)
                {
                    let _ = self.world.automap.save_to_dir(&self.automap_dir);
                    return;
                }
                if let Some(r) = self.layout.modal_close_btn
                    && r.contains(px, py)
                {
                    self.save_config();
                    self.console.active_overlay = ActiveOverlay::None;
                }
                return;
            }
            ActiveOverlay::Help => {
                if let Some(r) = self.layout.modal_close_btn
                    && r.contains(px, py)
                {
                    self.console.active_overlay = ActiveOverlay::None;
                }
                return;
            }
            ActiveOverlay::Channels {
                selected,
                private_name,
            } => {
                for &(idx, r) in &ol.channel_rows {
                    if r.contains(px, py) {
                        *selected = idx;
                        return;
                    }
                }
                if let Some(r) = ol.channel_cancel_btn
                    && r.contains(px, py)
                {
                    self.console.active_overlay = ActiveOverlay::None;
                    return;
                }
                if let Some(r) = ol.channel_open_btn
                    && r.contains(px, py)
                {
                    if !private_name.is_empty() {
                        let target = private_name.clone();
                        self.world.player.open_private_channel(target.clone());
                        self.console.active_tab = ConsoleTab::Private(target.clone());
                        self.send_cmd(ClientMessage::OpenPrivateChannel(target));
                    } else if let Some((cid, _)) = self.world.player.available_channels.get(*selected) {
                        self.send_cmd(ClientMessage::OpenChannel(*cid));
                        self.console.active_tab = ConsoleTab::Channel(*cid);
                    }
                    self.console.active_overlay = ActiveOverlay::None;
                }
                return;
            }
            ActiveOverlay::Hotkeys { tab, selected } => {
                for &(t, r) in &ol.hotkey_tabs {
                    if r.contains(px, py) {
                        *tab = t;
                        return;
                    }
                }
                for &(row, r) in &ol.hotkey_rows {
                    if r.contains(px, py) {
                        *selected = row;
                        return;
                    }
                }
                if let Some(r) = ol.hotkey_autosend_chk
                    && r.contains(px, py)
                {
                    let idx = (*tab as usize) * 12 + (*selected).min(11);
                    if let Some(slot) = self.console.config_snapshot.hotkeys.get_mut(idx) {
                        slot.auto_send = !slot.auto_send;
                    }
                    return;
                }
                if let Some(r) = ol.hotkey_cancel_btn
                    && r.contains(px, py)
                {
                    self.console.config_snapshot = self.client_cfg.clone();
                    self.console.active_overlay = ActiveOverlay::None;
                    return;
                }
                if let Some(r) = ol.hotkey_ok_btn
                    && r.contains(px, py)
                {
                    self.client_cfg = self.console.config_snapshot.clone();
                    self.save_config();
                    self.console.active_overlay = ActiveOverlay::None;
                }
                return;
            }
            ActiveOverlay::MoveQty {
                from,
                item_id,
                stack_pos,
                to,
                count,
                max_count,
            } => {
                if let Some(r) = ol.qty_minus_btn
                    && r.contains(px, py)
                {
                    *count = (*count).saturating_sub(1).max(1);
                    return;
                }
                if let Some(r) = ol.qty_plus_btn
                    && r.contains(px, py)
                {
                    *count = (*count + 1).min(*max_count);
                    return;
                }
                if let Some(r) = ol.qty_slider_rect
                    && r.contains(px, py)
                    && r.w > 24
                {
                    let frac = ((px - (r.x + 12)) as f32 / (r.w - 24) as f32).clamp(0.0, 1.0);
                    *count = (1.0 + frac * (*max_count - 1) as f32).round() as u8;
                    return;
                }
                if let Some(r) = ol.qty_cancel_btn
                    && r.contains(px, py)
                {
                    self.console.active_overlay = ActiveOverlay::None;
                    return;
                }
                if let Some(r) = ol.qty_ok_btn
                    && r.contains(px, py)
                {
                    let cmd = ClientMessage::MoveItem {
                        from: *from,
                        item_id: *item_id,
                        stack_pos: *stack_pos,
                        to: *to,
                        count: *count,
                    };
                    self.console.active_overlay = ActiveOverlay::None;
                    self.send_cmd(cmd);
                }
                return;
            }
            ActiveOverlay::AddVip { name } => {
                if let Some(r) = ol.add_vip_cancel_btn
                    && r.contains(px, py)
                {
                    self.console.active_overlay = ActiveOverlay::None;
                    return;
                }
                if let Some(r) = ol.add_vip_ok_btn
                    && r.contains(px, py)
                {
                    if !name.is_empty() {
                        let n = name.clone();
                        self.send_cmd(ClientMessage::AddVip(n));
                    }
                    self.console.active_overlay = ActiveOverlay::None;
                }
                return;
            }
            ActiveOverlay::AddMark {
                pos,
                icon,
                description,
            } => {
                for &(ic, r) in &ol.mark_icon_btns {
                    if r.contains(px, py) {
                        *icon = ic;
                        return;
                    }
                }
                if let Some(r) = ol.mark_cancel_btn
                    && r.contains(px, py)
                {
                    self.console.active_overlay = ActiveOverlay::None;
                    return;
                }
                if let Some(r) = ol.mark_ok_btn
                    && r.contains(px, py)
                {
                    self.world.automap.add_mark(AutomapMark {
                        pos: *pos,
                        icon: *icon,
                        description: description.clone(),
                    });
                    let _ = self.world.automap.save_to_dir(&self.automap_dir);
                    self.console.active_overlay = ActiveOverlay::None;
                }
                return;
            }
            ActiveOverlay::IgnoreList { input, selected } => {
                for &(idx, r) in &ol.ignore_rows {
                    if r.contains(px, py) {
                        *selected = idx;
                        return;
                    }
                }
                if let Some(r) = ol.ignore_add_btn
                    && r.contains(px, py)
                {
                    let trimmed = input.trim().to_owned();
                    if !trimmed.is_empty()
                        && !self
                            .console
                            .config_snapshot
                            .ignored_players
                            .iter()
                            .any(|x| x.eq_ignore_ascii_case(&trimmed))
                    {
                        self.console.config_snapshot.ignored_players.push(trimmed);
                    }
                    input.clear();
                    return;
                }
                if let Some(r) = ol.ignore_remove_btn
                    && r.contains(px, py)
                {
                    if *selected < self.console.config_snapshot.ignored_players.len() {
                        self.console.config_snapshot.ignored_players.remove(*selected);
                        *selected = selected.saturating_sub(1);
                    }
                    return;
                }
                if let Some(r) = ol.ignore_ok_btn
                    && r.contains(px, py)
                {
                    self.client_cfg.ignored_players =
                        self.console.config_snapshot.ignored_players.clone();
                    self.save_config();
                    self.console.active_overlay = ActiveOverlay::None;
                }
                return;
            }
            ActiveOverlay::BugReport { text } => {
                if let Some(r) = ol.bug_cancel_btn
                    && r.contains(px, py)
                {
                    self.console.active_overlay = ActiveOverlay::None;
                    return;
                }
                if let Some(r) = ol.bug_ok_btn
                    && r.contains(px, py)
                {
                    if !text.trim().is_empty() {
                        let msg = text.trim().to_owned();
                        self.send_cmd(ClientMessage::BugReport(msg));
                    }
                    self.console.active_overlay = ActiveOverlay::None;
                }
                return;
            }
            ActiveOverlay::RuleViolationReport { text } => {
                if let Some(r) = ol.rv_cancel_btn
                    && r.contains(px, py)
                {
                    self.send_cmd(ClientMessage::CancelRuleViolation);
                    self.console.active_overlay = ActiveOverlay::None;
                    return;
                }
                if let Some(r) = ol.rv_ok_btn
                    && r.contains(px, py)
                {
                    if !text.trim().is_empty() {
                        let msg = text.trim().to_owned();
                        self.send_cmd(ClientMessage::ProcessRuleViolation(msg));
                    }
                    self.console.active_overlay = ActiveOverlay::None;
                }
                return;
            }
            ActiveOverlay::RuleViolationList {
                selected,
                reason_idx,
                action_idx,
                comment,
                ip_ban,
            } => {
                for &(idx, r) in &ol.rv_rows {
                    if r.contains(px, py) {
                        *selected = idx;
                        return;
                    }
                }
                if let Some(r) = ol.rv_reason_prev_btn
                    && r.contains(px, py)
                {
                    let len = 32usize;
                    *reason_idx = (*reason_idx + len - 1) % len;
                    return;
                }
                if let Some(r) = ol.rv_reason_next_btn
                    && r.contains(px, py)
                {
                    let len = 32usize;
                    *reason_idx = (*reason_idx + 1) % len;
                    return;
                }
                if let Some(r) = ol.rv_action_prev_btn
                    && r.contains(px, py)
                {
                    let len = 8usize;
                    *action_idx = (*action_idx + len - 1) % len;
                    return;
                }
                if let Some(r) = ol.rv_action_next_btn
                    && r.contains(px, py)
                {
                    let len = 8usize;
                    *action_idx = (*action_idx + 1) % len;
                    return;
                }
                if let Some(r) = ol.rv_ip_ban_chk
                    && r.contains(px, py)
                {
                    *ip_ban = !*ip_ban;
                    return;
                }
                if let Some(r) = ol.rv_process_btn
                    && r.contains(px, py)
                {
                    if let Some(rv) = self.world.rule_violations.get(*selected)
                        && let Some(rep) = rv.reporter.clone()
                    {
                        self.send_cmd(ClientMessage::ProcessRuleViolation(rep));
                    }
                    return;
                }
                if let Some(r) = ol.rv_close_btn
                    && r.contains(px, py)
                {
                    if let Some(rv) = self.world.rule_violations.get(*selected)
                        && let Some(rep) = rv.reporter.clone()
                    {
                        self.send_cmd(ClientMessage::CloseRuleViolation(rep));
                    }
                    return;
                }
                if let Some(r) = ol.rv_ban_btn
                    && r.contains(px, py)
                {
                    let target_name = self
                        .world
                        .rule_violations
                        .get(*selected)
                        .and_then(|rv| rv.reporter.clone())
                        .unwrap_or_default();
                    let reason = *reason_idx as u8;
                    let action = *action_idx as u8;
                    let comment_owned = comment.trim().to_owned();
                    let ip_banishment = *ip_ban;
                    if !target_name.is_empty() {
                        self.send_cmd(ClientMessage::RuleViolationAction {
                            target_name,
                            reason,
                            action,
                            comment: comment_owned,
                            statement_id: 0,
                            ip_banishment,
                        });
                    }
                    self.console.active_overlay = ActiveOverlay::None;
                    return;
                }
                if let Some(r) = ol.rv_cancel_btn
                    && r.contains(px, py)
                {
                    self.console.active_overlay = ActiveOverlay::None;
                }
                return;
            }
        }

        // 5. Console tabs & toolbar icons.
        for (tab, r) in &ol.console_tabs {
            if r.contains(px, py) {
                self.console.active_tab = tab.clone();
                self.console.server_log_tab = matches!(tab, ConsoleTab::ServerLog);
                self.console.console_scroll = 0;
                if let ConsoleTab::Channel(cid) = tab
                    && let Some(ch) = self.world.player.channels.iter_mut().find(|c| c.id == Some(*cid))
                {
                    ch.unread = false;
                } else if let ConsoleTab::Private(name) = tab
                    && let Some(ch) = self.world.player.channels.iter_mut().find(|c| {
                        c.private_target.as_deref().is_some_and(|t| t.eq_ignore_ascii_case(name))
                    })
                {
                    ch.unread = false;
                }
                return;
            }
        }
        if let Some(r) = ol.open_channels_btn
            && r.contains(px, py)
        {
            self.send_cmd(ClientMessage::RequestChannels);
            self.console.active_overlay = ActiveOverlay::Channels {
                selected: 0,
                private_name: String::new(),
            };
            return;
        }
        if let Some(r) = ol.close_channel_btn
            && r.contains(px, py)
        {
            match self.console.active_tab.clone() {
                ConsoleTab::Channel(cid) => {
                    self.world.player.close_channel(cid);
                    self.send_cmd(ClientMessage::CloseChannel(cid));
                    self.console.active_tab = ConsoleTab::Default;
                }
                ConsoleTab::Private(name) => {
                    self.world.player.close_private_channel(&name);
                    self.console.active_tab = ConsoleTab::Default;
                }
                _ => {}
            }
            return;
        }
        if let Some(r) = ol.ignore_btn
            && r.contains(px, py)
        {
            self.console.config_snapshot = self.client_cfg.clone();
            self.console.active_overlay = ActiveOverlay::IgnoreList {
                input: String::new(),
                selected: 0,
            };
            return;
        }
        if let Some(r) = ol.server_msgs_btn
            && r.contains(px, py)
        {
            self.console.active_tab = ConsoleTab::ServerLog;
            self.console.server_log_tab = true;
            return;
        }

        // 6. Trade buttons, VIP Add button.
        if let Some(r) = ol.trade_accept_btn
            && r.contains(px, py)
        {
            self.send_cmd(ClientMessage::AcceptTrade);
            return;
        }
        if let Some(r) = ol.trade_reject_btn
            && r.contains(px, py)
        {
            self.send_cmd(ClientMessage::RejectTrade);
            return;
        }
        if let Some(r) = ol.vip_add_btn
            && r.contains(px, py)
        {
            self.console.active_overlay = ActiveOverlay::AddVip {
                name: String::new(),
            };
            return;
        }

        // 7. Standard sidebar / minimap / console controls.
        if let Some(r) = self.layout.volume_btn
            && r.contains(px, py)
        {
            self.console.speech_mode = match self.console.speech_mode {
                1 => 2,
                2 => 3,
                _ => 1,
            };
            return;
        }
        if let Some(r) = self.layout.compass_rect
            && r.contains(px, py)
        {
            let dx = px - (r.x + r.w / 2);
            let dy = py - (r.y + r.h / 2);
            if dx.abs() >= dy.abs() {
                self.console.minimap_off_x += if dx >= 0 { 4 } else { -4 };
            } else {
                self.console.minimap_off_y += if dy >= 0 { 4 } else { -4 };
            }
            return;
        }
        if let Some(r) = self.layout.minimap_centre
            && r.contains(px, py)
        {
            self.console.minimap_off_x = 0;
            self.console.minimap_off_y = 0;
            self.console.minimap_floor_off = 0;
            return;
        }
        if let Some(r) = self.layout.minimap_zoom_in
            && r.contains(px, py)
        {
            self.console.minimap_zoom = (self.console.minimap_zoom + 1).min(4);
            return;
        }
        if let Some(r) = self.layout.minimap_zoom_out
            && r.contains(px, py)
        {
            self.console.minimap_zoom = (self.console.minimap_zoom - 1).max(1);
            return;
        }
        if let Some(r) = self.layout.minimap_floor_up
            && r.contains(px, py)
        {
            self.console.minimap_floor_off = (self.console.minimap_floor_off - 1).max(-7);
            return;
        }
        if let Some(r) = self.layout.minimap_floor_down
            && r.contains(px, py)
        {
            self.console.minimap_floor_off = (self.console.minimap_floor_off + 1).min(7);
            return;
        }
        if let Some(r) = self.layout.minimap_rect
            && r.contains(px, py)
            && self.layout.minimap_cell > 0
        {
            let cell = self.layout.minimap_cell;
            let dx = (px - (r.x + r.w / 2)) / cell;
            let dy = (py - (r.y + r.h / 2)) / cell;
            let target = self.layout.minimap_center.offset(dx, dy);
            if target.z == self.world.player.position.z
                && let Some(steps) = find_path(
                    &self.world.map,
                    Some(&self.pack.dat),
                    self.world.player.position,
                    target,
                    32,
                )
            {
                self.autowalk_queue = steps
                    .into_iter()
                    .filter_map(autowalk_code_to_dir)
                    .collect();
            }
            return;
        }
        if let Some(r) = self.layout.skills_btn
            && r.contains(px, py)
        {
            self.console.show_skills = !self.console.show_skills;
            return;
        }
        if let Some(r) = self.layout.skills_close_btn
            && r.contains(px, py)
        {
            self.console.show_skills = false;
            return;
        }
        if let Some(r) = self.layout.battle_btn
            && r.contains(px, py)
        {
            self.console.show_battle = !self.console.show_battle;
            return;
        }
        if let Some(r) = self.layout.battle_close_btn
            && r.contains(px, py)
        {
            self.console.show_battle = false;
            return;
        }
        if let Some(r) = self.layout.vip_btn
            && r.contains(px, py)
        {
            self.console.show_vip = !self.console.show_vip;
            return;
        }
        if let Some(r) = self.layout.vip_close_btn
            && r.contains(px, py)
        {
            self.console.show_vip = false;
            return;
        }
        if let Some(r) = self.layout.options_btn
            && r.contains(px, py)
        {
            self.console.active_overlay = if matches!(self.console.active_overlay, ActiveOverlay::Options) {
                ActiveOverlay::None
            } else {
                ActiveOverlay::Options
            };
            return;
        }
        if let Some(r) = self.layout.help_btn
            && r.contains(px, py)
        {
            self.console.active_overlay = if matches!(self.console.active_overlay, ActiveOverlay::Help) {
                ActiveOverlay::None
            } else {
                ActiveOverlay::Help
            };
            return;
        }
        if let Some(r) = self.layout.logout_btn
            && r.contains(px, py)
        {
            self.logout_to_login();
            return;
        }
        if let Some(r) = self.layout.stop_btn
            && r.contains(px, py)
        {
            self.autowalk_queue.clear();
            self.world.player.attack_target = None;
            self.send_cmd(ClientMessage::CancelMove);
            self.send_cmd(ClientMessage::Attack(0));
            return;
        }
        for &(cid, r) in &self.layout.container_close_btns {
            if r.contains(px, py) {
                self.send_cmd(ClientMessage::CloseContainer(cid));
                return;
            }
        }
        for &(cid, r) in &self.layout.container_up_btns {
            if r.contains(px, py) {
                self.send_cmd(ClientMessage::UpContainer(cid));
                return;
            }
        }
        for &(fm, r) in &self.layout.fight_mode_btns {
            if r.contains(px, py) {
                self.world.player.fight_mode = fm;
                self.send_cmd(ClientMessage::SetFightModes {
                    fight_mode: self.world.player.fight_mode,
                    chase_mode: self.world.player.chase_mode,
                    safe_mode: self.world.player.safe_mode,
                });
                return;
            }
        }
        if let Some(r) = self.layout.stand_btn
            && r.contains(px, py)
        {
            self.world.player.chase_mode = 0;
            self.send_cmd(ClientMessage::SetFightModes {
                fight_mode: self.world.player.fight_mode,
                chase_mode: 0,
                safe_mode: self.world.player.safe_mode,
            });
            return;
        }
        if let Some(r) = self.layout.chase_btn
            && r.contains(px, py)
        {
            self.world.player.chase_mode = 1;
            self.send_cmd(ClientMessage::SetFightModes {
                fight_mode: self.world.player.fight_mode,
                chase_mode: 1,
                safe_mode: self.world.player.safe_mode,
            });
            return;
        }
        if let Some(r) = self.layout.safe_btn
            && r.contains(px, py)
        {
            self.world.player.safe_mode ^= 1;
            self.send_cmd(ClientMessage::SetFightModes {
                fight_mode: self.world.player.fight_mode,
                chase_mode: self.world.player.chase_mode,
                safe_mode: self.world.player.safe_mode,
            });
            return;
        }
        for &(cid, r) in &self.layout.battle_entries {
            if r.contains(px, py) {
                let next = if self.world.player.attack_target == Some(cid) {
                    0
                } else {
                    cid
                };
                self.world.player.attack_target = (next != 0).then_some(next);
                self.send_cmd(ClientMessage::Attack(next));
                return;
            }
        }

        if let Some(pos) = self.viewport_pos_at(px, py) {
            if self.modifiers.shift_key() {
                // `GetTopLookObject` (`0x4b6ee0`): first non-ground/border/bottom/top thing, else last item.
                let is_base_layer = |id: u16| {
                    self.assets
                        .thing(ThingCategory::Item, ThingId(id as u32))
                        .is_some_and(|m| {
                            m.flags.is_ground()
                                || m.flags.ground_border
                                || m.flags.on_bottom
                                || m.flags.on_top
                        })
                };
                let (item_id, stack_pos) = self
                    .world
                    .map
                    .get_tile(pos)
                    .and_then(|t| {
                        t.things
                            .iter()
                            .enumerate()
                            .find_map(|(i, th)| match *th {
                                TileThing::Item(it) if !is_base_layer(it.id) => Some((it.id, i as u8)),
                                _ => None,
                            })
                            .or_else(|| {
                                t.things.iter().enumerate().rev().find_map(|(i, th)| match *th {
                                    TileThing::Item(it) => Some((it.id, i as u8)),
                                    TileThing::Creature(_) => None,
                                })
                            })
                    })
                    .unwrap_or((0, 0));
                self.send_cmd(ClientMessage::LookAt {
                    pos,
                    item_id,
                    stack_pos,
                });
                return;
            }
            if let Some(cid) = self.creature_at_pos(pos)
                && cid != self.world.player.id
            {
                self.world.player.attack_target = Some(cid);
                self.send_cmd(ClientMessage::Attack(cid));
                return;
            }
            if let Some(steps) = find_path(
                &self.world.map,
                Some(&self.pack.dat),
                self.world.player.position,
                pos,
                32,
            ) {
                self.autowalk_queue = steps
                    .into_iter()
                    .filter_map(autowalk_code_to_dir)
                    .collect();
            }
        }
    }

    fn handle_right_click(&mut self, px: i32, py: i32) {
        if !matches!(self.console.targeting, TargetingKind::None) {
            self.console.targeting = TargetingKind::None;
            return;
        }
        // Minimap and VIP entries always open a context menu on right-click.
        if self.layout.minimap_rect.is_some_and(|r| r.contains(px, py))
            || self.layout.overlays.vip_entries.iter().any(|(_, _, r)| r.contains(px, py))
        {
            self.open_popup_for_click(px, py);
            return;
        }
        if !self.console.classic_control || self.modifiers.control_key() {
            self.open_popup_for_click(px, py);
            return;
        }
        // Classic Control: right-click on self opens Outfit menu; on other creature attacks; on item uses.
        if let Some(pos) = self.viewport_pos_at(px, py)
            && let Some(cid) = self.creature_at_pos(pos)
        {
            if cid == self.world.player.id {
                self.open_popup_for_click(px, py);
            } else {
                self.world.player.attack_target = Some(cid);
                self.send_cmd(ClientMessage::Attack(cid));
            }
            return;
        }
        if let Some(src) = self.hit_item_at(px, py, false) {
            self.send_cmd(ClientMessage::UseItem {
                pos: src.from,
                item_id: src.item_id,
                stack_pos: src.stack_pos,
                index: 0,
            });
        }
    }

    fn try_login_auth(&mut self) {
        let AppScreen::Login(ls) = &mut self.screen else {
            return;
        };
        let mut cfg = self.login_cfg_template.clone();
        cfg.account_number = ls.account.parse().unwrap_or(0);
        cfg.password = ls.password.clone();
        cfg.host = ls.host.clone();
        cfg.login_port = ls.port.parse().unwrap_or(7171);
        ls.status = "Connecting...".to_owned();
        match NetSession::authenticate_login(&cfg, self.pack) {
            Ok(res) => {
                self.login_cfg_cache = Some(cfg);
                if let AppScreen::Login(ls2) = &mut self.screen {
                    ls2.status.clear();
                    ls2.modal = LoginModal::CharacterList {
                        motd: res.motd,
                        characters: res.characters,
                        selected_idx: 0,
                        premium_days: res.premium_days,
                    };
                }
                self.draw();
            }
            Err(e) => {
                if let AppScreen::Login(ls2) = &mut self.screen {
                    ls2.status = format!("ERROR: {e}").chars().take(42).collect();
                }
                self.draw();
            }
        }
    }

    fn try_enter_character(&mut self) {
        let selected = if let AppScreen::Login(ls) = &self.screen
            && let LoginModal::CharacterList {
                characters,
                selected_idx,
                ..
            } = &ls.modal
        {
            characters.get(*selected_idx).cloned()
        } else {
            None
        };
        let Some(entry) = selected else {
            return;
        };
        let cfg = self
            .login_cfg_cache
            .clone()
            .unwrap_or_else(|| self.login_cfg_template.clone());
        match NetSession::enter_character(&cfg, self.pack, &entry) {
            Ok(net) => {
                let saved_automap = self.world.automap.clone();
                self.autowalk_queue.clear();
                self.held_walk_dir = None;
                self.walk_pending_since = None;
                self.world = WorldState::new(AwareRange::classic_772());
                self.world.automap = saved_automap;
                self.screen = AppScreen::InGame(net);
                self.drain_net();
                self.draw();
            }
            Err(e) => {
                if let AppScreen::Login(ls) = &mut self.screen {
                    ls.status = format!("ERROR: {e}").chars().take(42).collect();
                    ls.modal = LoginModal::EnterGame;
                }
                self.draw();
            }
        }
    }

    fn submit_chat_line(&mut self, text: String) {
        if text.is_empty() {
            return;
        }
        match self.console.active_tab.clone() {
            ConsoleTab::Channel(cid) => {
                self.send_cmd(ClientMessage::Talk {
                    mode: 7,
                    target: None,
                    channel: Some(cid),
                    text,
                });
            }
            ConsoleTab::Private(target) => {
                self.send_cmd(ClientMessage::Talk {
                    mode: 4,
                    target: Some(target),
                    channel: None,
                    text,
                });
            }
            ConsoleTab::Default | ConsoleTab::ServerLog => {
                self.send_cmd(ClientMessage::Talk {
                    mode: self.console.speech_mode,
                    target: None,
                    channel: None,
                    text,
                });
            }
        }
    }
}

impl ApplicationHandler for ClientApp<'_> {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        let (win_w, win_h) = self.frame_logical_size();
        let attrs = Window::default_attributes()
            .with_title("OpenTibia 7.72 Rust Client (Vulkan)")
            .with_inner_size(LogicalSize::new(win_w as f64, win_h as f64));
        if let Ok(w) = event_loop.create_window(attrs) {
            let arc = Arc::new(w);
            if self.backend == RenderBackend::Vulkan {
                match VulkanSurfacePresenter::new(Arc::clone(&arc)) {
                    Ok(vk) => {
                        println!("active renderer: Vulkan — {}", vk.adapter_name());
                        self.vulkan = Some(vk);
                    }
                    Err(e) => {
                        eprintln!("Vulkan surface init failed ({e}); falling back to CPU softbuffer");
                    }
                }
            }
            if self.vulkan.is_none()
                && let Ok(ctx) = softbuffer::Context::new(Arc::clone(&arc))
                && let Ok(surf) = softbuffer::Surface::new(&ctx, Arc::clone(&arc))
            {
                self.surface = Some(surf);
            }
            self.window = Some(arc);
        }
        self.drain_net();
        self.draw();
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Focused(false) => {
                self.held_walk_dir = None;
                self.resizing_console = false;
                self.drag_source = None;
                self.console.drag_preview_item = None;
            }
            WindowEvent::Resized(_) => self.request_redraw(),
            WindowEvent::ModifiersChanged(m) => self.modifiers = m.state(),
            WindowEvent::CursorMoved { position, .. } => {
                self.cursor_px = self.map_window_to_fb(position.x, position.y);
                self.reset_tooltip_timer();
                if self.resizing_console {
                    if let Some(win) = &self.window {
                        let win_h = win.inner_size().height as i32;
                        self.console.console_height =
                            (win_h - self.cursor_px.1).clamp(112, (win_h / 2).max(168));
                    }
                } else if let Some(src) = self.drag_source {
                    let drag_dist = (self.cursor_px.0 - self.press_px.0)
                        .abs()
                        .max((self.cursor_px.1 - self.press_px.1).abs());
                    if drag_dist > 3 {
                        self.console.drag_preview_item = Some(src.item_id);
                    }
                } else if let Some(win) = &self.window {
                    let on_handle = self
                        .layout
                        .console_resize_handle
                        .is_some_and(|r| r.contains(self.cursor_px.0, self.cursor_px.1));
                    if on_handle {
                        win.set_cursor(CursorIcon::NsResize);
                    } else {
                        win.set_cursor(self.action_state.cursor_icon());
                    }
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                self.reset_tooltip_timer();
                if !matches!(self.screen, AppScreen::InGame(_)) {
                    return;
                }
                let lines = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y.round() as i32,
                    MouseScrollDelta::PixelDelta(p) => (p.y / 16.0).round() as i32,
                };
                if lines == 0 {
                    return;
                }
                let (px, py) = self.cursor_px;
                if let Some(r) = self.layout.battle_rect
                    && r.contains(px, py)
                {
                    self.console.battle_scroll =
                        (self.console.battle_scroll as i32 - lines).max(0) as usize;
                } else if let Some(r) = self.layout.skills_rect
                    && r.contains(px, py)
                {
                    self.console.skills_scroll =
                        (self.console.skills_scroll as i32 - lines).max(0) as usize;
                } else if let Some(r) = self.layout.console_rect
                    && r.contains(px, py)
                {
                    self.console.console_scroll =
                        (self.console.console_scroll as i32 + lines).clamp(0, 200) as usize;
                }
                self.request_redraw();
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let (px, py) = self.cursor_px;
                if matches!(self.screen, AppScreen::Login(_)) {
                    if button == MouseButton::Left && state == ElementState::Released {
                        if let Some(r) = self.login_layout.exit_game_btn
                            && r.contains(px, py)
                        {
                            event_loop.exit();
                            return;
                        }
                        if let Some(r) = self.login_layout.enter_game_btn
                            && r.contains(px, py)
                        {
                            if let AppScreen::Login(ls) = &mut self.screen {
                                ls.modal = LoginModal::EnterGame;
                            }
                            self.request_redraw();
                            return;
                        }
                        if let Some(r) = self.login_layout.options_btn
                            && r.contains(px, py)
                        {
                            if let AppScreen::Login(ls) = &mut self.screen {
                                ls.modal = LoginModal::Options;
                            }
                            self.request_redraw();
                            return;
                        }
                        if let Some(r) = self.login_layout.info_btn
                            && r.contains(px, py)
                        {
                            if let AppScreen::Login(ls) = &mut self.screen {
                                ls.modal = LoginModal::Info;
                            }
                            self.request_redraw();
                            return;
                        }
                        if let Some(r) = self.login_layout.opt_toggle_style_btn
                            && r.contains(px, py)
                        {
                            self.toggle_visual_style();
                            self.request_redraw();
                            return;
                        }
                        if let Some(r) = self.login_layout.opt_toggle_viewport_btn
                            && r.contains(px, py)
                        {
                            self.toggle_viewport_mode();
                            self.request_redraw();
                            return;
                        }
                        if let Some(r) = self.login_layout.cancel_btn
                            && r.contains(px, py)
                        {
                            if let AppScreen::Login(ls) = &mut self.screen {
                                ls.modal = if matches!(ls.modal, LoginModal::CharacterList { .. }) {
                                    LoginModal::EnterGame
                                } else {
                                    LoginModal::None
                                };
                            }
                            self.request_redraw();
                            return;
                        }
                        if let Some(r) = self.login_layout.ok_btn
                            && r.contains(px, py)
                        {
                            let mode_kind = match &self.screen {
                                AppScreen::Login(ls) => match &ls.modal {
                                    LoginModal::EnterGame => 1,
                                    LoginModal::CharacterList { .. } => 2,
                                    _ => 3,
                                },
                                _ => 0,
                            };
                            match mode_kind {
                                1 => self.try_login_auth(),
                                2 => self.try_enter_character(),
                                3 => {
                                    if let AppScreen::Login(ls) = &mut self.screen {
                                        ls.modal = LoginModal::None;
                                    }
                                    self.request_redraw();
                                }
                                _ => {}
                            }
                            return;
                        }
                        if let AppScreen::Login(ls) = &mut self.screen {
                            for &(idx, r) in &self.login_layout.char_entries {
                                if r.contains(px, py)
                                    && let LoginModal::CharacterList { selected_idx, .. } =
                                        &mut ls.modal
                                {
                                    *selected_idx = idx;
                                }
                            }
                            if let Some(r) = self.login_layout.account_field
                                && r.contains(px, py)
                            {
                                ls.focused_field = 0;
                            } else if let Some(r) = self.login_layout.password_field
                                && r.contains(px, py)
                            {
                                ls.focused_field = 1;
                            } else if let Some(r) = self.login_layout.host_field
                                && r.contains(px, py)
                            {
                                ls.focused_field = 2;
                            } else if let Some(r) = self.login_layout.port_field
                                && r.contains(px, py)
                            {
                                ls.focused_field = 3;
                            }
                        }
                        self.request_redraw();
                    }
                    return;
                }
                if matches!(self.screen, AppScreen::InGame(_)) {
                    self.reset_tooltip_timer();
                    match (button, state) {
                        (MouseButton::Left, ElementState::Pressed) => {
                            self.press_px = (px, py);
                            if self
                                .layout
                                .console_resize_handle
                                .is_some_and(|r| r.contains(px, py))
                            {
                                self.resizing_console = true;
                                self.drag_source = None;
                                self.console.drag_preview_item = None;
                            } else if self.console.popup.is_none()
                                && matches!(self.console.active_overlay, ActiveOverlay::None)
                            {
                                self.drag_source = self.hit_item_at(px, py, true);
                            } else {
                                self.drag_source = None;
                            }
                        }
                        (MouseButton::Left, ElementState::Released) => {
                            self.console.drag_preview_item = None;
                            if self.resizing_console {
                                self.resizing_console = false;
                                self.request_redraw();
                                return;
                            }
                            let drag_dist = (px - self.press_px.0)
                                .abs()
                                .max((py - self.press_px.1).abs());
                            if let Some(src) = self.drag_source.take()
                                && drag_dist > 3
                            {
                                let dst = self
                                    .hit_item_at(px, py, false)
                                    .map(|d| d.from)
                                    .or_else(|| {
                                        self.layout
                                            .equip_slots
                                            .iter()
                                            .find(|(_, r)| r.contains(px, py))
                                            .map(|(s, _)| Position::new(0xFFFF, *s as u16, 0))
                                    })
                                    .or_else(|| self.viewport_pos_at(px, py));
                                if let Some(to) = dst
                                    && to != src.from
                                {
                                    if src.stackable && src.count > 1 && !self.modifiers.control_key() && !self.modifiers.shift_key() {
                                        self.console.active_overlay = ActiveOverlay::MoveQty {
                                            from: src.from,
                                            item_id: src.item_id,
                                            stack_pos: src.stack_pos,
                                            to,
                                            count: src.count,
                                            max_count: src.count,
                                        };
                                        self.request_redraw();
                                        return;
                                    }
                                    let count = if src.stackable && self.modifiers.control_key() {
                                        src.count
                                    } else {
                                        1
                                    };
                                    self.send_cmd(ClientMessage::MoveItem {
                                        from: src.from,
                                        item_id: src.item_id,
                                        stack_pos: src.stack_pos,
                                        to,
                                        count,
                                    });
                                    return;
                                }
                            } else {
                                self.drag_source = None;
                            }
                            self.handle_left_click(px, py);
                            self.request_redraw();
                        }
                        (MouseButton::Right, ElementState::Pressed) => {
                            self.drag_source = None;
                            self.console.drag_preview_item = None;
                            self.handle_right_click(px, py);
                            self.request_redraw();
                        }
                        _ => {}
                    }
                }
            }
            WindowEvent::KeyboardInput { event, .. } if !event.state.is_pressed() => {
                let rel_dir = match &event.logical_key {
                    Key::Named(NamedKey::ArrowUp) => Some(Direction::North),
                    Key::Named(NamedKey::ArrowRight) => Some(Direction::East),
                    Key::Named(NamedKey::ArrowDown) => Some(Direction::South),
                    Key::Named(NamedKey::ArrowLeft) => Some(Direction::West),
                    _ => None,
                };
                if let Some(dir) = rel_dir
                    && self.held_walk_dir == Some(dir)
                {
                    self.held_walk_dir = None;
                }
            }
            WindowEvent::KeyboardInput { event, .. } if event.state.is_pressed() => {
                self.reset_tooltip_timer();
                if matches!(self.screen, AppScreen::Login(_)) {
                    let mut action = 0u8;
                    if let AppScreen::Login(ls) = &mut self.screen {
                        match &event.logical_key {
                            Key::Named(NamedKey::Tab) => {
                                ls.focused_field = (ls.focused_field + 1) % 4;
                            }
                            Key::Named(NamedKey::ArrowUp) => {
                                if let LoginModal::CharacterList {
                                    selected_idx, ..
                                } = &mut ls.modal
                                {
                                    *selected_idx = selected_idx.saturating_sub(1);
                                }
                            }
                            Key::Named(NamedKey::ArrowDown) => {
                                if let LoginModal::CharacterList {
                                    characters,
                                    selected_idx,
                                    ..
                                } = &mut ls.modal
                                    && !characters.is_empty()
                                {
                                    *selected_idx = (*selected_idx + 1).min(characters.len() - 1);
                                }
                            }
                            Key::Named(NamedKey::Backspace) => match ls.focused_field {
                                0 => {
                                    ls.account.pop();
                                }
                                1 => {
                                    ls.password.pop();
                                }
                                2 => {
                                    ls.host.pop();
                                }
                                _ => {
                                    ls.port.pop();
                                }
                            },
                            Key::Named(NamedKey::Enter) => match &ls.modal {
                                LoginModal::None => ls.modal = LoginModal::EnterGame,
                                LoginModal::EnterGame => action = 1,
                                LoginModal::CharacterList { .. } => action = 2,
                                LoginModal::Info | LoginModal::Options => {
                                    ls.modal = LoginModal::None;
                                }
                            },
                            Key::Named(NamedKey::Escape) => match &ls.modal {
                                LoginModal::None => action = 3,
                                LoginModal::CharacterList { .. } => {
                                    ls.modal = LoginModal::EnterGame;
                                }
                                _ => ls.modal = LoginModal::None,
                            },
                            Key::Character(s) => {
                                if matches!(ls.modal, LoginModal::EnterGame) {
                                    match ls.focused_field {
                                        0 => ls.account.push_str(s.as_str()),
                                        1 => ls.password.push_str(s.as_str()),
                                        2 => ls.host.push_str(s.as_str()),
                                        _ => ls.port.push_str(s.as_str()),
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                    match action {
                        1 => self.try_login_auth(),
                        2 => self.try_enter_character(),
                        3 => event_loop.exit(),
                        _ => self.request_redraw(),
                    }
                    return;
                }

                // Route typing into active text-editing modals first.
                if self.world.text_dialog.is_some() {
                    match &event.logical_key {
                        Key::Named(NamedKey::Escape) => {
                            self.world.text_dialog = None;
                            self.console.text_draft.clear();
                        }
                        Key::Named(NamedKey::Backspace) => {
                            self.console.text_draft.pop();
                        }
                        Key::Named(NamedKey::Space) => {
                            self.console.text_draft.push(' ');
                        }
                        Key::Named(NamedKey::Enter) => {
                            self.console.text_draft.push('\n');
                        }
                        Key::Character(s) => {
                            self.console.text_draft.push_str(s.as_str());
                        }
                        _ => {}
                    }
                    self.request_redraw();
                    return;
                }
                match &mut self.console.active_overlay {
                    ActiveOverlay::Channels { private_name, .. } => {
                        match &event.logical_key {
                            Key::Named(NamedKey::Escape) => {
                                self.console.active_overlay = ActiveOverlay::None;
                            }
                            Key::Named(NamedKey::Backspace) => {
                                private_name.pop();
                            }
                            Key::Named(NamedKey::Space) => {
                                private_name.push(' ');
                            }
                            Key::Character(s) if private_name.len() < 32 => {
                                private_name.push_str(s.as_str());
                            }
                            _ => {}
                        }
                        self.request_redraw();
                        return;
                    }
                    ActiveOverlay::Hotkeys { tab, selected } => {
                        let idx = (*tab as usize) * 12 + (*selected).min(11);
                        match &event.logical_key {
                            Key::Named(NamedKey::Escape) => {
                                self.console.config_snapshot = self.client_cfg.clone();
                                self.console.active_overlay = ActiveOverlay::None;
                            }
                            Key::Named(NamedKey::Backspace) => {
                                if let Some(slot) = self.console.config_snapshot.hotkeys.get_mut(idx)
                                {
                                    slot.text.pop();
                                }
                            }
                            Key::Named(NamedKey::Space) => {
                                if let Some(slot) = self.console.config_snapshot.hotkeys.get_mut(idx)
                                {
                                    slot.text.push(' ');
                                }
                            }
                            Key::Character(s) => {
                                if let Some(slot) = self.console.config_snapshot.hotkeys.get_mut(idx)
                                    && slot.text.len() < 120
                                {
                                    slot.text.push_str(s.as_str());
                                }
                            }
                            _ => {}
                        }
                        self.request_redraw();
                        return;
                    }
                    ActiveOverlay::AddVip { name } => {
                        match &event.logical_key {
                            Key::Named(NamedKey::Escape) => {
                                self.console.active_overlay = ActiveOverlay::None;
                            }
                            Key::Named(NamedKey::Backspace) => {
                                name.pop();
                            }
                            Key::Named(NamedKey::Space) => {
                                name.push(' ');
                            }
                            Key::Character(s) => {
                                if name.len() < 32 {
                                    name.push_str(s.as_str());
                                }
                            }
                            Key::Named(NamedKey::Enter) => {
                                let n = name.clone();
                                if !n.is_empty() {
                                    self.send_cmd(ClientMessage::AddVip(n));
                                }
                                self.console.active_overlay = ActiveOverlay::None;
                            }
                            _ => {}
                        }
                        self.request_redraw();
                        return;
                    }
                    ActiveOverlay::AddMark { description, .. } => {
                        match &event.logical_key {
                            Key::Named(NamedKey::Escape) => {
                                self.console.active_overlay = ActiveOverlay::None;
                            }
                            Key::Named(NamedKey::Backspace) => {
                                description.pop();
                            }
                            Key::Named(NamedKey::Space) => {
                                description.push(' ');
                            }
                            Key::Character(s) if description.len() < 40 => {
                                description.push_str(s.as_str());
                            }
                            _ => {}
                        }
                        self.request_redraw();
                        return;
                    }
                    ActiveOverlay::IgnoreList { input, .. } => {
                        match &event.logical_key {
                            Key::Named(NamedKey::Escape) => {
                                self.console.active_overlay = ActiveOverlay::None;
                            }
                            Key::Named(NamedKey::Backspace) => {
                                input.pop();
                            }
                            Key::Named(NamedKey::Space) => {
                                input.push(' ');
                            }
                            Key::Character(s) if input.len() < 32 => {
                                input.push_str(s.as_str());
                            }
                            _ => {}
                        }
                        self.request_redraw();
                        return;
                    }
                    ActiveOverlay::BugReport { text }
                    | ActiveOverlay::RuleViolationReport { text } => {
                        match &event.logical_key {
                            Key::Named(NamedKey::Escape) => {
                                self.console.active_overlay = ActiveOverlay::None;
                            }
                            Key::Named(NamedKey::Backspace) => {
                                text.pop();
                            }
                            Key::Named(NamedKey::Space) => {
                                text.push(' ');
                            }
                            Key::Named(NamedKey::Enter) => {
                                text.push('\n');
                            }
                            Key::Character(s) if text.len() < 240 => {
                                text.push_str(s.as_str());
                            }
                            _ => {}
                        }
                        self.request_redraw();
                        return;
                    }
                    ActiveOverlay::RuleViolationList { comment, .. } => {
                        match &event.logical_key {
                            Key::Named(NamedKey::Escape) => {
                                self.console.active_overlay = ActiveOverlay::None;
                            }
                            Key::Named(NamedKey::Backspace) => {
                                comment.pop();
                            }
                            Key::Named(NamedKey::Space) => {
                                comment.push(' ');
                            }
                            Key::Character(s) if comment.len() < 120 => {
                                comment.push_str(s.as_str());
                            }
                            _ => {}
                        }
                        self.request_redraw();
                        return;
                    }
                    _ => {}
                }

                // `CLI-08`: Alt+F8 toggles FPS overlay (`0x447e60`, `keycode == 0x907`).
                if matches!(event.logical_key, Key::Named(NamedKey::F8))
                    && self.modifiers.alt_key()
                {
                    self.console.show_fps_overlay = !self.console.show_fps_overlay;
                    self.request_redraw();
                    return;
                }

                // Function keys F1..F12 execute configured hotkeys; empty F1/F2 toggle viewport/style.
                if let Some(fidx) = fn_key_index(&event.logical_key) {
                    let mod_bank = if self.modifiers.control_key() {
                        2
                    } else if self.modifiers.shift_key() {
                        1
                    } else {
                        0
                    };
                    let slot_idx = mod_bank * 12 + fidx;
                    if let Some(hk) = self.client_cfg.hotkeys.get(slot_idx).cloned()
                        && !hk.text.is_empty()
                    {
                        if hk.auto_send {
                            self.submit_chat_line(hk.text);
                        } else {
                            self.console.input_buffer = hk.text;
                        }
                        self.request_redraw();
                        return;
                    }
                    if mod_bank == 0 && fidx == 0 {
                        self.toggle_viewport_mode();
                    } else if mod_bank == 0 && fidx == 1 {
                        self.toggle_visual_style();
                    }
                    self.request_redraw();
                    return;
                }

                let ctrl = self.modifiers.control_key();
                let arrow_dir = match &event.logical_key {
                    Key::Named(NamedKey::ArrowUp) => Some(Direction::North),
                    Key::Named(NamedKey::ArrowRight) => Some(Direction::East),
                    Key::Named(NamedKey::ArrowDown) => Some(Direction::South),
                    Key::Named(NamedKey::ArrowLeft) => Some(Direction::West),
                    _ => None,
                };
                if let Some(dir) = arrow_dir {
                    if ctrl {
                        if !event.repeat {
                            self.send_cmd(ClientMessage::Turn(dir));
                        }
                    } else {
                        self.autowalk_queue.clear();
                        self.held_walk_dir = Some(dir);
                        self.try_dispatch_next_walk();
                    }
                    return;
                }

                match &event.logical_key {
                    Key::Named(NamedKey::Escape) => {
                        if self.console.popup.take().is_some() {
                            // closed popup
                        } else if !matches!(self.console.targeting, TargetingKind::None) {
                            self.console.targeting = TargetingKind::None;
                        } else if self.world.outfit_dialog.take().is_some() {
                            self.console.outfit_editor = None;
                        } else if !matches!(self.console.active_overlay, ActiveOverlay::None) {
                            self.console.active_overlay = ActiveOverlay::None;
                        } else if !self.autowalk_queue.is_empty() {
                            self.autowalk_queue.clear();
                            self.send_cmd(ClientMessage::CancelMove);
                        } else if !self.console.input_buffer.is_empty() {
                            self.console.input_buffer.clear();
                        } else if self.world.player.attack_target.take().is_some() {
                            self.send_cmd(ClientMessage::Attack(0));
                        } else {
                            event_loop.exit();
                        }
                    }
                    Key::Named(NamedKey::Backspace) => {
                        self.console.input_buffer.pop();
                    }
                    Key::Named(NamedKey::Enter) => {
                        if !self.console.input_buffer.is_empty() {
                            let text = std::mem::take(&mut self.console.input_buffer);
                            self.submit_chat_line(text);
                        }
                    }
                    Key::Named(NamedKey::Space) => {
                        if self.console.input_buffer.len() < 120 {
                            self.console.input_buffer.push(' ');
                        }
                    }
                    Key::Character(s) => {
                        if ctrl && self.handle_ctrl_shortcut(s.as_str()) {
                            self.request_redraw();
                            return;
                        }
                        if self.console.input_buffer.len() < 120 {
                            self.console.input_buffer.push_str(s.as_str());
                        }
                    }
                    _ => {}
                }
                self.request_redraw();
            }
            WindowEvent::RedrawRequested => {
                let now = Instant::now();
                let dt = now.saturating_duration_since(self.last_frame).as_millis() as u32;
                self.last_frame = now;
                let _ = self.tick_and_drain(dt.clamp(1, 250));
                self.draw();
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if self.vulkan.is_some() {
            // Vulkan `PresentMode::Fifo` paces presentation cleanly at display VSync (60 Hz)
            // without skipping frames due to timer quantization.
            self.request_redraw();
            event_loop.set_control_flow(ControlFlow::Poll);
        } else {
            let now = Instant::now();
            if now.saturating_duration_since(self.last_frame) >= Duration::from_millis(16) {
                self.request_redraw();
            }
            event_loop.set_control_flow(ControlFlow::WaitUntil(
                self.last_frame + Duration::from_millis(16),
            ));
        }
    }
}
