use std::collections::HashMap;
use std::fs::File;
use std::io::BufWriter;
use std::path::Path;

use anyhow::Result;
use tibia_assets::{AssetProvider, SpriteBitmap, SpriteId, ThingCategory, ThingId, ThingType};
use tibia_protocol::{CharacterEntry, Direction, ItemStack, Position};
use tibia_world::{LightGrid, TileThing, WorldState, color_216_to_rgb};

use crate::config::ClientConfig;
use crate::overlays::{
    ActiveOverlay, ConsoleTab, OutfitEditorState, OverlayLayout, PopupMenuState, TargetingKind,
};
use crate::palette::{compose_outfit_sprite, glyph_5x7, health_bar_rgb, outfit_color_rgb};
use crate::projection::Projection;
use crate::skin::{TextAlign, TibiaFontSet, TibiaSkinAtlas};
use crate::vulkan::MapCompositeSpec;

/// Modern Enhanced sidebar width (generous spacing & readable typography).
pub const SIDEBAR_WIDTH: u32 = 248;
/// Default bottom console height (user-resizable via top drag handle).
pub const CONSOLE_HEIGHT: u32 = 168;

/// Viewport sizing mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewportMode {
    /// Legacy alias kept for CLI/config compatibility.
    Classic1To1,
    /// Full-bleed Enhanced viewport backed by a `17x13` live tile buffer.
    ExtendedFogOfWar { cols: u32, rows: u32 },
}

/// Visual presentation mode (visual-only; zero gameplay or protocol changes).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VisualStyle {
    /// Authentic 1:1 classic rendering (per-tile blocky lightmap, no drop shadows).
    #[default]
    Classic1To1,
    /// AoE2:DE-inspired enhanced visual pipeline: smooth per-pixel bilinear lightmap,
    /// directional oblique shadows, animated torches/effects, and stylized Fog of War.
    HdEnhanced,
}

/// Axis-aligned pixel rectangle used for exact UI hit-testing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    #[must_use]
    pub const fn contains(self, px: i32, py: i32) -> bool {
        px >= self.x && px < self.x + self.w && py >= self.y && py < self.y + self.h
    }
}

/// UI interaction hit-test layout captured while rendering one frame.
#[derive(Debug, Clone, Default)]
pub struct UiLayout {
    pub viewport_rect: Option<Rect>,
    pub center_pos: Position,
    pub cols: u32,
    pub rows: u32,
    /// Subpixel map crop origin `(px_x, px_y)` inside `map_fb` for exact hit-testing.
    pub map_uv_origin: (f32, f32),
    /// Subpixel map crop span `(px_w, px_h)` inside `map_fb`.
    pub map_uv_size: (f32, f32),
    /// Horizontal drag handle above the bottom console for resizing chat height.
    pub console_resize_handle: Option<Rect>,
    pub minimap_rect: Option<Rect>,
    pub minimap_cell: i32,
    pub minimap_center: Position,
    pub compass_rect: Option<Rect>,
    pub minimap_zoom_in: Option<Rect>,
    pub minimap_zoom_out: Option<Rect>,
    pub minimap_floor_up: Option<Rect>,
    pub minimap_floor_down: Option<Rect>,
    pub minimap_centre: Option<Rect>,
    pub equip_slots: Vec<(u8, Rect)>,
    pub fight_mode_btns: Vec<(u8, Rect)>,
    pub stand_btn: Option<Rect>,
    pub chase_btn: Option<Rect>,
    pub safe_btn: Option<Rect>,
    pub stop_btn: Option<Rect>,
    pub options_btn: Option<Rect>,
    pub help_btn: Option<Rect>,
    pub skills_btn: Option<Rect>,
    pub battle_btn: Option<Rect>,
    pub vip_btn: Option<Rect>,
    pub logout_btn: Option<Rect>,
    pub skills_close_btn: Option<Rect>,
    pub battle_close_btn: Option<Rect>,
    pub vip_close_btn: Option<Rect>,
    pub battle_entries: Vec<(u32, Rect)>,
    pub battle_rect: Option<Rect>,
    pub skills_rect: Option<Rect>,
    pub console_rect: Option<Rect>,
    pub container_close_btns: Vec<(u8, Rect)>,
    pub container_up_btns: Vec<(u8, Rect)>,
    pub container_slots: Vec<(u8, u8, u16, Rect)>,
    pub tab_default: Option<Rect>,
    pub tab_server_log: Option<Rect>,
    pub volume_btn: Option<Rect>,
    pub modal_close_btn: Option<Rect>,
    pub opt_toggle_style_btn: Option<Rect>,
    pub opt_toggle_viewport_btn: Option<Rect>,
    pub overlays: OverlayLayout,
}

/// Active modal dialog shown over the classic `Tibia.pic[0]` login background.
#[derive(Debug, Clone)]
pub enum LoginModal {
    None,
    EnterGame,
    CharacterList {
        motd: Option<String>,
        characters: Vec<CharacterEntry>,
        selected_idx: usize,
        premium_days: u16,
    },
    Info,
    Options,
}

/// Hit-test rectangles for the classic `Tibia.pic` login screen.
#[derive(Debug, Clone, Default)]
pub struct LoginUiLayout {
    pub enter_game_btn: Option<Rect>,
    pub options_btn: Option<Rect>,
    pub info_btn: Option<Rect>,
    pub exit_game_btn: Option<Rect>,
    pub ok_btn: Option<Rect>,
    pub cancel_btn: Option<Rect>,
    pub account_field: Option<Rect>,
    pub password_field: Option<Rect>,
    pub host_field: Option<Rect>,
    pub port_field: Option<Rect>,
    pub char_entries: Vec<(usize, Rect)>,
    pub opt_toggle_style_btn: Option<Rect>,
    pub opt_toggle_viewport_btn: Option<Rect>,
}

/// Visual state of the active console, sidebar mini-windows, and controls.
#[derive(Debug, Clone)]
pub struct ConsoleUiState {
    pub server_log_tab: bool,
    pub input_buffer: String,
    pub anim_tick: u64,
    pub show_skills: bool,
    pub show_battle: bool,
    pub show_vip: bool,
    pub show_options_modal: bool,
    pub show_help_modal: bool,
    pub minimap_zoom: i32,
    pub minimap_off_x: i32,
    pub minimap_off_y: i32,
    pub minimap_floor_off: i8,
    pub battle_scroll: usize,
    pub skills_scroll: usize,
    pub console_scroll: usize,
    /// `1` = Say, `2` = Whisper, `3` = Yell.
    pub speech_mode: u8,
    pub active_tab: ConsoleTab,
    pub active_overlay: ActiveOverlay,
    pub popup: Option<PopupMenuState>,
    pub targeting: TargetingKind,
    pub outfit_editor: Option<OutfitEditorState>,
    pub text_draft: String,
    pub classic_control: bool,
    pub show_light: bool,
    pub show_names: bool,
    pub config_snapshot: ClientConfig,
    pub cursor_px: (i32, i32),
    /// `Alt+F8` FPS overlay toggle (`CLI-08`, `DAT_005c4554`).
    pub show_fps_overlay: bool,
    pub fps_value: f32,
    pub backend_label: &'static str,
    /// Hover tooltip text displayed after 10 idle ticks (`CLI-09`).
    pub tooltip_text: Option<String>,
    /// Resizable bottom console height in pixels.
    pub console_height: i32,
    /// Optional item sprite ID drawn near cursor during drag-and-drop.
    pub drag_preview_item: Option<u16>,
}

impl Default for ConsoleUiState {
    fn default() -> Self {
        Self {
            server_log_tab: false,
            input_buffer: String::new(),
            anim_tick: 0,
            show_skills: false,
            show_battle: true,
            show_vip: false,
            show_options_modal: false,
            show_help_modal: false,
            minimap_zoom: 2,
            minimap_off_x: 0,
            minimap_off_y: 0,
            minimap_floor_off: 0,
            battle_scroll: 0,
            skills_scroll: 0,
            console_scroll: 0,
            speech_mode: 1,
            active_tab: ConsoleTab::Default,
            active_overlay: ActiveOverlay::None,
            popup: None,
            targeting: TargetingKind::None,
            outfit_editor: None,
            text_draft: String::new(),
            classic_control: true,
            show_light: true,
            show_names: true,
            config_snapshot: ClientConfig::default(),
            cursor_px: (0, 0),
            show_fps_overlay: false,
            fps_value: 0.0,
            backend_label: "VULKAN",
            tooltip_text: None,
            console_height: CONSOLE_HEIGHT as i32,
            drag_preview_item: None,
        }
    }
}

/// State drawn on the classic `Tibia.pic` login screen (`FUN_004ad7f0`).
#[derive(Debug, Clone)]
pub struct LoginScreenState {
    pub account: String,
    pub password: String,
    pub host: String,
    pub port: String,
    pub focused_field: usize, // 0=account, 1=password, 2=host, 3=port
    pub status: String,
    pub modal: LoginModal,
}

/// CPU RGBA8 framebuffer compatible with both PNG export and `softbuffer` presentation.
#[derive(Debug, Clone)]
pub struct FrameBuffer {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl FrameBuffer {
    #[must_use]
    pub fn new(width: u32, height: u32, clear: [u8; 4]) -> Self {
        let len = (width as usize) * (height as usize) * 4;
        let mut rgba = vec![0u8; len];
        if clear != [0, 0, 0, 0] {
            for px in rgba.as_chunks_mut::<4>().0 {
                *px = clear;
            }
        }
        Self {
            width,
            height,
            rgba,
        }
    }

    /// Reuses the existing pixel allocation when dimensions match, avoiding per-frame heap churn.
    pub fn resize_clear(&mut self, width: u32, height: u32, clear: [u8; 4]) {
        let len = (width as usize) * (height as usize) * 4;
        if self.rgba.len() != len {
            self.rgba.resize(len, 0);
        }
        self.width = width;
        self.height = height;
        if clear == [0, 0, 0, 0] {
            self.rgba.fill(0);
        } else {
            for px in self.rgba.as_chunks_mut::<4>().0 {
                *px = clear;
            }
        }
    }

    /// Blits a normalized UV sub-rectangle of `src` into `dst` with bilinear filtering (CPU fallback).
    pub fn blit_uv_bilinear(&mut self, src: &FrameBuffer, uv_rect: [f32; 4], dst: Rect) {
        if dst.w <= 0 || dst.h <= 0 || src.width == 0 || src.height == 0 {
            return;
        }
        let x0 = dst.x.max(0);
        let y0 = dst.y.max(0);
        let x1 = (dst.x + dst.w).min(self.width as i32);
        let y1 = (dst.y + dst.h).min(self.height as i32);
        let sw = src.width as f32;
        let sh = src.height as f32;
        let max_sx = (src.width - 1) as usize;
        let max_sy = (src.height - 1) as usize;
        for py in y0..y1 {
            let v = uv_rect[1] + ((py - dst.y) as f32 + 0.5) / (dst.h as f32) * uv_rect[3];
            let fy = (v * sh - 0.5).clamp(0.0, max_sy as f32);
            let sy0 = fy.floor() as usize;
            let sy1 = (sy0 + 1).min(max_sy);
            let ty = fy - sy0 as f32;
            let ity = 1.0 - ty;
            let row0 = sy0 * src.width as usize;
            let row1 = sy1 * src.width as usize;
            let dst_row = (py as usize) * (self.width as usize);
            for px in x0..x1 {
                let u = uv_rect[0] + ((px - dst.x) as f32 + 0.5) / (dst.w as f32) * uv_rect[2];
                let fx = (u * sw - 0.5).clamp(0.0, max_sx as f32);
                let sx0 = fx.floor() as usize;
                let sx1 = (sx0 + 1).min(max_sx);
                let tx = fx - sx0 as f32;
                let itx = 1.0 - tx;

                let i00 = (row0 + sx0) * 4;
                let i10 = (row0 + sx1) * 4;
                let i01 = (row1 + sx0) * 4;
                let i11 = (row1 + sx1) * 4;
                let w00 = itx * ity;
                let w10 = tx * ity;
                let w01 = itx * ty;
                let w11 = tx * ty;
                let di = (dst_row + px as usize) * 4;
                for c in 0..3 {
                    let val = src.rgba[i00 + c] as f32 * w00
                        + src.rgba[i10 + c] as f32 * w10
                        + src.rgba[i01 + c] as f32 * w01
                        + src.rgba[i11 + c] as f32 * w11;
                    self.rgba[di + c] = val.round().clamp(0.0, 255.0) as u8;
                }
                self.rgba[di + 3] = 255;
            }
        }
    }

    /// Alpha-blends `overlay` (same dimensions) over `self` (CPU fallback composition).
    pub fn composite_over(&mut self, overlay: &FrameBuffer) {
        if self.width != overlay.width || self.height != overlay.height {
            return;
        }
        for (dst, src) in self
            .rgba
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(overlay.rgba.as_chunks::<4>().0.iter())
        {
            let a = src[3] as u16;
            if a == 0 {
                continue;
            }
            if a == 255 {
                *dst = *src;
            } else {
                let inv = 255 - a;
                dst[0] = ((src[0] as u16 * a + dst[0] as u16 * inv) / 255) as u8;
                dst[1] = ((src[1] as u16 * a + dst[1] as u16 * inv) / 255) as u8;
                dst[2] = ((src[2] as u16 * a + dst[2] as u16 * inv) / 255) as u8;
                dst[3] = 255;
            }
        }
    }

    pub fn set_px(&mut self, x: i32, y: i32, color: [u8; 4]) {
        if x < 0 || y < 0 || x >= self.width as i32 || y >= self.height as i32 {
            return;
        }
        let idx = ((y as usize) * (self.width as usize) + (x as usize)) * 4;
        let alpha = color[3] as u16;
        if alpha == 0 {
            return;
        }
        if alpha == 255 {
            self.rgba[idx..idx + 4].copy_from_slice(&color);
        } else {
            let inv = 255 - alpha;
            self.rgba[idx] = ((color[0] as u16 * alpha + self.rgba[idx] as u16 * inv) / 255) as u8;
            self.rgba[idx + 1] =
                ((color[1] as u16 * alpha + self.rgba[idx + 1] as u16 * inv) / 255) as u8;
            self.rgba[idx + 2] =
                ((color[2] as u16 * alpha + self.rgba[idx + 2] as u16 * inv) / 255) as u8;
            self.rgba[idx + 3] = 255;
        }
    }

    pub fn fill_rect(&mut self, x: i32, y: i32, w: i32, h: i32, color: [u8; 4]) {
        let x0 = x.max(0);
        let y0 = y.max(0);
        let x1 = (x + w).min(self.width as i32);
        let y1 = (y + h).min(self.height as i32);
        for py in y0..y1 {
            for px in x0..x1 {
                self.set_px(px, py, color);
            }
        }
    }

    pub fn draw_rect_border(&mut self, x: i32, y: i32, w: i32, h: i32, color: [u8; 4]) {
        self.fill_rect(x, y, w, 1, color);
        self.fill_rect(x, y + h - 1, w, 1, color);
        self.fill_rect(x, y, 1, h, color);
        self.fill_rect(x + w - 1, y, 1, h, color);
    }

    /// Blits `src` scaled (nearest-neighbor) into destination rectangle `dst`.
    pub fn blit_fb_scaled(&mut self, src: &FrameBuffer, dst: Rect) {
        if dst.w <= 0 || dst.h <= 0 || src.width == 0 || src.height == 0 {
            return;
        }
        let sw = src.width as u64;
        let sh = src.height as u64;
        let dw = dst.w as u64;
        let dh = dst.h as u64;
        for dy in 0..dst.h {
            let py = dst.y + dy;
            if py < 0 || py >= self.height as i32 {
                continue;
            }
            let sy = ((dy as u64 * sh) / dh).min(sh - 1) as usize;
            let srow = sy * src.width as usize * 4;
            let drow = py as usize * self.width as usize * 4;
            for dx in 0..dst.w {
                let px = dst.x + dx;
                if px < 0 || px >= self.width as i32 {
                    continue;
                }
                let sx = ((dx as u64 * sw) / dw).min(sw - 1) as usize;
                let sidx = srow + sx * 4;
                let didx = drow + px as usize * 4;
                self.rgba[didx..didx + 4].copy_from_slice(&src.rgba[sidx..sidx + 4]);
            }
        }
    }

    /// Blits a directional oblique silhouette shadow (used by `VisualStyle::HdEnhanced`).
    pub fn blit_sprite_shadow(
        &mut self,
        bmp: &SpriteBitmap,
        dst_x: i32,
        dst_y: i32,
        dst_w: i32,
        dst_h: i32,
        alpha: u8,
    ) {
        if dst_w <= 0 || dst_h <= 0 || bmp.width == 0 || bmp.height == 0 {
            return;
        }
        for dy in 0..dst_h {
            let py = dst_y + dy;
            if py < 0 || py >= self.height as i32 {
                continue;
            }
            let sy = ((dy as u64) * (bmp.height as u64) / (dst_h as u64)) as usize;
            for dx in 0..dst_w {
                let px = dst_x + dx;
                if px < 0 || px >= self.width as i32 {
                    continue;
                }
                let sx = ((dx as u64) * (bmp.width as u64) / (dst_w as u64)) as usize;
                let sidx = (sy * bmp.width as usize + sx) * 4;
                if bmp.rgba[sidx + 3] > 20 {
                    self.set_px(px, py, [8, 10, 14, alpha]);
                }
            }
        }
    }

    /// Blits a sprite with nearest-neighbor scaling into `(dst_x, dst_y, dst_w, dst_h)`.
    pub fn blit_sprite_scaled(
        &mut self,
        bmp: &SpriteBitmap,
        dst_x: i32,
        dst_y: i32,
        dst_w: i32,
        dst_h: i32,
    ) {
        if dst_w <= 0 || dst_h <= 0 || bmp.width == 0 || bmp.height == 0 {
            return;
        }
        for dy in 0..dst_h {
            let py = dst_y + dy;
            if py < 0 || py >= self.height as i32 {
                continue;
            }
            let sy = ((dy as u64) * (bmp.height as u64) / (dst_h as u64)) as usize;
            for dx in 0..dst_w {
                let px = dst_x + dx;
                if px < 0 || px >= self.width as i32 {
                    continue;
                }
                let sx = ((dx as u64) * (bmp.width as u64) / (dst_w as u64)) as usize;
                let sidx = (sy * bmp.width as usize + sx) * 4;
                let alpha = bmp.rgba[sidx + 3];
                if alpha == 0 {
                    continue;
                }
                self.set_px(
                    px,
                    py,
                    [
                        bmp.rgba[sidx],
                        bmp.rgba[sidx + 1],
                        bmp.rgba[sidx + 2],
                        alpha,
                    ],
                );
            }
        }
    }

    /// Blits a sprite clipped strictly inside `clip`.
    pub fn blit_sprite_clipped(
        &mut self,
        bmp: &SpriteBitmap,
        dst_x: i32,
        dst_y: i32,
        dst_w: i32,
        dst_h: i32,
        clip: Rect,
    ) {
        if dst_w <= 0 || dst_h <= 0 || bmp.width == 0 || bmp.height == 0 {
            return;
        }
        for dy in 0..dst_h {
            let py = dst_y + dy;
            if py < clip.y || py >= clip.y + clip.h || py < 0 || py >= self.height as i32 {
                continue;
            }
            let sy = ((dy as u64) * (bmp.height as u64) / (dst_h as u64)) as usize;
            for dx in 0..dst_w {
                let px = dst_x + dx;
                if px < clip.x || px >= clip.x + clip.w || px < 0 || px >= self.width as i32 {
                    continue;
                }
                let sx = ((dx as u64) * (bmp.width as u64) / (dst_w as u64)) as usize;
                let sidx = (sy * bmp.width as usize + sx) * 4;
                let alpha = bmp.rgba[sidx + 3];
                if alpha == 0 {
                    continue;
                }
                self.set_px(
                    px,
                    py,
                    [
                        bmp.rgba[sidx],
                        bmp.rgba[sidx + 1],
                        bmp.rgba[sidx + 2],
                        alpha,
                    ],
                );
            }
        }
    }

    /// Applies a smooth bilinear per-pixel lightmap offset by `(cam_off_x, cam_off_y)`.
    /// `grid` covers `(-1..=cols, -1..=rows)` so walking never tears edges.
    pub fn apply_smooth_lightmap_offset(
        &mut self,
        tile_px: f32,
        cam_off_x: i32,
        cam_off_y: i32,
        grid: &LightGrid,
    ) {
        let gw = grid.width as i32;
        let gh = grid.height as i32;
        if gw == 0 || gh == 0 {
            return;
        }
        let sample = |gx: i32, gy: i32| -> [f32; 3] {
            let c = grid.get(gx.clamp(0, gw - 1) as usize, gy.clamp(0, gh - 1) as usize);
            [c[0] as f32, c[1] as f32, c[2] as f32]
        };

        for py in 0..self.height {
            let fy = ((py as i32 - cam_off_y) as f32 + 0.5) / tile_px + 0.5;
            let y0 = fy.floor() as i32;
            let ty = fy - y0 as f32;
            let row = (py as usize) * (self.width as usize) * 4;
            for px in 0..self.width {
                let fx = ((px as i32 - cam_off_x) as f32 + 0.5) / tile_px + 0.5;
                let x0 = fx.floor() as i32;
                let tx = fx - x0 as f32;

                let c00 = sample(x0, y0);
                let c10 = sample(x0 + 1, y0);
                let c01 = sample(x0, y0 + 1);
                let c11 = sample(x0 + 1, y0 + 1);

                let idx = row + (px as usize) * 4;
                for ch in 0..3 {
                    let top = c00[ch] * (1.0 - tx) + c10[ch] * tx;
                    let bot = c01[ch] * (1.0 - tx) + c11[ch] * tx;
                    let l = (top * (1.0 - ty) + bot * ty).clamp(0.0, 255.0) as u16;
                    self.rgba[idx + ch] = ((self.rgba[idx + ch] as u16 * l) / 255) as u8;
                }
            }
        }
    }

    /// Fallback 5x7 ASCII text (used only when `Tibia.pic` fonts are unavailable).
    pub fn draw_text(&mut self, x: i32, y: i32, text: &str, color: [u8; 3]) {
        let mut cx = x;
        for ch in text.chars() {
            if ch == '\n' {
                break;
            }
            let glyph = glyph_5x7(ch);
            for (row, bits) in glyph.iter().enumerate() {
                for col in 0..5 {
                    if (bits >> (4 - col)) & 1 == 1 {
                        self.set_px(cx + col + 1, y + row as i32 + 1, [0, 0, 0, 220]);
                        self.set_px(cx + col, y + row as i32, [color[0], color[1], color[2], 255]);
                    }
                }
            }
            cx += 6;
        }
    }

    pub fn draw_text_centered(&mut self, cx: i32, y: i32, text: &str, color: [u8; 3]) {
        let width = (text.len() as i32) * 6 - 1;
        self.draw_text(cx - width / 2, y, text, color);
    }

    /// Copies 1:1 into a `softbuffer` `0x00RRGGBB` buffer with zero scaling mismatch.
    pub fn blit_to_xrgb_exact(&self, dst: &mut [u32], dst_w: u32, dst_h: u32) {
        let copy_w = self.width.min(dst_w) as usize;
        let copy_h = self.height.min(dst_h) as usize;
        dst.fill(0x0010_1010);
        for y in 0..copy_h {
            let srow = y * self.width as usize * 4;
            let drow = y * dst_w as usize;
            for x in 0..copy_w {
                let sidx = srow + x * 4;
                let r = self.rgba[sidx] as u32;
                let g = self.rgba[sidx + 1] as u32;
                let b = self.rgba[sidx + 2] as u32;
                dst[drow + x] = (r << 16) | (g << 8) | b;
            }
        }
    }

    pub fn save_png(&self, path: &Path) -> Result<()> {
        let file = File::create(path)?;
        let writer = BufWriter::new(file);
        let mut enc = png::Encoder::new(writer, self.width, self.height);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut w = enc.write_header()?;
        w.write_image_data(&self.rgba)?;
        Ok(())
    }
}

/// Maps a missile trajectory onto its 3x3 sprite pattern `(px, py)` using
/// the integer octant thresholds (`106/256`, `618/256`) from `0x4bb0c0`.
fn missile_pattern_xy(from: Position, to: Position, pat_x: u8, pat_y: u8) -> (u8, u8) {
    let dir = if to.x == from.x {
        if to.y > from.y { 4 } else { 0 }
    } else if to.x > from.x {
        let adx = to.x as i32 - from.x as i32;
        let sdy = (to.y as i32 - from.y as i32) * 256;
        if sdy > adx * 618 {
            4
        } else if sdy > adx * 106 {
            3
        } else if sdy > -adx * 106 {
            2
        } else if sdy > -adx * 618 {
            1
        } else {
            0
        }
    } else {
        let adx = from.x as i32 - to.x as i32;
        let sdy = (to.y as i32 - from.y as i32) * 256;
        if sdy > adx * 618 {
            4
        } else if sdy > adx * 106 {
            5
        } else if sdy > -adx * 106 {
            6
        } else if sdy > -adx * 618 {
            7
        } else {
            0
        }
    };
    let (px, py) = match dir {
        0 => (1u8, 0u8), // N
        1 => (2, 0),     // NE
        2 => (2, 1),     // E
        3 => (2, 2),     // SE
        4 => (1, 2),     // S
        5 => (0, 2),     // SW
        6 => (0, 1),     // W
        _ => (0, 0),     // NW
    };
    (
        px.min(pat_x.saturating_sub(1)),
        py.min(pat_y.saturating_sub(1)),
    )
}

/// Computes an aspect-preserving destination rectangle fitting `src_w x src_h` inside `avail`.
fn fit_aspect(src_w: u32, src_h: u32, avail: Rect) -> Rect {
    if src_w == 0 || src_h == 0 || avail.w <= 0 || avail.h <= 0 {
        return avail;
    }
    let sx = avail.w as f32 / src_w as f32;
    let sy = avail.h as f32 / src_h as f32;
    let scale = sx.min(sy);
    let w = ((src_w as f32 * scale).round() as i32).clamp(1, avail.w);
    let h = ((src_h as f32 * scale).round() as i32).clamp(1, avail.h);
    Rect {
        x: avail.x + (avail.w - w) / 2,
        y: avail.y + (avail.h - h) / 2,
        w,
        h,
    }
}

#[derive(Clone, Copy)]
struct FloorOcclusion<'a> {
    highest_full_ground_z: &'a [u8],
    grid_w: usize,
    fz: u8,
}

impl FloorOcclusion<'_> {
    #[inline]
    fn is_hidden(self, vx: i32, vy: i32) -> bool {
        let gx = vx + 1;
        let gy = vy + 1;
        if gx < 0 || gy < 0 || gx as usize >= self.grid_w {
            return false;
        }
        let idx = (gy as usize) * self.grid_w + (gx as usize);
        self.highest_full_ground_z
            .get(idx)
            .is_some_and(|&top_z| self.fz > top_z)
    }
}

/// Authentic Tibia 7.72 2D software renderer using `Tibia.pic` skins and bitmap fonts.
pub struct SoftwareRenderer {
    sprite_cache: HashMap<SpriteId, SpriteBitmap>,
    skin: Option<TibiaSkinAtlas>,
    fonts: Option<TibiaFontSet>,
    chrome_loaded: bool,
    map_buf: FrameBuffer,
    ui_buf: FrameBuffer,
}

impl Default for SoftwareRenderer {
    fn default() -> Self {
        Self::new()
    }
}

impl SoftwareRenderer {
    #[must_use]
    pub fn new() -> Self {
        Self {
            sprite_cache: HashMap::new(),
            skin: None,
            fonts: None,
            chrome_loaded: false,
            map_buf: FrameBuffer::new(1, 1, [0, 0, 0, 255]),
            ui_buf: FrameBuffer::new(1, 1, [0, 0, 0, 0]),
        }
    }

    fn ensure_chrome(&mut self, assets: &dyn AssetProvider) {
        if !self.chrome_loaded {
            self.skin = TibiaSkinAtlas::from_assets(assets);
            self.fonts = TibiaFontSet::from_assets(assets);
            self.chrome_loaded = true;
        }
    }

    fn get_sprite(&mut self, assets: &dyn AssetProvider, id: SpriteId) -> Option<&SpriteBitmap> {
        if id.0 == 0 {
            return None;
        }
        if let std::collections::hash_map::Entry::Vacant(e) = self.sprite_cache.entry(id) {
            let bmp = assets.load_sprite(id).ok()?;
            e.insert(bmp);
        }
        self.sprite_cache.get(&id)
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_ui_text(
        &self,
        fb: &mut FrameBuffer,
        x: i32,
        y: i32,
        font_id: u8,
        rgb: [u8; 3],
        align: TextAlign,
        text: &str,
    ) {
        if let Some(fonts) = &self.fonts {
            fonts.draw_text(fb, x, y, font_id, rgb, align, text);
        } else {
            match align {
                TextAlign::Left => fb.draw_text(x, y, text, rgb),
                TextAlign::Center => fb.draw_text_centered(x, y, text, rgb),
                TextAlign::Right => fb.draw_text(x - (text.len() as i32) * 6, y, text, rgb),
            }
        }
    }

    fn draw_button_43(
        &self,
        fb: &mut FrameBuffer,
        x: i32,
        y: i32,
        label: &str,
        pressed: bool,
    ) -> Rect {
        let r = Rect { x, y, w: 43, h: 20 };
        if let Some(skin) = &self.skin {
            skin.draw_skin(fb, x, y, 43, 20, if pressed { 13 } else { 12 });
        } else {
            fb.fill_rect(x, y, 43, 20, [74, 72, 68, 255]);
            fb.draw_rect_border(x, y, 43, 20, [120, 118, 112, 255]);
        }
        let dy = if pressed { 1 } else { 0 };
        self.draw_ui_text(fb, x + 21, y + 4 + dy, 3, [215, 215, 215], TextAlign::Center, label);
        r
    }

    fn draw_button_86(
        &self,
        fb: &mut FrameBuffer,
        x: i32,
        y: i32,
        label: &str,
        font_id: u8,
        pressed: bool,
    ) -> Rect {
        let r = Rect { x, y, w: 86, h: 20 };
        if let Some(skin) = &self.skin {
            skin.draw_skin(fb, x, y, 86, 20, if pressed { 19 } else { 18 });
        } else {
            fb.fill_rect(x, y, 86, 20, [74, 72, 68, 255]);
            fb.draw_rect_border(x, y, 86, 20, [120, 118, 112, 255]);
        }
        let dy = if pressed { 1 } else { 0 };
        let ty = if font_id == 3 { y + 5 + dy } else { y + 3 + dy };
        self.draw_ui_text(fb, x + 43, ty, font_id, [230, 230, 230], TextAlign::Center, label);
        r
    }

    /// Renders the login screen at default `640x480` (used by headless preview).
    pub fn render_login_screen(
        &mut self,
        assets: &dyn AssetProvider,
        state: &LoginScreenState,
    ) -> FrameBuffer {
        let (fb, _) = self.render_login_screen_sized(assets, state, 640, 480, ViewportMode::Classic1To1, VisualStyle::Classic1To1);
        fb
    }

    /// Renders the login screen scaled cleanly into any window size `win_w x win_h`.
    pub fn render_login_screen_sized(
        &mut self,
        assets: &dyn AssetProvider,
        state: &LoginScreenState,
        win_w: u32,
        win_h: u32,
        mode: ViewportMode,
        style: VisualStyle,
    ) -> (FrameBuffer, LoginUiLayout) {
        self.ensure_chrome(assets);
        let mut layout = LoginUiLayout::default();
        let w = win_w.max(640);
        let h = win_h.max(480);

        let mut fb = FrameBuffer::new(w, h, [28, 26, 24, 255]);
        if let Some(skin) = &self.skin {
            skin.draw_skin(&mut fb, 0, 0, w as i32, h as i32, 7);
        }
        if let Ok(bg) = assets.load_pic(0) {
            let bg_fb = FrameBuffer {
                width: bg.width,
                height: bg.height,
                rgba: bg.rgba,
            };
            let dst = fit_aspect(bg.width, bg.height, Rect { x: 0, y: 0, w: w as i32, h: h as i32 });
            fb.blit_fb_scaled(&bg_fb, dst);
        }

        // Ornate left main menu (`FUN_004ad7f0`).
        let menu_x = 50;
        let menu_y = h as i32 - 220;
        let menu_w = 104;
        let menu_h = 166;
        if let Some(skin) = &self.skin {
            skin.draw_ornate_menu_frame(&mut fb, menu_x, menu_y, menu_w, menu_h);
        } else {
            fb.fill_rect(menu_x, menu_y, menu_w, menu_h, [54, 52, 48, 240]);
            fb.draw_rect_border(menu_x, menu_y, menu_w, menu_h, [130, 124, 108, 255]);
        }

        let bx = menu_x + 9;
        layout.enter_game_btn = Some(self.draw_button_86(
            &mut fb,
            bx,
            menu_y + 12,
            "Enter Game",
            4,
            matches!(state.modal, LoginModal::EnterGame),
        ));
        self.draw_button_86(&mut fb, bx, menu_y + 42, "Access Account", 3, false);
        layout.options_btn = Some(self.draw_button_86(
            &mut fb,
            bx,
            menu_y + 72,
            "Options",
            4,
            matches!(state.modal, LoginModal::Options),
        ));
        layout.info_btn = Some(self.draw_button_86(
            &mut fb,
            bx,
            menu_y + 102,
            "Info",
            4,
            matches!(state.modal, LoginModal::Info),
        ));
        layout.exit_game_btn = Some(self.draw_button_86(&mut fb, bx, menu_y + 132, "Exit Game", 4, false));

        match &state.modal {
            LoginModal::None => {}
            LoginModal::EnterGame => {
                let mw = 268;
                let mh = 204;
                let mx = (w as i32 - mw) / 2 + 24;
                let my = (h as i32 - mh) / 2;
                self.draw_modal_chrome(&mut fb, mx, my, mw, mh, "Enter Game");

                let fields = [
                    ("Account number:", state.account.as_str(), false),
                    ("Password:", state.password.as_str(), true),
                    ("Server host:", state.host.as_str(), false),
                    ("Login port:", state.port.as_str(), false),
                ];

                let mut fy = my + 28;
                for (idx, (label, value, masked)) in fields.iter().enumerate() {
                    self.draw_ui_text(&mut fb, mx + 14, fy + 2, 4, [192, 192, 192], TextAlign::Left, label);
                    let fx = mx + 114;
                    let fw = mw - 128;
                    let fh = 18;
                    let frect = Rect { x: fx, y: fy, w: fw, h: fh };
                    match idx {
                        0 => layout.account_field = Some(frect),
                        1 => layout.password_field = Some(frect),
                        2 => layout.host_field = Some(frect),
                        _ => layout.port_field = Some(frect),
                    }
                    let focused = state.focused_field == idx;
                    fb.fill_rect(fx, fy, fw, fh, [54, 54, 54, 255]);
                    if let Some(skin) = &self.skin {
                        skin.draw_sunken_box(&mut fb, fx, fy, fw, fh);
                    }
                    if focused {
                        fb.draw_rect_border(fx - 1, fy - 1, fw + 2, fh + 2, [205, 185, 115, 255]);
                    }
                    let shown = if *masked {
                        "*".repeat(value.len())
                    } else {
                        (*value).to_owned()
                    };
                    let text = if focused { format!("{shown}|") } else { shown };
                    self.draw_ui_text(&mut fb, fx + 4, fy + 2, 4, [240, 240, 240], TextAlign::Left, &text);
                    fy += 25;
                }

                self.draw_ui_text(
                    &mut fb,
                    mx + mw / 2,
                    my + 136,
                    4,
                    [210, 200, 155],
                    TextAlign::Center,
                    &state.status,
                );
                self.draw_modal_divider(&mut fb, mx, my + 160, mw);
                layout.ok_btn = Some(self.draw_button_43(&mut fb, mx + mw - 106, my + 170, "Ok", false));
                layout.cancel_btn = Some(self.draw_button_43(&mut fb, mx + mw - 56, my + 170, "Cancel", false));
            }
            LoginModal::CharacterList {
                motd,
                characters,
                selected_idx,
                premium_days,
            } => {
                let mw = 280;
                let mh = 228;
                let mx = (w as i32 - mw) / 2 + 24;
                let my = (h as i32 - mh) / 2;
                self.draw_modal_chrome(&mut fb, mx, my, mw, mh, "Select Character");

                if let Some(m) = motd {
                    let clean = m.lines().nth(1).unwrap_or(m.as_str());
                    let clipped: String = clean.chars().take(42).collect();
                    self.draw_ui_text(&mut fb, mx + 14, my + 24, 3, [195, 195, 160], TextAlign::Left, &clipped);
                }

                let lx = mx + 14;
                let ly = my + 40;
                let lw = mw - 28;
                let lh = 122;
                fb.fill_rect(lx, ly, lw, lh, [50, 50, 50, 255]);
                if let Some(skin) = &self.skin {
                    skin.draw_sunken_box(&mut fb, lx, ly, lw, lh);
                }
                for (idx, ch) in characters.iter().enumerate() {
                    let row_y = ly + 4 + (idx as i32) * 18;
                    if row_y + 16 > ly + lh - 4 {
                        break;
                    }
                    let rr = Rect {
                        x: lx + 2,
                        y: row_y,
                        w: lw - 4,
                        h: 17,
                    };
                    if idx == *selected_idx {
                        fb.fill_rect(rr.x, rr.y, rr.w, rr.h, [92, 92, 92, 255]);
                    }
                    let label = format!("{} ({})", ch.name, ch.world);
                    self.draw_ui_text(
                        &mut fb,
                        rr.x + 5,
                        rr.y + 1,
                        4,
                        if idx == *selected_idx { [255, 255, 255] } else { [200, 200, 200] },
                        TextAlign::Left,
                        &label,
                    );
                    layout.char_entries.push((idx, rr));
                }

                let status_line = if *premium_days > 0 {
                    format!("Premium Account ({premium_days} days left)")
                } else {
                    "Free Account".to_owned()
                };
                self.draw_ui_text(&mut fb, mx + 14, my + 168, 4, [185, 205, 165], TextAlign::Left, &status_line);
                self.draw_modal_divider(&mut fb, mx, my + 186, mw);
                layout.ok_btn = Some(self.draw_button_43(&mut fb, mx + mw - 106, my + 196, "Ok", false));
                layout.cancel_btn = Some(self.draw_button_43(&mut fb, mx + mw - 56, my + 196, "Cancel", false));
            }
            LoginModal::Info => {
                let mw = 280;
                let mh = 152;
                let mx = (w as i32 - mw) / 2 + 24;
                let my = (h as i32 - mh) / 2;
                self.draw_modal_chrome(&mut fb, mx, my, mw, mh, "Info");
                let lines = [
                    "OpenTibia 7.72 Rust Client",
                    "Protocol: RSA-1024 + XTEA (32 cycles)",
                    "Assets: Tibia.dat / .spr / .pic",
                    "Controls: Arrows walk, Click autowalk,",
                    "Right-click use/attack, Shift+Click look",
                ];
                for (i, line) in lines.iter().enumerate() {
                    self.draw_ui_text(&mut fb, mx + 14, my + 28 + (i as i32) * 14, 4, [205, 205, 205], TextAlign::Left, line);
                }
                self.draw_modal_divider(&mut fb, mx, my + 108, mw);
                layout.cancel_btn = Some(self.draw_button_43(&mut fb, mx + mw - 56, my + 118, "Ok", false));
            }
            LoginModal::Options => {
                let mw = 280;
                let mh = 148;
                let mx = (w as i32 - mw) / 2 + 24;
                let my = (h as i32 - mh) / 2;
                self.draw_modal_chrome(&mut fb, mx, my, mw, mh, "Options");
                let style_label = match style {
                    VisualStyle::Classic1To1 => "Mode: Classic 1:1 (F1/F2)",
                    VisualStyle::HdEnhanced => "Mode: Enhanced HD (F1/F2)",
                };
                let vp_label = match mode {
                    ViewportMode::Classic1To1 => "800x600 • 15x11 Classic",
                    ViewportMode::ExtendedFogOfWar { .. } => "1280x720 • 21x13 Enhanced",
                };
                let r1 = Rect { x: mx + 14, y: my + 30, w: mw - 28, h: 22 };
                let r2 = Rect { x: mx + 14, y: my + 60, w: mw - 28, h: 22 };
                if let Some(skin) = &self.skin {
                    skin.draw_raised_box(&mut fb, r1.x, r1.y, r1.w, r1.h);
                    skin.draw_raised_box(&mut fb, r2.x, r2.y, r2.w, r2.h);
                }
                self.draw_ui_text(&mut fb, r1.x + r1.w / 2, r1.y + 4, 4, [230, 230, 230], TextAlign::Center, style_label);
                self.draw_ui_text(&mut fb, r2.x + r2.w / 2, r2.y + 4, 4, [230, 230, 230], TextAlign::Center, vp_label);
                layout.opt_toggle_style_btn = Some(r1);
                layout.opt_toggle_viewport_btn = Some(r2);
                self.draw_modal_divider(&mut fb, mx, my + 104, mw);
                layout.cancel_btn = Some(self.draw_button_43(&mut fb, mx + mw - 56, my + 114, "Ok", false));
            }
        }

        (fb, layout)
    }

    fn draw_modal_chrome(&self, fb: &mut FrameBuffer, x: i32, y: i32, w: i32, h: i32, title: &str) {
        if let Some(skin) = &self.skin {
            skin.draw_dialog_frame(fb, x, y, w, h);
        } else {
            fb.fill_rect(x, y, w, h, [64, 62, 58, 245]);
            fb.draw_rect_border(x, y, w, h, [120, 118, 110, 255]);
        }
        self.draw_ui_text(fb, x + w / 2, y + 2, 4, [215, 215, 215], TextAlign::Center, title);
    }

    fn draw_modal_divider(&self, fb: &mut FrameBuffer, x: i32, y: i32, w: i32) {
        fb.fill_rect(x + 12, y, w - 24, 1, [38, 38, 38, 255]);
        fb.fill_rect(x + 12, y + 1, w - 24, 1, [118, 118, 118, 255]);
    }

    /// Convenience wrapper rendering at the default `1280x720` Enhanced resolution.
    pub fn render(
        &mut self,
        world: &WorldState,
        assets: &dyn AssetProvider,
        projection: &dyn Projection,
        mode: ViewportMode,
        style: VisualStyle,
        console: &ConsoleUiState,
    ) -> (FrameBuffer, UiLayout) {
        self.render_sized(world, assets, projection, mode, style, console, 1280, 720)
    }

    /// Renders the full client into a single CPU `FrameBuffer` (used by CPU fallback, web, and tests).
    #[allow(clippy::too_many_arguments)]
    pub fn render_sized(
        &mut self,
        world: &WorldState,
        assets: &dyn AssetProvider,
        projection: &dyn Projection,
        mode: ViewportMode,
        style: VisualStyle,
        console: &ConsoleUiState,
        win_w: u32,
        win_h: u32,
    ) -> (FrameBuffer, UiLayout) {
        let (spec, layout) =
            self.render_composed_internal(world, assets, projection, mode, style, console, win_w, win_h);
        let mut out = FrameBuffer::new(self.ui_buf.width, self.ui_buf.height, [15, 18, 24, 255]);
        let dst = Rect {
            x: spec.dst_x.round() as i32,
            y: spec.dst_y.round() as i32,
            w: spec.dst_w.round() as i32,
            h: spec.dst_h.round() as i32,
        };
        out.blit_uv_bilinear(&self.map_buf, spec.uv_rect, dst);
        out.composite_over(&self.ui_buf);
        (out, layout)
    }

    /// Renders split GPU layers (`map_fb` + transparent-viewport `ui_fb`) with zero per-frame
    /// heap reallocations and subpixel UV camera scrolling for 60 FPS Vulkan presentation.
    #[allow(clippy::too_many_arguments)]
    pub fn render_composed_sized(
        &mut self,
        world: &WorldState,
        assets: &dyn AssetProvider,
        projection: &dyn Projection,
        mode: ViewportMode,
        style: VisualStyle,
        console: &ConsoleUiState,
        win_w: u32,
        win_h: u32,
    ) -> (&FrameBuffer, &FrameBuffer, MapCompositeSpec, UiLayout) {
        let (spec, layout) =
            self.render_composed_internal(world, assets, projection, mode, style, console, win_w, win_h);
        (&self.map_buf, &self.ui_buf, spec, layout)
    }

    #[allow(clippy::too_many_arguments)]
    fn render_composed_internal(
        &mut self,
        world: &WorldState,
        assets: &dyn AssetProvider,
        projection: &dyn Projection,
        mode: ViewportMode,
        _style: VisualStyle,
        console: &ConsoleUiState,
        win_w: u32,
        win_h: u32,
    ) -> (MapCompositeSpec, UiLayout) {
        self.ensure_chrome(assets);

        // Always Enhanced mode: 17x13 live tile buffer (15x11 visible + 1-tile subpixel scroll margin),
        // 100% inside Tibia 7.72's 18x14 AwareRange -> zero black bars, zero flicker.
        let style = VisualStyle::HdEnhanced;
        let total_w = win_w.max(800);
        let total_h = win_h.max(540);
        let console_h = (console.console_height as u32).clamp(112, (total_h / 2).max(168));
        let area_w = total_w - SIDEBAR_WIDTH;
        let area_h = total_h - console_h;

        let cols = 17u32;
        let rows = 13u32;
        let tile_px = projection.tile_size_px().round() as u32;
        let map_w = cols * tile_px;
        let map_h = rows * tile_px;

        let vp_dst = Rect {
            x: 0,
            y: 0,
            w: area_w as i32,
            h: area_h as i32,
        };

        let center = world.player.position;
        let half_x = (cols / 2) as i32; // 8
        let half_y = (rows / 2) as i32; // 6
        let map_clip = Rect {
            x: 0,
            y: 0,
            w: map_w as i32,
            h: map_h as i32,
        };

        // Reuse persistent framebuffers (zero heap reallocation after first frame).
        let mut map_fb = std::mem::replace(&mut self.map_buf, FrameBuffer::new(0, 0, [0; 4]));
        map_fb.resize_clear(map_w, map_h, [0, 0, 0, 255]);
        let mut fb = std::mem::replace(&mut self.ui_buf, FrameBuffer::new(0, 0, [0; 4]));
        fb.resize_clear(total_w, total_h, [0, 0, 0, 0]);

        // Subpixel camera offset in map pixels, applied smoothly in Vulkan GPU UVs.
        let px_scale = tile_px as f32 / 32.0;
        let (walk_off_x, walk_off_y) = world
            .creatures
            .get(world.player.id)
            .map(|p| (p.walk_offset_x * px_scale, p.walk_offset_y * px_scale))
            .unwrap_or((0.0, 0.0));
        let cam_off_x = 0i32;
        let cam_off_y = 0i32;

        // Aspect-preserving full-bleed cover crop inside the safe 15x11 live region (480x352).
        let base_w = 15.0 * tile_px as f32;
        let base_h = 11.0 * tile_px as f32;
        let dst_aspect = (vp_dst.w.max(1) as f32) / (vp_dst.h.max(1) as f32);
        let (vis_w, vis_h) = if dst_aspect > base_w / base_h {
            (base_w, base_w / dst_aspect)
        } else {
            (base_h * dst_aspect, base_h)
        };
        let cam_cx = (half_x as f32 + 0.5) * tile_px as f32 + walk_off_x;
        let cam_cy = (half_y as f32 + 0.5) * tile_px as f32 + walk_off_y;
        let uv_orig_x = (cam_cx - vis_w * 0.5).clamp(0.0, (map_w as f32 - vis_w).max(0.0));
        let uv_orig_y = (cam_cy - vis_h * 0.5).clamp(0.0, (map_h as f32 - vis_h).max(0.0));
        let spec = MapCompositeSpec {
            dst_x: vp_dst.x as f32,
            dst_y: vp_dst.y as f32,
            dst_w: vp_dst.w as f32,
            dst_h: vp_dst.h as f32,
            uv_rect: [
                uv_orig_x / map_w as f32,
                uv_orig_y / map_h as f32,
                vis_w / map_w as f32,
                vis_h / map_h as f32,
            ],
        };

        let mut layout = UiLayout {
            viewport_rect: Some(vp_dst),
            center_pos: center,
            cols,
            rows,
            map_uv_origin: (uv_orig_x, uv_orig_y),
            map_uv_size: (vis_w, vis_h),
            ..Default::default()
        };

        // Precompute floor-order traversal (bottom -> top) and apply exact 7.72
        // 5-tile cross roof-cover cutoff (`0x4c7750`) BEFORE `highest_full_ground_z`.
        let mut draw_floors = tibia_protocol::visible_floors(center.z);
        draw_floors.sort_by(|a, b| b.cmp(a));
        let mut min_visible_z = if center.z >= 8 { center.z } else { 0 };
        if center.z <= 7 && center.z > 0 {
            let dat = assets.dat_file();
            for &(cdx, cdy) in &[(0, 0), (-1, 0), (1, 0), (0, -1), (0, 1)] {
                let base = center.offset(cdx, cdy);
                if dat.is_some_and(|d| !world.map.is_field_transparent(base, d)) {
                    continue;
                }
                for check_z in (0..center.z).rev() {
                    if check_z < min_visible_z {
                        break;
                    }
                    let dz = center.z as i32 - check_z as i32;
                    let vert_pos = Position::new(base.x, base.y, check_z);
                    let vert_blocked = world.map.get_tile(vert_pos).is_some_and(|t| {
                        t.static_items().next().is_some_and(|it| {
                            assets
                                .thing(ThingCategory::Item, ThingId(it.id as u32))
                                .is_some_and(|m| m.flags.is_ground() && !m.flags.dont_hide)
                        })
                    });
                    let proj_pos = Position::new(
                        (base.x as i32 + dz).clamp(0, u16::MAX as i32) as u16,
                        (base.y as i32 + dz).clamp(0, u16::MAX as i32) as u16,
                        check_z,
                    );
                    let proj_blocked = world.map.get_tile(proj_pos).is_some_and(|t| {
                        t.static_items().next().is_some_and(|it| {
                            assets
                                .thing(ThingCategory::Item, ThingId(it.id as u32))
                                .is_some_and(|m| {
                                    (m.flags.is_ground() || m.flags.on_bottom) && !m.flags.dont_hide
                                })
                        })
                    });
                    if vert_blocked || proj_blocked {
                        min_visible_z = min_visible_z.max(check_z + 1);
                        break;
                    }
                }
            }
        }
        draw_floors.retain(|&fz| fz >= min_visible_z);

        // `highest_full_ground_z` (`0x4c79f4`): highest (smallest z) floor in remaining
        // `draw_floors` whose first object has `FULLGROUND` (`0x1e`).
        let grid_w = (cols as usize) + 3;
        let grid_h = (rows as usize) + 3;
        let mut highest_full_ground_z = vec![u8::MAX; grid_w * grid_h];
        for &fz in &draw_floors {
            let dz = center.z as i32 - fz as i32;
            for vy in -1..=(rows as i32 + 1) {
                for vx in -1..=(cols as i32 + 1) {
                    let base_tile = center.offset(vx - half_x, vy - half_y);
                    let pos = Position::new(
                        (base_tile.x as i32 + dz).clamp(0, u16::MAX as i32) as u16,
                        (base_tile.y as i32 + dz).clamp(0, u16::MAX as i32) as u16,
                        fz,
                    );
                    if let Some(tile) = world.map.get_tile(pos)
                        && tile.static_items().next().is_some_and(|it| {
                            assets
                                .thing(ThingCategory::Item, ThingId(it.id as u32))
                                .is_some_and(|m| m.flags.full_ground)
                        })
                    {
                        let slot =
                            &mut highest_full_ground_z[((vy + 1) as usize) * grid_w + (vx + 1) as usize];
                        if fz < *slot {
                            *slot = fz;
                        }
                    }
                }
            }
        }

        // Precompute interpolated missile tile owners once per frame.
        let active_missiles: Vec<(Position, i32, i32, usize)> = world
            .effects
            .missiles
            .iter()
            .enumerate()
            .map(|(idx, m)| {
                let t = (m.elapsed_ms as f32 / m.duration_ms.max(1) as f32).clamp(0.0, 1.0);
                let fx_w = m.from.x as f32 + (m.to.x as i32 - m.from.x as i32) as f32 * t;
                let fy_w = m.from.y as f32 + (m.to.y as i32 - m.from.y as i32) as f32 * t;
                let tx = fx_w.round() as i32;
                let ty = fy_w.round() as i32;
                let sub_x = ((fx_w - tx as f32) * 32.0).round() as i32;
                let sub_y = ((fy_w - ty as f32) * 32.0).round() as i32;
                (
                    Position::new(
                        tx.clamp(0, u16::MAX as i32) as u16,
                        ty.clamp(0, u16::MAX as i32) as u16,
                        m.from.z,
                    ),
                    sub_x,
                    sub_y,
                    idx,
                )
            })
            .collect();

        // Multi-floor padded light grid covering `(-1..=cols+1, -1..=rows+1)`.
        let mut light_grid = LightGrid::new_for_floor(
            grid_w,
            grid_h,
            tibia_world::AmbientLight { level: 0, color: 0 },
            8,
        );
        let floor_ambient = {
            let eff = if center.z >= 8 {
                0u16
            } else {
                world.ambient_light.level as u16
            };
            let base = color_216_to_rgb(world.ambient_light.color);
            [
                ((base[0] as u16 * eff) / 255) as u8,
                ((base[1] as u16 * eff) / 255) as u8,
                ((base[2] as u16 * eff) / 255) as u8,
            ]
        };
        let surface_hole_ambient = {
            let eff = world.ambient_light.level.saturating_sub(1) as u16;
            let base = color_216_to_rgb(world.ambient_light.color);
            [
                ((base[0] as u16 * eff) / 255) as u8,
                ((base[1] as u16 * eff) / 255) as u8,
                ((base[2] as u16 * eff) / 255) as u8,
            ]
        };

        let mut overlays: Vec<(i32, i32, String, u8)> = Vec::new();
        let mut fow_tiles: Vec<(i32, i32)> = Vec::new();
        let mut has_ground = vec![false; grid_w * grid_h];
        let anim_tick = console.anim_tick;

        for (floor_idx, &fz) in draw_floors.iter().enumerate() {
            let dz = center.z as i32 - fz as i32;

            // Classic Tibia 4/5 darkening applied ONCE to `light_map` when reaching player floor (`0x4c7c8c`).
            if fz == center.z && floor_idx > 0 {
                light_grid.dim_floor_4_5();
            }

            // Initialize ambient and vertical `TRANSLUCENT` (`0x17`) light propagation for floor `fz`.
            for vy in -1..=(rows as i32 + 1) {
                for vx in -1..=(cols as i32 + 1) {
                    let gx = (vx + 1) as usize;
                    let gy = (vy + 1) as usize;
                    let g_idx = gy * grid_w + gx;
                    let base_tile = center.offset(vx - half_x, vy - half_y);
                    let pos = Position::new(
                        (base_tile.x as i32 + dz).clamp(0, u16::MAX as i32) as u16,
                        (base_tile.y as i32 + dz).clamp(0, u16::MAX as i32) as u16,
                        fz,
                    );
                    let tile_opt = world.map.get_tile(pos);
                    let tile_has_ground = tile_opt.is_some_and(|t| {
                        t.static_items().next().is_some_and(|it| {
                            assets
                                .thing(ThingCategory::Item, ThingId(it.id as u32))
                                .is_some_and(|m| m.flags.is_ground())
                        })
                    });
                    has_ground[g_idx] = tile_has_ground;

                    if floor_idx == 0 || tile_has_ground {
                        let prev = light_grid.get(gx, gy);
                        light_grid.set_cell(gx, gy, floor_ambient);
                        if floor_idx > 0
                            && tile_opt.is_some_and(|t| {
                                t.static_items().any(|it| {
                                    assets
                                        .thing(ThingCategory::Item, ThingId(it.id as u32))
                                        .is_some_and(|m| m.flags.floor_change)
                                })
                            })
                        {
                            light_grid.max_cell(
                                gx,
                                gy,
                                [
                                    ((prev[0] as u16 * 4) / 5) as u8,
                                    ((prev[1] as u16 * 4) / 5) as u8,
                                    ((prev[2] as u16 * 4) / 5) as u8,
                                ],
                            );
                        }
                    }

                    // Sunlight streaming into z=8 through a translucent hole on surface z=7 (`0x4c7e6b`).
                    if fz == 8 {
                        let above = Position::new(pos.x, pos.y, 7);
                        if world.map.get_tile(above).is_some_and(|t| {
                            t.static_items().any(|it| {
                                assets
                                    .thing(ThingCategory::Item, ThingId(it.id as u32))
                                    .is_some_and(|m| m.flags.floor_change)
                            })
                        }) {
                            light_grid.set_cell(gx, gy, surface_hole_ambient);
                        }
                    }
                }
            }

            // Exact 7.72 scan order (`0x4c7ece`): outer `vx`, inner `vy`.
            for vx in -1..=(cols as i32 + 1) {
                for vy in -1..=(rows as i32 + 1) {
                    self.draw_field_tile(
                        &mut map_fb,
                        world,
                        assets,
                        projection,
                        &mut light_grid,
                        &has_ground,
                        &highest_full_ground_z,
                        grid_w,
                        cols,
                        rows,
                        half_x,
                        half_y,
                        center,
                        tile_px,
                        px_scale,
                        cam_off_x,
                        cam_off_y,
                        style,
                        console,
                        anim_tick,
                        map_clip,
                        &active_missiles,
                        &mut fow_tiles,
                        &mut overlays,
                        vx,
                        vy,
                        fz,
                        0,
                    );
                }
            }
        }

        // Lightmap pass shifted with `cam_off_x/y`: smooth Gouraud mesh matching Tibia 7.72 (`0x4c7f3b`).
        if console.show_light {
            map_fb.apply_smooth_lightmap_offset(tile_px as f32, cam_off_x, cam_off_y, &light_grid);
        }

        // Fog of War dim pass for explored tiles outside the live server range.
        let fow_color = match style {
            VisualStyle::Classic1To1 => [10, 14, 24, 148],
            VisualStyle::HdEnhanced => [12, 18, 30, 128],
        };
        for (bx, by) in fow_tiles {
            map_fb.fill_rect(bx, by, tile_px as i32, tile_px as i32, fow_color);
        }

        // Map-to-native-screen projection so creature names, HP bars, floating text, and
        // speech bubbles render razor-sharp on the UI layer synced with GPU subpixel scroll.
        let map_to_screen = |mx: f32, my: f32| -> (i32, i32) {
            let sx = vp_dst.x as f32 + ((mx - uv_orig_x) / vis_w) * vp_dst.w as f32;
            let sy = vp_dst.y as f32 + ((my - uv_orig_y) / vis_h) * vp_dst.h as f32;
            (sx.round() as i32, sy.round() as i32)
        };

        // Outlined Font 2 (`pic[4]`) creature names & crisp HP bars on native UI layer.
        let mut occupied: Vec<(i32, i32, i32)> = Vec::new();
        for (cx, cy, name, hp_pct) in overlays {
            let (sx, sy) = map_to_screen(cx as f32, cy as f32);
            if sx < vp_dst.x - 40 || sx > vp_dst.x + vp_dst.w + 40 || sy < vp_dst.y + 18 || sy > vp_dst.y + vp_dst.h - 4 {
                continue;
            }
            let color = health_bar_rgb(hp_pct);
            self.draw_ui_text(&mut fb, sx, sy - 18, 2, color, TextAlign::Center, &name);
            let bar_w = 40;
            let bx = sx - bar_w / 2;
            fb.fill_rect(bx, sy, bar_w, 6, [10, 12, 16, 235]);
            let fill = ((bar_w - 2) as u32 * hp_pct.min(100) as u32 / 100) as i32;
            fb.fill_rect(bx + 1, sy + 1, fill, 4, [color[0], color[1], color[2], 255]);
            occupied.push((sx, sy - 18, 26));
        }

        // Floating animated text (0x84) in Font 2 (`pic[4]`) on native UI layer.
        for at in &world.effects.animated_texts {
            if at.pos.z != center.z {
                continue;
            }
            let vx = at.pos.x as i32 - center.x as i32 + half_x;
            let vy = at.pos.y as i32 - center.y as i32 + half_y;
            let (bx, by) = projection.project_tile(vx, vy, 0.0);
            let rise = ((at.elapsed_ms * 24) / at.duration_ms.max(1)) as f32;
            let (sx, sy) = map_to_screen(
                (bx + tile_px as i32 / 2) as f32,
                (by + 2) as f32 - rise,
            );
            if vp_dst.contains(sx, sy) {
                let rgb = color_216_to_rgb(at.color);
                self.draw_ui_text(&mut fb, sx, sy, 2, rgb, TextAlign::Center, &at.text);
            }
        }

        // Overhead speech bubbles (0xAA) on native UI layer.
        let bubble_max_w = (vp_dst.w - 40).clamp(180, 320);
        for sb in &world.effects.speech_bubbles {
            if sb.pos.z != center.z {
                continue;
            }
            if console
                .config_snapshot
                .ignored_players
                .iter()
                .any(|ig| ig.eq_ignore_ascii_case(&sb.sender))
            {
                continue;
            }
            let vx = sb.pos.x as i32 - center.x as i32 + half_x;
            let vy = sb.pos.y as i32 - center.y as i32 + half_y;
            let (bx, by) = projection.project_tile(vx, vy, 0.0);
            let (sx, sy) = map_to_screen((bx + tile_px as i32 / 2) as f32, by as f32);
            let header = format!("{} says:", sb.sender);
            let lines = if let Some(fonts) = &self.fonts {
                fonts.wrap_lines(2, &sb.text, bubble_max_w)
            } else {
                vec![sb.text.clone()]
            };
            let line_h = self.fonts.as_ref().map_or(14, |f| f.line_height(2));
            let total_bh = (lines.len() as i32 + 1) * line_h;
            let cx = sx.clamp(vp_dst.x + bubble_max_w / 2 + 12, vp_dst.x + vp_dst.w - bubble_max_w / 2 - 12);
            let mut top_y = (sy - 34 - total_bh).clamp(vp_dst.y + 8, (vp_dst.y + vp_dst.h - total_bh - 8).max(vp_dst.y + 8));
            for _ in 0..8 {
                let mut bumped = false;
                for &(ox, oy, oh) in &occupied {
                    if (ox - cx).abs() < 180 && top_y < oy + oh + 3 && top_y + total_bh > oy - 3 {
                        let next_y = (oy - total_bh - 4).max(vp_dst.y + 8);
                        if next_y < top_y {
                            top_y = next_y;
                            bumped = true;
                        }
                    }
                }
                if !bumped {
                    break;
                }
            }
            occupied.push((cx, top_y, total_bh));
            self.draw_ui_text(&mut fb, cx, top_y, 2, [255, 240, 90], TextAlign::Center, &header);
            for (li, ln) in lines.iter().enumerate() {
                self.draw_ui_text(
                    &mut fb,
                    cx,
                    top_y + ((li as i32) + 1) * line_h,
                    2,
                    [255, 240, 90],
                    TextAlign::Center,
                    ln,
                );
            }
        }

        // Crosshair targeting banner & reticle (`Use with...` / `Trade with...`).
        if !matches!(console.targeting, TargetingKind::None) {
            let hint = match console.targeting {
                TargetingKind::UseWith { .. } => "Select target to use item (Esc to cancel)",
                TargetingKind::TradeWith { .. } => "Select player to trade with (Esc to cancel)",
                TargetingKind::None => "",
            };
            let hw = self.fonts.as_ref().map_or(hint.len() as i32 * 6, |f| f.measure(4, hint)) + 20;
            let hx = vp_dst.x + (vp_dst.w - hw) / 2;
            fb.fill_rect(hx, vp_dst.y + 10, hw, 24, [18, 22, 32, 230]);
            fb.draw_rect_border(hx, vp_dst.y + 10, hw, 24, [235, 195, 95, 255]);
            self.draw_ui_text(&mut fb, hx + hw / 2, vp_dst.y + 15, 4, [250, 235, 165], TextAlign::Center, hint);
            let (cx, cy) = console.cursor_px;
            if vp_dst.contains(cx, cy) {
                fb.fill_rect(cx - 10, cy, 21, 1, [255, 255, 255, 235]);
                fb.fill_rect(cx, cy - 10, 1, 21, [255, 255, 255, 235]);
                fb.draw_rect_border(cx - 5, cy - 5, 11, 11, [255, 215, 60, 255]);
            }
        }

        // Login queue wait notice if active.
        if let Some(wait) = &world.login_wait {
            let msg = format!("{} ({}s)", wait.message, wait.wait_seconds);
            let bw = (self.fonts.as_ref().map_or(msg.len() as i32 * 6, |f| f.measure(4, &msg)) + 24).min(vp_dst.w - 16);
            let bx = vp_dst.x + (vp_dst.w - bw) / 2;
            fb.fill_rect(bx, vp_dst.y + 10, bw, 24, [20, 32, 58, 235]);
            fb.draw_rect_border(bx, vp_dst.y + 10, bw, 24, [130, 175, 245, 255]);
            self.draw_ui_text(&mut fb, bx + bw / 2, vp_dst.y + 15, 4, [235, 242, 255], TextAlign::Center, &msg);
        }

        // Disconnect banner if server closed the socket unexpectedly.
        if let Some(err) = &world.disconnected_error {
            let bw = (self.fonts.as_ref().map_or(err.len() as i32 * 6, |f| f.measure(4, err)) + 24).min(vp_dst.w - 16);
            let bx = vp_dst.x + (vp_dst.w - bw) / 2;
            fb.fill_rect(bx, vp_dst.y + vp_dst.h - 32, bw, 24, [104, 22, 26, 240]);
            fb.draw_rect_border(bx, vp_dst.y + vp_dst.h - 32, bw, 24, [245, 130, 130, 255]);
            self.draw_ui_text(&mut fb, bx + bw / 2, vp_dst.y + vp_dst.h - 27, 4, [255, 238, 238], TextAlign::Center, err);
        }

        // Right sidebar flush right (`total_w - SIDEBAR_WIDTH`, full window height).
        self.draw_sidebar(
            &mut fb,
            world,
            assets,
            console,
            area_w as i32,
            0,
            total_h as i32,
            &mut layout,
        );

        // Bottom console flush bottom-left (`0 .. area_w`), resizable via top handle.
        self.draw_console(
            &mut fb,
            world,
            console,
            0,
            area_h as i32,
            area_w as i32,
            console_h as i32,
            &mut layout,
        );

        // Draw active modals (server-driven first, then client-initiated).
        self.draw_overlays(
            &mut fb,
            world,
            assets,
            console,
            mode,
            style,
            area_w as i32,
            area_h as i32,
            &mut layout,
        );

        // Draw right-click popup context menu on top of everything.
        if let Some(popup) = &console.popup {
            self.draw_popup_menu(
                &mut fb,
                popup,
                console.cursor_px,
                total_w as i32,
                total_h as i32,
                &mut layout,
            );
        }

        // Drag-and-drop ghost item preview next to cursor.
        if let Some(item_id) = console.drag_preview_item {
            let (cx, cy) = console.cursor_px;
            let bx = (cx - 16).clamp(2, total_w as i32 - 36);
            let by = (cy - 16).clamp(2, total_h as i32 - 36);
            fb.fill_rect(bx - 2, by - 2, 36, 36, [20, 26, 38, 190]);
            fb.draw_rect_border(bx - 2, by - 2, 36, 36, [120, 175, 255, 235]);
            self.draw_slot_item(&mut fb, assets, ItemStack::simple(item_id), bx, by);
        }

        // Hover tooltip after 10 idle ticks (`CLI-09`), clamped `[1, viewport - size - 1]`.
        if let Some(tip) = &console.tooltip_text
            && !tip.is_empty()
        {
            let tw = self
                .fonts
                .as_ref()
                .map_or(tip.len() as i32 * 6, |f| f.measure(4, tip))
                + 16;
            let th = 22;
            let max_x = (total_w as i32 - tw - 2).max(2);
            let max_y = (total_h as i32 - th - 2).max(2);
            let tx = (console.cursor_px.0 + 14).clamp(2, max_x);
            let ty = (console.cursor_px.1 + 18).clamp(2, max_y);
            fb.fill_rect(tx, ty, tw, th, [24, 30, 42, 245]);
            fb.draw_rect_border(tx, ty, tw, th, [110, 150, 220, 255]);
            self.draw_ui_text(&mut fb, tx + 8, ty + 4, 4, [238, 244, 255], TextAlign::Left, tip);
        }

        // `Alt+F8` FPS overlay (`CLI-08`).
        if console.show_fps_overlay {
            let fps_str = format!("{} {:.1} FPS", console.backend_label, console.fps_value);
            let fw = self.fonts.as_ref().map_or(fps_str.len() as i32 * 7, |f| f.measure(4, &fps_str)) + 14;
            fb.fill_rect(8, 8, fw, 22, [14, 18, 26, 210]);
            fb.draw_rect_border(8, 8, fw, 22, [64, 82, 112, 230]);
            self.draw_ui_text(&mut fb, 15, 12, 4, [150, 235, 175], TextAlign::Left, &fps_str);
        }

        self.map_buf = map_fb;
        self.ui_buf = fb;
        (spec, layout)
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_field_tile(
        &mut self,
        map_fb: &mut FrameBuffer,
        world: &WorldState,
        assets: &dyn AssetProvider,
        projection: &dyn Projection,
        light_grid: &mut LightGrid,
        has_ground: &[bool],
        highest_full_ground_z: &[u8],
        grid_w: usize,
        cols: u32,
        rows: u32,
        half_x: i32,
        half_y: i32,
        center: Position,
        tile_px: u32,
        px_scale: f32,
        cam_off_x: i32,
        cam_off_y: i32,
        style: VisualStyle,
        console: &ConsoleUiState,
        anim_tick: u64,
        map_clip: Rect,
        active_missiles: &[(Position, i32, i32, usize)],
        fow_tiles: &mut Vec<(i32, i32)>,
        overlays: &mut Vec<(i32, i32, String, u8)>,
        vx: i32,
        vy: i32,
        fz: u8,
        pass_mode: u8,
    ) {
        let occ = FloorOcclusion {
            highest_full_ground_z,
            grid_w,
            fz,
        };
        let dz = center.z as i32 - fz as i32;
        let base_tile = center.offset(vx - half_x, vy - half_y);
        let pos = Position::new(
            (base_tile.x as i32 + dz).clamp(0, u16::MAX as i32) as u16,
            (base_tile.y as i32 + dz).clamp(0, u16::MAX as i32) as u16,
            fz,
        );
        let (px0, py0) = projection.project_tile(vx, vy, 0.0);
        let base_x = px0 + cam_off_x;
        let base_y = py0 + cam_off_y;
        let tile_opt = world.map.get_tile(pos);
        let is_live = world.map.is_live(pos, center);
        if pass_mode == 0 && fz == center.z && tile_opt.is_some() && !is_live {
            fow_tiles.push((base_x, base_y));
        }

        let mut grounds = Vec::new();
        let mut borders = Vec::new();
        let mut bottoms = Vec::new();
        let mut commons = Vec::new();
        let mut tops = Vec::new();

        if let Some(tile) = tile_opt {
            for th in &tile.things {
                if let TileThing::Item(it) = *th
                    && let Some(meta) = assets.thing(ThingCategory::Item, ThingId(it.id as u32))
                {
                    if meta.flags.is_ground() {
                        grounds.push((it, meta));
                    } else if meta.flags.ground_border {
                        borders.push((it, meta));
                    } else if meta.flags.on_bottom {
                        bottoms.push((it, meta));
                    } else if meta.flags.on_top {
                        tops.push((it, meta));
                    } else {
                        commons.push((it, meta));
                    }
                }
            }
        }

        let cast_shadow = style == VisualStyle::HdEnhanced;
        let mut has_lying = false;
        let mut elev = 0i32;

        if pass_mode == 0 {
            for (it, meta) in &grounds {
                if let Some(info) = meta.flags.light {
                    let ox = meta.flags.offset.map_or(0, |d| d.x as i32);
                    let oy = meta.flags.offset.map_or(0, |d| d.y as i32);
                    light_grid.add_point_light_px(
                        (vx + 1) * 32 - ox + 16,
                        (vy + 1) * 32 - oy + 16,
                        info.intensity as u8,
                        color_216_to_rgb(info.color as u8),
                        has_ground,
                    );
                }
                self.draw_item(
                    map_fb, assets, meta, *it, pos, base_x, base_y, tile_px, 0, anim_tick, false,
                    map_clip, occ, vx, vy,
                );
            }
            for (it, meta) in &borders {
                if let Some(info) = meta.flags.light {
                    let ox = meta.flags.offset.map_or(0, |d| d.x as i32);
                    let oy = meta.flags.offset.map_or(0, |d| d.y as i32);
                    light_grid.add_point_light_px(
                        (vx + 1) * 32 - ox + 16,
                        (vy + 1) * 32 - oy + 16,
                        info.intensity as u8,
                        color_216_to_rgb(info.color as u8),
                        has_ground,
                    );
                }
                self.draw_item(
                    map_fb, assets, meta, *it, pos, base_x, base_y, tile_px, 0, anim_tick, false,
                    map_clip, occ, vx, vy,
                );
            }
            for (it, meta) in &bottoms {
                if let Some(info) = meta.flags.light {
                    let ox = meta.flags.offset.map_or(0, |d| d.x as i32);
                    let oy = meta.flags.offset.map_or(0, |d| d.y as i32);
                    light_grid.add_point_light_px(
                        (vx + 1) * 32 - ox + 16,
                        (vy + 1) * 32 - oy + 16,
                        info.intensity as u8,
                        color_216_to_rgb(info.color as u8),
                        has_ground,
                    );
                }
                self.draw_item(
                    map_fb,
                    assets,
                    meta,
                    *it,
                    pos,
                    base_x,
                    base_y,
                    tile_px,
                    0,
                    anim_tick,
                    cast_shadow,
                    map_clip,
                    occ,
                    vx,
                    vy,
                );
            }
        }

        // Common items render in REVERSE stack order (`OrderPoint` `0x4b7de0`: oldest/bottom first).
        for (it, meta) in commons.iter().rev() {
            if pass_mode == 0 {
                if let Some(info) = meta.flags.light {
                    let ox = meta.flags.offset.map_or(0, |d| d.x as i32);
                    let oy = meta.flags.offset.map_or(0, |d| d.y as i32);
                    light_grid.add_point_light_px(
                        (vx + 1) * 32 - elev - ox + 16,
                        (vy + 1) * 32 - elev - oy + 16,
                        info.intensity as u8,
                        color_216_to_rgb(info.color as u8),
                        has_ground,
                    );
                }
                self.draw_item(
                    map_fb,
                    assets,
                    meta,
                    *it,
                    pos,
                    base_x,
                    base_y,
                    tile_px,
                    elev,
                    anim_tick,
                    cast_shadow,
                    map_clip,
                    occ,
                    vx,
                    vy,
                );
                if meta.flags.lying_corpse {
                    has_lying = true;
                }
            }
            if let Some(e) = meta.flags.elevation {
                elev = (elev + e as i32).min(24);
            }
        }

        // `LYING_OBJECT` (`0x1a`) NW redraw pass (`0x4c57fb`) keeps adjacent creatures/tops unoccluded.
        if pass_mode == 0 && has_lying {
            for (nvx, nvy) in [(vx - 1, vy - 1), (vx - 1, vy), (vx, vy - 1)] {
                if nvx >= -1 && nvy >= -1 {
                    self.draw_field_tile(
                        map_fb,
                        world,
                        assets,
                        projection,
                        light_grid,
                        has_ground,
                        highest_full_ground_z,
                        grid_w,
                        cols,
                        rows,
                        half_x,
                        half_y,
                        center,
                        tile_px,
                        px_scale,
                        cam_off_x,
                        cam_off_y,
                        style,
                        console,
                        anim_tick,
                        map_clip,
                        active_missiles,
                        fow_tiles,
                        overlays,
                        nvx,
                        nvy,
                        fz,
                        1,
                    );
                }
            }
        }

        let elev_px = (elev as f32 * px_scale).round() as i32;

        // 3x3 creature neighborhood collection + owner test + painter's sort (`0x4c5880..0x4c5e20`).
        let mut tile_creatures: Vec<(i32, i32, i32, i32, u32)> = Vec::new();
        for nx in (vx - 1)..=(vx + 1) {
            if nx < -1 || nx > cols as i32 + 1 {
                continue;
            }
            for ny in (vy - 1)..=(vy + 1) {
                if ny < -1 || ny > rows as i32 + 1 {
                    continue;
                }
                let nbase = center.offset(nx - half_x, ny - half_y);
                let npos = Position::new(
                    (nbase.x as i32 + dz).clamp(0, u16::MAX as i32) as u16,
                    (nbase.y as i32 + dz).clamp(0, u16::MAX as i32) as u16,
                    fz,
                );
                let n_live = world.map.is_live(npos, center);
                let Some(ntile) = world.map.get_tile(npos) else {
                    continue;
                };
                for th in &ntile.things {
                    let TileThing::Creature(cid) = *th else {
                        continue;
                    };
                    if !n_live && cid != world.player.id {
                        continue;
                    }
                    if tile_creatures.iter().any(|e| e.4 == cid) {
                        continue;
                    }
                    let Some(cr) = world.creatures.get(cid) else {
                        continue;
                    };
                    let (shift_x, shift_y) = if cr.outfit.look_type != 0 {
                        assets
                            .thing(ThingCategory::Outfit, ThingId(cr.outfit.look_type as u32))
                            .and_then(|m| m.flags.offset)
                            .map_or((0, 0), |d| (d.x as i32, d.y as i32))
                    } else if cr.outfit.look_type_ex != 0 {
                        assets
                            .thing(ThingCategory::Item, ThingId(cr.outfit.look_type_ex as u32))
                            .and_then(|m| m.flags.offset)
                            .map_or((0, 0), |d| (d.x as i32, d.y as i32))
                    } else if cid == world.player.id {
                        (8, 8)
                    } else {
                        continue;
                    };
                    let rel_x = (nx - vx) * 32 - shift_x + cr.walk_offset_x.round() as i32;
                    let rel_y = (ny - vy) * 32 - shift_y + cr.walk_offset_y.round() as i32;
                    if (-31..=0).contains(&rel_x) && (-31..=0).contains(&rel_y) {
                        tile_creatures.push((rel_y, rel_x, shift_x, shift_y, cid));
                        if tile_creatures.len() >= 10 {
                            break;
                        }
                    }
                }
            }
        }
        tile_creatures.sort_by_key(|e| (e.0, e.1));

        for (rel_y, rel_x, shift_x, shift_y, cid) in tile_creatures {
            let Some(cr) = world.creatures.get(cid) else {
                continue;
            };
            let cx = base_x + (rel_x as f32 * px_scale).round() as i32;
            let cy = base_y + (rel_y as f32 * px_scale).round() as i32;
            let sq_color = world
                .creature_squares
                .get(&cid)
                .copied()
                .or_else(|| (world.player.attack_target == Some(cid)).then_some(180));
            if let Some(c_idx) = sq_color
                && !occ.is_hidden(vx, vy)
            {
                let rgb = color_216_to_rgb(c_idx);
                map_fb.draw_rect_border(
                    cx - elev_px,
                    cy - elev_px,
                    tile_px as i32,
                    tile_px as i32,
                    [rgb[0], rgb[1], rgb[2], 255],
                );
                map_fb.draw_rect_border(
                    cx - elev_px + 1,
                    cy - elev_px + 1,
                    tile_px as i32 - 2,
                    tile_px as i32 - 2,
                    [rgb[0], rgb[1], rgb[2], 255],
                );
            }
            let draw_x = base_x + ((rel_x + shift_x) as f32 * px_scale).round() as i32;
            let draw_y = base_y + ((rel_y + shift_y) as f32 * px_scale).round() as i32;
            self.draw_creature(
                map_fb,
                assets,
                cr,
                cid == world.player.id,
                draw_x,
                draw_y,
                tile_px,
                elev,
                anim_tick,
                cast_shadow,
                map_clip,
                occ,
                vx,
                vy,
            );
            if pass_mode == 0 {
                let lx = (vx + 1) * 32 + rel_x - elev + 16;
                let ly = (vy + 1) * 32 + rel_y - elev + 16;
                if cr.light_level > 0 {
                    light_grid.add_point_light_px(
                        lx,
                        ly,
                        cr.light_level,
                        color_216_to_rgb(cr.light_color),
                        has_ground,
                    );
                }
                if cr.outfit.look_type != 0
                    && let Some(info) = assets
                        .thing(ThingCategory::Outfit, ThingId(cr.outfit.look_type as u32))
                        .and_then(|m| m.flags.light)
                {
                    light_grid.add_point_light_px(
                        lx,
                        ly,
                        info.intensity as u8,
                        color_216_to_rgb(info.color as u8),
                        has_ground,
                    );
                }
                // Guaranteed player minimum light (`0x4c6601`: radius 2 white when light_level < 2).
                if cid == world.player.id && cr.light_level < 2 {
                    light_grid.add_point_light_px(lx, ly, 2, [255, 255, 255], has_ground);
                }
                if fz == center.z {
                    if cr.skull > 0
                        && let Some(skin) = &self.skin
                    {
                        skin.draw_skull(
                            map_fb,
                            cx - elev_px + tile_px as i32 - 11,
                            cy - elev_px + tile_px as i32 - 11,
                            cr.skull,
                            false,
                        );
                    }
                    if cr.party > 0
                        && let Some(skin) = &self.skin
                    {
                        skin.draw_party_shield(
                            map_fb,
                            cx - elev_px + tile_px as i32 - 11,
                            cy - elev_px + 2,
                            cr.party,
                        );
                    }
                    if console.show_names {
                        overlays.push((
                            cx - elev_px + (tile_px as i32) / 2,
                            cy - elev_px - 10,
                            cr.name.clone(),
                            cr.health_percent,
                        ));
                    }
                }
            }
        }

        // Magic effects (`0x83`) on this tile (full dimensions, elevation, light).
        for eff in &world.effects.magic_effects {
            if eff.pos != pos {
                continue;
            }
            let Some(meta) = assets.thing(ThingCategory::Effect, ThingId(eff.effect_id as u32))
            else {
                continue;
            };
            let phases = meta.layout.animation_phases.max(1) as u32;
            let phase = ((eff.elapsed_ms * phases) / eff.duration_ms.max(1)).min(phases - 1) as u8;
            for layer in 0..meta.layout.layers {
                for h in 0..meta.layout.height {
                    for w in 0..meta.layout.width {
                        if occ.is_hidden(vx - w as i32, vy - h as i32) {
                            continue;
                        }
                        if let Some(sid) = meta.layout.sprite_at(w, h, layer, 0, 0, 0, phase)
                            && let Some(bmp) = self.get_sprite(assets, sid)
                        {
                            let dx = base_x - (w as i32) * (tile_px as i32) - elev_px;
                            let dy = base_y - (h as i32) * (tile_px as i32) - elev_px;
                            map_fb.blit_sprite_clipped(
                                bmp,
                                dx,
                                dy,
                                tile_px as i32,
                                tile_px as i32,
                                map_clip,
                            );
                        }
                    }
                }
            }
            if pass_mode == 0
                && let Some(info) = meta.flags.light
            {
                let p1 = (phase as i32) + 1;
                let r = p1
                    .min(phases as i32 - p1 + 1)
                    .min(info.intensity as i32)
                    .max(0) as u8;
                light_grid.add_point_light_px(
                    (vx + 1) * 32 - elev + 16,
                    (vy + 1) * 32 - elev + 16,
                    r,
                    color_216_to_rgb(info.color as u8),
                    has_ground,
                );
            }
        }

        // Distance missiles (`0x85`) owned by this tile (octants `0x4bb0c0`, full dims, light).
        for &(mpos, sub_x, sub_y, midx) in active_missiles {
            if mpos != pos {
                continue;
            }
            let m = &world.effects.missiles[midx];
            let Some(meta) = assets.thing(ThingCategory::Missile, ThingId(m.missile_id as u32))
            else {
                continue;
            };
            let (px, py) = missile_pattern_xy(m.from, m.to, meta.layout.pattern_x, meta.layout.pattern_y);
            let sub_x_px = (sub_x as f32 * px_scale).round() as i32;
            let sub_y_px = (sub_y as f32 * px_scale).round() as i32;
            for layer in 0..meta.layout.layers {
                for h in 0..meta.layout.height {
                    for w in 0..meta.layout.width {
                        if occ.is_hidden(vx - w as i32, vy - h as i32) {
                            continue;
                        }
                        if let Some(sid) = meta.layout.sprite_at(w, h, layer, px, py, 0, 0)
                            && let Some(bmp) = self.get_sprite(assets, sid)
                        {
                            let dx = base_x + sub_x_px - (w as i32) * (tile_px as i32) - elev_px;
                            let dy = base_y + sub_y_px - (h as i32) * (tile_px as i32) - elev_px;
                            map_fb.blit_sprite_clipped(
                                bmp,
                                dx,
                                dy,
                                tile_px as i32,
                                tile_px as i32,
                                map_clip,
                            );
                        }
                    }
                }
            }
            if pass_mode == 0
                && let Some(info) = meta.flags.light
            {
                light_grid.add_point_light_px(
                    (vx + 1) * 32 + sub_x - elev + 16,
                    (vy + 1) * 32 + sub_y - elev + 16,
                    info.intensity as u8,
                    color_216_to_rgb(info.color as u8),
                    has_ground,
                );
            }
        }

        // Deferred `TOP` (`0x03`) items always render last with no elevation.
        for (it, meta) in &tops {
            if pass_mode == 0
                && let Some(info) = meta.flags.light
            {
                let ox = meta.flags.offset.map_or(0, |d| d.x as i32);
                let oy = meta.flags.offset.map_or(0, |d| d.y as i32);
                light_grid.add_point_light_px(
                    (vx + 1) * 32 - ox + 16,
                    (vy + 1) * 32 - oy + 16,
                    info.intensity as u8,
                    color_216_to_rgb(info.color as u8),
                    has_ground,
                );
            }
            self.draw_item(
                map_fb,
                assets,
                meta,
                *it,
                pos,
                base_x,
                base_y,
                tile_px,
                0,
                anim_tick,
                cast_shadow,
                map_clip,
                occ,
                vx,
                vy,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_item(
        &mut self,
        fb: &mut FrameBuffer,
        assets: &dyn AssetProvider,
        meta: &ThingType,
        item: ItemStack,
        pos: Position,
        base_x: i32,
        base_y: i32,
        tile_px: u32,
        elev: i32,
        anim_tick: u64,
        cast_shadow: bool,
        clip: Rect,
        occ: FloorOcclusion<'_>,
        vx: i32,
        vy: i32,
    ) {
        let (px, py) = if meta.flags.stackable {
            if meta.layout.pattern_y > 1 {
                meta.layout.cumulative_pattern_xy(item.count_or_subtype)
            } else {
                (meta.cumulative_pattern(item.count_or_subtype), 0)
            }
        } else if meta.flags.fluid_container || meta.flags.fluid {
            if meta.layout.pattern_y > 1 {
                meta.layout.liquid_pattern_xy(item.count_or_subtype)
            } else {
                (meta.liquid_pattern(item.count_or_subtype), 0)
            }
        } else if meta.flags.hangable {
            let hook_south = item.count_or_subtype == 0x12;
            let hook_east = item.count_or_subtype == 0x13;
            (meta.hang_pattern(hook_south, hook_east), 0)
        } else {
            let px = if meta.layout.pattern_x > 0 {
                (pos.x % meta.layout.pattern_x as u16) as u8
            } else {
                0
            };
            let py = if meta.layout.pattern_y > 0 {
                (pos.y % meta.layout.pattern_y as u16) as u8
            } else {
                0
            };
            (px, py)
        };
        let px = px.min(meta.layout.pattern_x.saturating_sub(1));
        let py = py.min(meta.layout.pattern_y.saturating_sub(1));
        let pz = if meta.layout.pattern_z > 0 {
            pos.z % meta.layout.pattern_z
        } else {
            0
        };
        // Classic 7.72 item animation pacing (`0x4c4af0`): `(GlobalAnimTick / 5) % phases` (500 ms/frame).
        let anim = if meta.layout.animation_phases > 1 {
            ((anim_tick / 5) % meta.layout.animation_phases as u64) as u8
        } else {
            0
        };
        let px_scale = tile_px as f32 / 32.0;
        let ox = (meta.flags.offset.map_or(0, |d| d.x as i32) as f32 * px_scale).round() as i32;
        let oy = (meta.flags.offset.map_or(0, |d| d.y as i32) as f32 * px_scale).round() as i32;
        let elev_px = (elev as f32 * px_scale).round() as i32;

        // Pre-pass shadows across all quadrants so 2x2 shadows never overdraw SE quadrants.
        if cast_shadow && (meta.flags.not_walkable || meta.flags.on_bottom) {
            for h in 0..meta.layout.height {
                for w in 0..meta.layout.width {
                    if occ.is_hidden(vx - w as i32, vy - h as i32) {
                        continue;
                    }
                    if let Some(sid) = meta.layout.sprite_at(w, h, 0, px, py, pz, anim)
                        && let Some(bmp) = self.get_sprite(assets, sid)
                    {
                        let dx = base_x - (w as i32) * (tile_px as i32) - ox - elev_px;
                        let dy = base_y - (h as i32) * (tile_px as i32) - oy - elev_px;
                        fb.blit_sprite_shadow(bmp, dx + 4, dy + 4, tile_px as i32, tile_px as i32, 72);
                    }
                }
            }
        }

        for layer in 0..meta.layout.layers {
            for h in 0..meta.layout.height {
                for w in 0..meta.layout.width {
                    if occ.is_hidden(vx - w as i32, vy - h as i32) {
                        continue;
                    }
                    if let Some(sid) = meta.layout.sprite_at(w, h, layer, px, py, pz, anim)
                        && let Some(bmp) = self.get_sprite(assets, sid)
                    {
                        let dx = base_x - (w as i32) * (tile_px as i32) - ox - elev_px;
                        let dy = base_y - (h as i32) * (tile_px as i32) - oy - elev_px;
                        fb.blit_sprite_clipped(bmp, dx, dy, tile_px as i32, tile_px as i32, clip);
                    }
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_creature(
        &mut self,
        fb: &mut FrameBuffer,
        assets: &dyn AssetProvider,
        cr: &tibia_world::Creature,
        is_local_player: bool,
        base_x: i32,
        base_y: i32,
        tile_px: u32,
        elev: i32,
        anim_tick: u64,
        cast_shadow: bool,
        clip: Rect,
        occ: FloorOcclusion<'_>,
        vx: i32,
        vy: i32,
    ) {
        if cr.outfit.look_type == 0 {
            if cr.outfit.look_type_ex != 0
                && let Some(meta) =
                    assets.thing(ThingCategory::Item, ThingId(cr.outfit.look_type_ex as u32))
            {
                self.draw_item(
                    fb,
                    assets,
                    meta,
                    ItemStack::simple(cr.outfit.look_type_ex),
                    Position::default(),
                    base_x,
                    base_y,
                    tile_px,
                    elev,
                    anim_tick,
                    cast_shadow,
                    clip,
                    occ,
                    vx,
                    vy,
                );
            } else if is_local_player
                && !occ.is_hidden(vx, vy)
                && let Some(meta) = assets.thing(ThingCategory::Effect, ThingId(13))
            {
                let phases = meta.layout.animation_phases.max(1) as u64;
                let phase = (((anim_tick / 3) % 3) + 1).min(phases - 1) as u8;
                let elev_px = (elev as f32 * (tile_px as f32 / 32.0)).round() as i32;
                if let Some(sid) = meta.layout.sprite_at(0, 0, 0, 0, 0, 0, phase)
                    && let Some(bmp) = self.get_sprite(assets, sid)
                {
                    fb.blit_sprite_clipped(
                        bmp,
                        base_x - elev_px,
                        base_y - elev_px,
                        tile_px as i32,
                        tile_px as i32,
                        clip,
                    );
                }
            }
            return;
        }
        let Some(meta) = assets.thing(ThingCategory::Outfit, ThingId(cr.outfit.look_type as u32))
        else {
            return;
        };
        // Horizontal precedence on diagonals matches `0x44bc70`.
        let px = match cr.direction {
            Direction::North => 0,
            Direction::East | Direction::NorthEast | Direction::SouthEast => 1,
            Direction::South => 2,
            Direction::West | Direction::NorthWest | Direction::SouthWest => 3,
        } % meta.layout.pattern_x.max(1);
        // `ANIMATE_ALWAYS` (`0x1b`) animates continuously at `tick / 3` (`0x4c4f80`).
        let phase = if meta.flags.animate_always && meta.layout.animation_phases > 1 {
            ((anim_tick / 3) % meta.layout.animation_phases as u64) as u8
        } else {
            cr.animation_phase(meta.layout.animation_phases)
        };
        let px_scale = tile_px as f32 / 32.0;
        let ox = (meta.flags.offset.map_or(0, |d| d.x as i32) as f32 * px_scale).round() as i32;
        let oy = (meta.flags.offset.map_or(0, |d| d.y as i32) as f32 * px_scale).round() as i32;
        let elev_px = (elev as f32 * px_scale).round() as i32;

        // Pre-collect composed quadrants so shadow pass runs before any sprite pixels.
        let mut quads = Vec::new();
        for h in 0..meta.layout.height {
            for w in 0..meta.layout.width {
                if occ.is_hidden(vx - w as i32, vy - h as i32) {
                    continue;
                }
                let Some(base_id) = meta.layout.sprite_at(w, h, 0, px, 0, 0, phase) else {
                    continue;
                };
                let Some(base_bmp) = self.get_sprite(assets, base_id).cloned() else {
                    continue;
                };
                let final_bmp = if meta.layout.layers > 1
                    && let Some(mask_id) = meta.layout.sprite_at(w, h, 1, px, 0, 0, phase)
                    && let Some(mask_bmp) = self.get_sprite(assets, mask_id)
                {
                    compose_outfit_sprite(&base_bmp, mask_bmp, cr.outfit)
                } else {
                    base_bmp
                };
                let dx = base_x - (w as i32) * (tile_px as i32) - ox - elev_px;
                let dy = base_y - (h as i32) * (tile_px as i32) - oy - elev_px;
                quads.push((dx, dy, final_bmp));
            }
        }
        if cast_shadow {
            for (dx, dy, bmp) in &quads {
                fb.blit_sprite_shadow(bmp, dx + 5, dy + 4, tile_px as i32, tile_px as i32, 92);
            }
        }
        for (dx, dy, bmp) in &quads {
            fb.blit_sprite_clipped(bmp, *dx, *dy, tile_px as i32, tile_px as i32, clip);
        }
    }

    fn draw_outfit_thumbnail(
        &mut self,
        fb: &mut FrameBuffer,
        assets: &dyn AssetProvider,
        cr: &tibia_world::Creature,
        x: i32,
        y: i32,
        size: i32,
    ) {
        let Some(meta) = assets.thing(ThingCategory::Outfit, ThingId(cr.outfit.look_type as u32))
        else {
            return;
        };
        let px = 2 % meta.layout.pattern_x.max(1);
        let Some(base_id) = meta.layout.sprite_at(0, 0, 0, px, 0, 0, 0) else {
            return;
        };
        let Some(base_bmp) = self.get_sprite(assets, base_id).cloned() else {
            return;
        };
        let final_bmp = if meta.layout.layers > 1
            && let Some(mask_id) = meta.layout.sprite_at(0, 0, 1, px, 0, 0, 0)
            && let Some(mask_bmp) = self.get_sprite(assets, mask_id)
        {
            compose_outfit_sprite(&base_bmp, mask_bmp, cr.outfit)
        } else {
            base_bmp
        };
        fb.blit_sprite_scaled(&final_bmp, x, y, size, size);
    }

    fn draw_modern_btn(
        &self,
        fb: &mut FrameBuffer,
        r: Rect,
        label: &str,
        active: bool,
        cursor: (i32, i32),
    ) -> Rect {
        let hovered = r.contains(cursor.0, cursor.1);
        let bg = if active {
            [44, 88, 148, 255]
        } else if hovered {
            [52, 64, 86, 255]
        } else {
            [34, 42, 56, 255]
        };
        let border = if active {
            [110, 168, 245, 255]
        } else if hovered {
            [92, 114, 148, 255]
        } else {
            [56, 68, 88, 255]
        };
        let text_col = if active || hovered {
            [244, 248, 255]
        } else {
            [212, 220, 234]
        };
        fb.fill_rect(r.x, r.y, r.w, r.h, bg);
        fb.draw_rect_border(r.x, r.y, r.w, r.h, border);
        self.draw_ui_text(
            fb,
            r.x + r.w / 2,
            r.y + (r.h - 12) / 2,
            4,
            text_col,
            TextAlign::Center,
            label,
        );
        r
    }

    fn draw_sidebar_sep(&self, fb: &mut FrameBuffer, x: i32, y: i32, w: i32) {
        fb.fill_rect(x, y, w, 1, [44, 54, 72, 255]);
    }

    /// Modern Enhanced sidebar (`248px` wide) with high-contrast dark theme & readable HUD.
    #[allow(clippy::too_many_arguments)]
    fn draw_sidebar(
        &mut self,
        fb: &mut FrameBuffer,
        world: &WorldState,
        assets: &dyn AssetProvider,
        console: &ConsoleUiState,
        x0: i32,
        y0: i32,
        height: i32,
        layout: &mut UiLayout,
    ) {
        let sw = SIDEBAR_WIDTH as i32;
        let cur = console.cursor_px;
        fb.fill_rect(x0, y0, sw, height, [19, 23, 31, 255]);
        fb.fill_rect(x0, y0, 1, height, [52, 64, 84, 255]);

        let center = world.player.position;
        let mm_z = (center.z as i32 + console.minimap_floor_off as i32).clamp(0, 15) as u8;
        let mm_center = Position::new(
            (center.x as i32 + console.minimap_off_x).clamp(0, u16::MAX as i32) as u16,
            (center.y as i32 + console.minimap_off_y).clamp(0, u16::MAX as i32) as u16,
            mm_z,
        );
        let mut cy = y0 + 8;

        // 1. Automap panel (`144x144` map + large controls on right).
        let mm_s = 144i32;
        let mm_border = Rect { x: x0 + 10, y: cy, w: mm_s + 2, h: mm_s + 2 };
        fb.fill_rect(mm_border.x, mm_border.y, mm_border.w, mm_border.h, [10, 12, 17, 255]);
        fb.draw_rect_border(mm_border.x, mm_border.y, mm_border.w, mm_border.h, [56, 68, 88, 255]);
        let mm_x = mm_border.x + 1;
        let mm_y = mm_border.y + 1;
        let cell = console.minimap_zoom.clamp(1, 4);
        layout.minimap_rect = Some(Rect { x: mm_x, y: mm_y, w: mm_s, h: mm_s });
        layout.minimap_cell = cell;
        layout.minimap_center = mm_center;

        let half = mm_s / (2 * cell);
        for dy in -half..=half {
            for dx in -half..=half {
                let p = Position::new(
                    (mm_center.x as i32 + dx).clamp(0, u16::MAX as i32) as u16,
                    (mm_center.y as i32 + dy).clamp(0, u16::MAX as i32) as u16,
                    mm_center.z,
                );
                if let Some(tile) = world.map.get_tile(p) {
                    let mut rgb = [20, 20, 20];
                    for it in tile.static_items() {
                        if let Some(c) = assets
                            .thing(ThingCategory::Item, ThingId(it.id as u32))
                            .and_then(|m| m.flags.minimap_color)
                        {
                            rgb = color_216_to_rgb(c as u8);
                        }
                    }
                    let dim = if world.map.is_live(p, center) { 1.0 } else { 0.55 };
                    fb.fill_rect(
                        mm_x + mm_s / 2 + dx * cell,
                        mm_y + mm_s / 2 + dy * cell,
                        cell,
                        cell,
                        [
                            (rgb[0] as f32 * dim) as u8,
                            (rgb[1] as f32 * dim) as u8,
                            (rgb[2] as f32 * dim) as u8,
                            255,
                        ],
                    );
                } else if let Some(c_idx) = world.automap.color_at(p) {
                    let rgb = color_216_to_rgb(c_idx);
                    fb.fill_rect(
                        mm_x + mm_s / 2 + dx * cell,
                        mm_y + mm_s / 2 + dy * cell,
                        cell,
                        cell,
                        [
                            (rgb[0] as f32 * 0.65) as u8,
                            (rgb[1] as f32 * 0.65) as u8,
                            (rgb[2] as f32 * 0.65) as u8,
                            255,
                        ],
                    );
                }
            }
        }
        if let Some(skin) = &self.skin {
            for mark in &world.automap.marks {
                if mark.pos.z != mm_center.z {
                    continue;
                }
                let mx = (mark.pos.x as i32 - mm_center.x as i32) * cell + mm_x + mm_s / 2 - 5;
                let my = (mark.pos.y as i32 - mm_center.y as i32) * cell + mm_y + mm_s / 2 - 5;
                if mx >= mm_x && mx + 11 <= mm_x + mm_s && my >= mm_y && my + 11 <= mm_y + mm_s {
                    skin.draw_minimap_mark(fb, mx, my, mark.icon);
                }
            }
        }
        let rel_px = (center.x as i32 - mm_center.x as i32) * cell + mm_x + mm_s / 2;
        let rel_py = (center.y as i32 - mm_center.y as i32) * cell + mm_y + mm_s / 2;
        if center.z == mm_center.z && rel_px >= mm_x && rel_px < mm_x + mm_s && rel_py >= mm_y && rel_py < mm_y + mm_s {
            fb.fill_rect(rel_px - 3, rel_py, 7, 1, [255, 255, 255, 255]);
            fb.fill_rect(rel_px, rel_py - 3, 1, 7, [255, 255, 255, 255]);
        }

        let ctrl_x = mm_border.x + mm_border.w + 10;
        let compass_r = Rect { x: ctrl_x + 12, y: cy + 2, w: 43, h: 43 };
        if let Some(skin) = &self.skin {
            skin.draw_skin(fb, compass_r.x, compass_r.y, 43, 43, 65);
        }
        layout.compass_rect = Some(compass_r);
        let z_out = self.draw_modern_btn(fb, Rect { x: ctrl_x, y: cy + 52, w: 32, h: 24 }, "-", false, cur);
        let z_in = self.draw_modern_btn(fb, Rect { x: ctrl_x + 36, y: cy + 52, w: 32, h: 24 }, "+", false, cur);
        let f_up = self.draw_modern_btn(fb, Rect { x: ctrl_x, y: cy + 80, w: 32, h: 24 }, "Up", false, cur);
        let f_dn = self.draw_modern_btn(fb, Rect { x: ctrl_x + 36, y: cy + 80, w: 32, h: 24 }, "Dn", false, cur);
        layout.minimap_zoom_out = Some(z_out);
        layout.minimap_zoom_in = Some(z_in);
        layout.minimap_floor_up = Some(f_up);
        layout.minimap_floor_down = Some(f_dn);
        layout.minimap_centre = Some(self.draw_modern_btn(
            fb,
            Rect { x: ctrl_x, y: cy + 110, w: 68, h: 24 },
            "Centre",
            false,
            cur,
        ));
        self.draw_ui_text(
            fb,
            ctrl_x + 34,
            cy + 136,
            4,
            [150, 165, 190],
            TextAlign::Center,
            &format!("Floor {}", mm_center.z),
        );
        cy += mm_s + 12;
        self.draw_sidebar_sep(fb, x0 + 10, cy, sw - 20);
        cy += 8;

        // 2. Modern Vitals (large readable HP & Mana bars + Lv/Cap/Soul strip).
        let st = &world.player.stats;
        let bar_x = x0 + 10;
        let bar_w = sw - 20;
        let hp_fill = if st.hp_max > 0 {
            ((st.hp as u32 * (bar_w - 2) as u32) / st.hp_max as u32).min((bar_w - 2) as u32) as i32
        } else {
            0
        };
        let mp_fill = if st.mana_max > 0 {
            ((st.mana as u32 * (bar_w - 2) as u32) / st.mana_max as u32).min((bar_w - 2) as u32) as i32
        } else {
            0
        };
        // HP Bar
        fb.fill_rect(bar_x, cy, bar_w, 20, [42, 18, 22, 255]);
        if hp_fill > 0 {
            fb.fill_rect(bar_x + 1, cy + 1, hp_fill, 18, [196, 48, 54, 255]);
            fb.fill_rect(bar_x + 1, cy + 1, hp_fill, 7, [222, 72, 76, 255]);
        }
        fb.draw_rect_border(bar_x, cy, bar_w, 20, [96, 42, 48, 255]);
        self.draw_ui_text(
            fb,
            bar_x + bar_w / 2,
            cy + 3,
            2,
            [255, 245, 245],
            TextAlign::Center,
            &format!("HP {} / {}", st.hp, st.hp_max),
        );
        cy += 24;
        // Mana Bar
        fb.fill_rect(bar_x, cy, bar_w, 20, [18, 26, 48, 255]);
        if mp_fill > 0 {
            fb.fill_rect(bar_x + 1, cy + 1, mp_fill, 18, [46, 104, 206, 255]);
            fb.fill_rect(bar_x + 1, cy + 1, mp_fill, 7, [72, 132, 232, 255]);
        }
        fb.draw_rect_border(bar_x, cy, bar_w, 20, [48, 76, 128, 255]);
        self.draw_ui_text(
            fb,
            bar_x + bar_w / 2,
            cy + 3,
            2,
            [240, 248, 255],
            TextAlign::Center,
            &format!("MP {} / {}", st.mana, st.mana_max),
        );
        cy += 25;
        // Compact stats strip: Level, Cap, Soul + status icons
        fb.fill_rect(bar_x, cy, bar_w, 20, [26, 32, 44, 255]);
        fb.draw_rect_border(bar_x, cy, bar_w, 20, [48, 58, 76, 255]);
        self.draw_ui_text(
            fb,
            bar_x + 8,
            cy + 4,
            4,
            [218, 226, 240],
            TextAlign::Left,
            &format!("Lv {}", st.level),
        );
        self.draw_ui_text(
            fb,
            bar_x + bar_w / 2,
            cy + 4,
            4,
            [185, 200, 224],
            TextAlign::Center,
            &format!("Cap {}", st.capacity),
        );
        self.draw_ui_text(
            fb,
            bar_x + bar_w - 8,
            cy + 4,
            4,
            [185, 200, 224],
            TextAlign::Right,
            &format!("Soul {}", st.soul),
        );
        cy += 26;
        self.draw_sidebar_sep(fb, x0 + 10, cy, sw - 20);
        cy += 8;

        // 3. Equipment grid (`118x154`) + Combat controls (`100px`) side by side.
        let eq_x = x0 + 10;
        let eq_y = cy;
        let slot_defs: [(u8, i32, i32, usize); 10] = [
            (1, 40, 0, 88),    // Helmet
            (2, 0, 14, 89),    // Necklace
            (3, 80, 14, 90),   // Backpack
            (4, 40, 38, 91),   // Armor
            (5, 0, 52, 92),    // Right hand
            (6, 80, 52, 93),   // Left hand
            (7, 40, 76, 94),   // Legs
            (8, 40, 114, 95),  // Boots
            (9, 0, 90, 96),    // Ring
            (10, 80, 90, 97),  // Ammo
        ];
        for (slot, ox, oy, empty_skin) in slot_defs {
            let rect = Rect { x: eq_x + ox, y: eq_y + oy, w: 36, h: 36 };
            layout.equip_slots.push((slot, rect));
            let hov = rect.contains(cur.0, cur.1);
            fb.fill_rect(rect.x, rect.y, rect.w, rect.h, [14, 18, 25, 255]);
            fb.draw_rect_border(
                rect.x,
                rect.y,
                rect.w,
                rect.h,
                if hov { [104, 154, 228, 255] } else { [52, 62, 82, 255] },
            );
            if let Some(it) = world.player.inventory_slot(slot) {
                self.draw_slot_item(fb, assets, it, rect.x + 2, rect.y + 2);
            } else if let Some(skin) = &self.skin {
                skin.draw_skin(fb, rect.x + 2, rect.y + 2, 32, 32, empty_skin);
            }
        }
        // Condition icons under equipment
        if let Some(skin) = &self.skin {
            let mut icon_x = eq_x + 2;
            for bit in 0..8u8 {
                if (world.player.icons & (1 << bit)) != 0 {
                    skin.draw_condition_icon(fb, icon_x, eq_y + 134, bit);
                    icon_x += 13;
                }
            }
        }

        let fx = eq_x + 126;
        let fy = eq_y;
        let fm_labels = [(1u8, "Atk"), (2, "Bal"), (3, "Def")];
        for (i, (fm, lbl)) in fm_labels.into_iter().enumerate() {
            let r = self.draw_modern_btn(
                fb,
                Rect { x: fx, y: fy + (i as i32) * 24, w: 48, h: 21 },
                lbl,
                world.player.fight_mode == fm,
                cur,
            );
            layout.fight_mode_btns.push((fm, r));
        }
        layout.stand_btn = Some(self.draw_modern_btn(
            fb,
            Rect { x: fx + 52, y: fy, w: 50, h: 21 },
            "Stand",
            world.player.chase_mode == 0,
            cur,
        ));
        layout.chase_btn = Some(self.draw_modern_btn(
            fb,
            Rect { x: fx + 52, y: fy + 24, w: 50, h: 21 },
            "Chase",
            world.player.chase_mode == 1,
            cur,
        ));
        layout.safe_btn = Some(self.draw_modern_btn(
            fb,
            Rect { x: fx + 52, y: fy + 48, w: 50, h: 21 },
            "Safe",
            world.player.safe_mode == 1,
            cur,
        ));
        layout.stop_btn = Some(self.draw_modern_btn(
            fb,
            Rect { x: fx, y: fy + 76, w: 102, h: 22 },
            "Stop",
            false,
            cur,
        ));
        layout.options_btn = Some(self.draw_modern_btn(
            fb,
            Rect { x: fx, y: fy + 102, w: 102, h: 22 },
            "Options",
            console.show_options_modal,
            cur,
        ));
        layout.help_btn = Some(self.draw_modern_btn(
            fb,
            Rect { x: fx, y: fy + 128, w: 102, h: 22 },
            "Help",
            console.show_help_modal,
            cur,
        ));

        cy += 158;
        self.draw_sidebar_sep(fb, x0 + 10, cy, sw - 20);
        cy += 8;

        // 4. Panel toggles strip (`Skills`, `Battle`, `VIP`, `Logout`).
        let bw = 54;
        layout.skills_btn = Some(self.draw_modern_btn(fb, Rect { x: x0 + 10, y: cy, w: bw, h: 24 }, "Skills", console.show_skills, cur));
        layout.battle_btn = Some(self.draw_modern_btn(fb, Rect { x: x0 + 68, y: cy, w: bw, h: 24 }, "Battle", console.show_battle, cur));
        layout.vip_btn = Some(self.draw_modern_btn(fb, Rect { x: x0 + 126, y: cy, w: bw, h: 24 }, "VIP", console.show_vip, cur));
        layout.logout_btn = Some(self.draw_modern_btn(fb, Rect { x: x0 + 184, y: cy, w: bw, h: 24 }, "Logout", false, cur));
        cy += 32;
        self.draw_sidebar_sep(fb, x0 + 10, cy, sw - 20);
        cy += 8;

        // 5. Docked mini-windows (`Containers`, `Trade`, `Skills`, `Battle`, `VIP`).
        let win_x = x0 + 10;
        let win_w = sw - 20;

        for (&cid, cont) in world.player.containers.iter().take(2) {
            let cols_per_row = 5usize;
            let rows_cnt = cont.items.len().div_ceil(cols_per_row).clamp(1, 2);
            let win_h = 24 + (rows_cnt as i32) * 40 + 8;
            if cy + win_h > y0 + height - 4 {
                break;
            }
            fb.fill_rect(win_x, cy, win_w, win_h, [25, 31, 42, 255]);
            fb.fill_rect(win_x, cy, win_w, 22, [34, 42, 58, 255]);
            fb.draw_rect_border(win_x, cy, win_w, win_h, [56, 68, 88, 255]);
            let close_r = self.draw_modern_btn(fb, Rect { x: win_x + win_w - 20, y: cy + 3, w: 16, h: 16 }, "x", false, cur);
            layout.container_close_btns.push((cid, close_r));
            if cont.has_parent {
                let up_r = self.draw_modern_btn(fb, Rect { x: win_x + win_w - 39, y: cy + 3, w: 16, h: 16 }, "^", false, cur);
                layout.container_up_btns.push((cid, up_r));
            }
            self.draw_ui_text(fb, win_x + 8, cy + 4, 4, [230, 236, 248], TextAlign::Left, &cont.name);

            let inner_x = win_x + 8;
            let inner_y = cy + 26;
            for slot in 0..(rows_cnt * cols_per_row) {
                let col = (slot % cols_per_row) as i32;
                let row = (slot / cols_per_row) as i32;
                let sr = Rect { x: inner_x + col * 42, y: inner_y + row * 40, w: 36, h: 36 };
                let hov = sr.contains(cur.0, cur.1);
                fb.fill_rect(sr.x, sr.y, sr.w, sr.h, [14, 18, 25, 255]);
                fb.draw_rect_border(sr.x, sr.y, sr.w, sr.h, if hov { [104, 154, 228, 255] } else { [50, 60, 78, 255] });
                if let Some(it) = cont.items.get(slot) {
                    layout.container_slots.push((cid, slot as u8, it.id, sr));
                    self.draw_slot_item(fb, assets, *it, sr.x + 2, sr.y + 2);
                }
            }
            cy += win_h + 6;
        }

        // Docked Trade window (`0x7D`/`0x7E`).
        if let Some(trade) = &world.trade
            && cy + 106 <= y0 + height - 4
        {
            let win_h = 108;
            fb.fill_rect(win_x, cy, win_w, win_h, [25, 31, 42, 255]);
            fb.fill_rect(win_x, cy, win_w, 22, [34, 42, 58, 255]);
            fb.draw_rect_border(win_x, cy, win_w, win_h, [56, 68, 88, 255]);
            self.draw_ui_text(fb, win_x + 8, cy + 4, 4, [242, 220, 145], TextAlign::Left, "Trade");
            let col_w = (win_w - 16) / 2;
            let own_lbl: String = trade.own_name.chars().take(14).collect();
            let cnt_lbl: String = trade.counter_name.chars().take(14).collect();
            self.draw_ui_text(fb, win_x + 8, cy + 25, 4, [210, 218, 232], TextAlign::Left, &own_lbl);
            self.draw_ui_text(fb, win_x + 10 + col_w, cy + 25, 4, [210, 218, 232], TextAlign::Left, &cnt_lbl);
            for slot in 0..2usize {
                let r1 = Rect { x: win_x + 8 + (slot as i32) * 40, y: cy + 40, w: 36, h: 36 };
                let r2 = Rect { x: win_x + 10 + col_w + (slot as i32) * 40, y: cy + 40, w: 36, h: 36 };
                fb.fill_rect(r1.x, r1.y, r1.w, r1.h, [14, 18, 25, 255]);
                fb.draw_rect_border(r1.x, r1.y, r1.w, r1.h, [50, 60, 78, 255]);
                fb.fill_rect(r2.x, r2.y, r2.w, r2.h, [14, 18, 25, 255]);
                fb.draw_rect_border(r2.x, r2.y, r2.w, r2.h, [50, 60, 78, 255]);
                if let Some(it) = trade.own_items.get(slot) {
                    self.draw_slot_item(fb, assets, *it, r1.x + 2, r1.y + 2);
                }
                if let Some(it) = trade.counter_items.get(slot) {
                    self.draw_slot_item(fb, assets, *it, r2.x + 2, r2.y + 2);
                }
            }
            layout.overlays.trade_accept_btn = Some(self.draw_modern_btn(fb, Rect { x: win_x + 24, y: cy + 80, w: 80, h: 22 }, "Accept", false, cur));
            layout.overlays.trade_reject_btn = Some(self.draw_modern_btn(fb, Rect { x: win_x + 124, y: cy + 80, w: 80, h: 22 }, "Reject", false, cur));
            cy += win_h + 6;
        }

        if console.show_skills && cy + 48 < y0 + height {
            let rem_h = (y0 + height - cy - 8).min(196);
            layout.skills_rect = Some(Rect { x: win_x, y: cy, w: win_w, h: rem_h });
            fb.fill_rect(win_x, cy, win_w, rem_h, [25, 31, 42, 255]);
            fb.fill_rect(win_x, cy, win_w, 22, [34, 42, 58, 255]);
            fb.draw_rect_border(win_x, cy, win_w, rem_h, [56, 68, 88, 255]);
            layout.skills_close_btn = Some(self.draw_modern_btn(fb, Rect { x: win_x + win_w - 20, y: cy + 3, w: 16, h: 16 }, "x", false, cur));
            self.draw_ui_text(fb, win_x + 8, cy + 4, 4, [230, 236, 248], TextAlign::Left, "Skills");
            let mut sy = cy + 26;
            let skill_rows = [
                ("Experience", st.experience.to_string(), None),
                ("Level", st.level.to_string(), Some(st.level_percent)),
                ("Hit Points", st.hp.to_string(), None),
                ("Mana", st.mana.to_string(), None),
                ("Soul Points", st.soul.to_string(), None),
                ("Capacity", st.capacity.to_string(), None),
                ("Magic Level", st.magic_level.to_string(), Some(st.magic_level_percent)),
                ("Fist", world.player.skills[0].level.to_string(), Some(world.player.skills[0].percent)),
                ("Club", world.player.skills[1].level.to_string(), Some(world.player.skills[1].percent)),
                ("Sword", world.player.skills[2].level.to_string(), Some(world.player.skills[2].percent)),
                ("Axe", world.player.skills[3].level.to_string(), Some(world.player.skills[3].percent)),
                ("Distance", world.player.skills[4].level.to_string(), Some(world.player.skills[4].percent)),
                ("Shielding", world.player.skills[5].level.to_string(), Some(world.player.skills[5].percent)),
                ("Fishing", world.player.skills[6].level.to_string(), Some(world.player.skills[6].percent)),
            ];
            let skip = console.skills_scroll.min(skill_rows.len().saturating_sub(4));
            for (label, val, pct) in &skill_rows[skip..] {
                if sy + 18 > cy + rem_h - 4 {
                    break;
                }
                self.draw_ui_text(fb, win_x + 10, sy, 4, [205, 214, 230], TextAlign::Left, label);
                self.draw_ui_text(fb, win_x + win_w - 10, sy, 4, [238, 242, 250], TextAlign::Right, val);
                sy += 14;
                if let Some(p) = pct {
                    fb.fill_rect(win_x + 10, sy, win_w - 20, 4, [14, 18, 25, 255]);
                    let fw = ((win_w - 22) * (*p).min(100) as i32) / 100;
                    fb.fill_rect(win_x + 11, sy + 1, fw, 2, [68, 198, 108, 255]);
                    sy += 7;
                } else {
                    sy += 3;
                }
            }
            cy += rem_h + 6;
        }

        if console.show_battle && cy + 48 < y0 + height {
            let mut list: Vec<_> = world
                .creatures
                .iter()
                .filter(|cr| {
                    cr.health_percent > 0
                        && cr.pos.z == center.z
                        && world.map.is_live(cr.pos, center)
                        && world.map.get_tile(cr.pos).is_some_and(|t| {
                            t.things
                                .iter()
                                .any(|th| matches!(th, TileThing::Creature(id) if *id == cr.id))
                        })
                })
                .collect();
            list.sort_by_key(|c| c.id);
            let rem_h = (y0 + height - cy - 8).min(if console.show_vip { 130 } else { 240 }).max(48);
            layout.battle_rect = Some(Rect { x: win_x, y: cy, w: win_w, h: rem_h });
            fb.fill_rect(win_x, cy, win_w, rem_h, [25, 31, 42, 255]);
            fb.fill_rect(win_x, cy, win_w, 22, [34, 42, 58, 255]);
            fb.draw_rect_border(win_x, cy, win_w, rem_h, [56, 68, 88, 255]);
            layout.battle_close_btn = Some(self.draw_modern_btn(fb, Rect { x: win_x + win_w - 20, y: cy + 3, w: 16, h: 16 }, "x", false, cur));
            self.draw_ui_text(fb, win_x + 8, cy + 4, 4, [230, 236, 248], TextAlign::Left, "Battle");

            let mut by = cy + 26;
            let skip = console.battle_scroll.min(list.len().saturating_sub(1));
            for cr in list.into_iter().skip(skip) {
                if by + 26 > cy + rem_h - 4 {
                    break;
                }
                let entry_r = Rect { x: win_x + 6, y: by, w: win_w - 12, h: 24 };
                let is_target = world.player.attack_target == Some(cr.id);
                let hov = entry_r.contains(cur.0, cur.1);
                if is_target {
                    fb.fill_rect(entry_r.x, entry_r.y, entry_r.w, entry_r.h, [74, 26, 30, 255]);
                    fb.draw_rect_border(entry_r.x, entry_r.y, entry_r.w, entry_r.h, [226, 66, 72, 255]);
                } else if hov {
                    fb.fill_rect(entry_r.x, entry_r.y, entry_r.w, entry_r.h, [38, 48, 66, 255]);
                }
                self.draw_outfit_thumbnail(fb, assets, cr, entry_r.x + 2, entry_r.y + 2, 20);
                let col = health_bar_rgb(cr.health_percent);
                self.draw_ui_text(
                    fb,
                    entry_r.x + 26,
                    entry_r.y + 1,
                    4,
                    if is_target { [255, 245, 245] } else { [224, 230, 242] },
                    TextAlign::Left,
                    &cr.name,
                );
                let mut badge_x = entry_r.x + entry_r.w - 12;
                if cr.skull > 0
                    && let Some(skin) = &self.skin
                {
                    skin.draw_skull(fb, badge_x, entry_r.y + 2, cr.skull, true);
                    badge_x -= 12;
                }
                if cr.party > 0
                    && let Some(skin) = &self.skin
                {
                    skin.draw_party_shield(fb, badge_x, entry_r.y + 1, cr.party);
                }
                let bw = (entry_r.w - 32).max(50);
                fb.fill_rect(entry_r.x + 26, entry_r.y + 16, bw, 5, [12, 14, 20, 255]);
                let fill = ((bw - 2) * cr.health_percent.min(100) as i32) / 100;
                fb.fill_rect(entry_r.x + 27, entry_r.y + 17, fill, 3, [col[0], col[1], col[2], 255]);
                layout.battle_entries.push((cr.id, entry_r));
                by += 27;
            }
            cy += rem_h + 6;
        }

        if console.show_vip && cy + 52 < y0 + height {
            let rem_h = (y0 + height - cy - 8).max(60);
            fb.fill_rect(win_x, cy, win_w, rem_h, [25, 31, 42, 255]);
            fb.fill_rect(win_x, cy, win_w, 22, [34, 42, 58, 255]);
            fb.draw_rect_border(win_x, cy, win_w, rem_h, [56, 68, 88, 255]);
            layout.vip_close_btn = Some(self.draw_modern_btn(fb, Rect { x: win_x + win_w - 20, y: cy + 3, w: 16, h: 16 }, "x", false, cur));
            self.draw_ui_text(fb, win_x + 8, cy + 4, 4, [230, 236, 248], TextAlign::Left, "VIP");
            let mut vy = cy + 26;
            let mut vip_list: Vec<_> = world.player.vips.values().collect();
            vip_list.sort_by(|a, b| b.online.cmp(&a.online).then_with(|| a.name.cmp(&b.name)));
            for v in vip_list {
                if vy + 18 > cy + rem_h - 28 {
                    break;
                }
                let vr = Rect { x: win_x + 6, y: vy, w: win_w - 12, h: 16 };
                if vr.contains(cur.0, cur.1) {
                    fb.fill_rect(vr.x, vr.y, vr.w, vr.h, [38, 48, 66, 255]);
                }
                let color = if v.online { [108, 242, 134] } else { [242, 112, 112] };
                self.draw_ui_text(fb, vr.x + 4, vr.y + 1, 4, color, TextAlign::Left, &v.name);
                layout.overlays.vip_entries.push((v.id, v.name.clone(), vr));
                vy += 17;
            }
            layout.overlays.vip_add_btn = Some(self.draw_modern_btn(
                fb,
                Rect { x: win_x + 8, y: cy + rem_h - 26, w: 58, h: 20 },
                "Add VIP",
                false,
                cur,
            ));
        }
    }

    /// Modern resizable bottom console spanning `0 .. area_w`.
    #[allow(clippy::too_many_arguments)]
    fn draw_console(
        &self,
        fb: &mut FrameBuffer,
        world: &WorldState,
        console: &ConsoleUiState,
        x0: i32,
        y0: i32,
        width: i32,
        height: i32,
        layout: &mut UiLayout,
    ) {
        let cur = console.cursor_px;
        layout.console_rect = Some(Rect { x: x0, y: y0, w: width, h: height });
        fb.fill_rect(x0, y0, width, height, [19, 23, 31, 255]);

        // Top resize drag handle (`5px` tall).
        let handle_r = Rect { x: x0, y: y0, w: width, h: 5 };
        layout.console_resize_handle = Some(handle_r);
        let handle_col = if handle_r.contains(cur.0, cur.1) {
            [92, 146, 224, 255]
        } else {
            [48, 58, 76, 255]
        };
        fb.fill_rect(handle_r.x, handle_r.y, handle_r.w, 2, handle_col);

        let active_tab = if console.server_log_tab && matches!(console.active_tab, ConsoleTab::Default) {
            ConsoleTab::ServerLog
        } else {
            console.active_tab.clone()
        };

        let tab_y = y0 + 5;
        let tab_h = 24;
        let def_r = Rect { x: x0 + 8, y: tab_y, w: 100, h: tab_h };
        let srv_r = Rect { x: x0 + 112, y: tab_y, w: 108, h: tab_h };
        layout.tab_default = Some(def_r);
        layout.tab_server_log = Some(srv_r);
        layout.overlays.console_tabs.push((ConsoleTab::Default, def_r));
        layout.overlays.console_tabs.push((ConsoleTab::ServerLog, srv_r));

        let right = x0 + width - 8;
        let open_ch_r = self.draw_modern_btn(fb, Rect { x: right - 108, y: tab_y + 2, w: 24, h: 20 }, "+", false, cur);
        let close_ch_r = self.draw_modern_btn(fb, Rect { x: right - 81, y: tab_y + 2, w: 24, h: 20 }, "x", false, cur);
        let ignore_r = self.draw_modern_btn(fb, Rect { x: right - 54, y: tab_y + 2, w: 24, h: 20 }, "Ig", false, cur);
        let srv_msg_r = self.draw_modern_btn(fb, Rect { x: right - 27, y: tab_y + 2, w: 24, h: 20 }, "Sv", false, cur);
        layout.overlays.open_channels_btn = Some(open_ch_r);
        layout.overlays.close_channel_btn = Some(close_ch_r);
        layout.overlays.ignore_btn = Some(ignore_r);
        layout.overlays.server_msgs_btn = Some(srv_msg_r);

        self.draw_modern_btn(fb, def_r, "Default", active_tab == ConsoleTab::Default, cur);
        self.draw_modern_btn(fb, srv_r, "Server Log", active_tab == ConsoleTab::ServerLog, cur);

        let mut tab_x = x0 + 224;
        let max_tab_x = right - 114;
        for ch in &world.player.channels {
            if tab_x + 104 > max_tab_x {
                break;
            }
            let tab_kind = if let Some(id) = ch.id {
                ConsoleTab::Channel(id)
            } else {
                ConsoleTab::Private(ch.private_target.clone().unwrap_or_else(|| ch.name.clone()))
            };
            let tr = Rect { x: tab_x, y: tab_y, w: 100, h: tab_h };
            let is_active = active_tab == tab_kind;
            self.draw_modern_btn(fb, tr, &ch.name.chars().take(12).collect::<String>(), is_active, cur);
            if ch.unread && !is_active {
                fb.fill_rect(tr.x + tr.w - 8, tr.y + 4, 4, 4, [255, 190, 70, 255]);
            }
            layout.overlays.console_tabs.push((tab_kind, tr));
            tab_x += 104;
        }

        let text_bg_x = x0 + 8;
        let text_bg_y = tab_y + tab_h + 4;
        let text_bg_w = width - 16;
        let text_bg_h = (height - (tab_h + 43)).max(24);
        fb.fill_rect(text_bg_x, text_bg_y, text_bg_w, text_bg_h, [13, 16, 23, 255]);
        fb.draw_rect_border(text_bg_x, text_bg_y, text_bg_w, text_bg_h, [48, 58, 76, 255]);

        let filtered: Vec<&tibia_world::ChatEntry> = match &active_tab {
            ConsoleTab::Default => world.player.chat_log.iter().collect(),
            ConsoleTab::ServerLog => world.player.chat_log.iter().filter(|e| e.is_server_log).collect(),
            ConsoleTab::Channel(cid) => world
                .player
                .channels
                .iter()
                .find(|c| c.id == Some(*cid))
                .map(|c| c.messages.iter().collect())
                .unwrap_or_default(),
            ConsoleTab::Private(name) => world
                .player
                .channels
                .iter()
                .find(|c| c.private_target.as_deref().is_some_and(|t| t.eq_ignore_ascii_case(name)))
                .map(|c| c.messages.iter().collect())
                .unwrap_or_default(),
        };
        let line_h = self.fonts.as_ref().map_or(15, |f| f.line_height(4) + 1);
        let max_w = text_bg_w - 18;
        let mut wrapped_entries: Vec<(String, [u8; 3])> = Vec::new();
        for entry in filtered {
            if let Some(s) = &entry.sender
                && console
                    .config_snapshot
                    .ignored_players
                    .iter()
                    .any(|ig| ig.eq_ignore_ascii_case(s))
            {
                continue;
            }
            let line = match &entry.sender {
                Some(s) => format!("{s}: {}", entry.text),
                None => entry.text.clone(),
            };
            let color = if entry.is_server_log { [224, 232, 246] } else { [252, 236, 118] };
            if let Some(fonts) = &self.fonts {
                for wl in fonts.wrap_lines(4, &line, max_w) {
                    wrapped_entries.push((wl, color));
                }
            } else {
                wrapped_entries.push((line, color));
            }
        }
        let max_lines = ((text_bg_h - 8) / line_h).max(1) as usize;
        let total_lines = wrapped_entries.len();
        let end = total_lines.saturating_sub(console.console_scroll.min(total_lines));
        let start = end.saturating_sub(max_lines);
        for (i, (line, color)) in wrapped_entries[start..end].iter().enumerate() {
            self.draw_ui_text(
                fb,
                text_bg_x + 8,
                text_bg_y + 4 + (i as i32) * line_h,
                4,
                *color,
                TextAlign::Left,
                line,
            );
        }

        let vol_lbl = match console.speech_mode {
            2 => "Whp",
            3 => "Yell",
            _ => "Say",
        };
        let vol_r = self.draw_modern_btn(
            fb,
            Rect { x: x0 + 8, y: y0 + height - 30, w: 40, h: 24 },
            vol_lbl,
            false,
            cur,
        );
        layout.volume_btn = Some(vol_r);

        let inp_x = x0 + 52;
        let inp_y = y0 + height - 30;
        let inp_w = width - 60;
        let inp_h = 24;
        fb.fill_rect(inp_x, inp_y, inp_w, inp_h, [13, 16, 23, 255]);
        fb.draw_rect_border(inp_x, inp_y, inp_w, inp_h, [68, 92, 132, 255]);
        let cursor = if (console.anim_tick / 2) % 2 == 0 { "|" } else { "" };
        let shown = if console.input_buffer.is_empty() {
            cursor.to_owned()
        } else {
            format!("{}{cursor}", console.input_buffer)
        };
        self.draw_ui_text(fb, inp_x + 8, inp_y + 5, 4, [242, 246, 255], TextAlign::Left, &shown);
    }

    fn draw_slot_item(
        &mut self,
        fb: &mut FrameBuffer,
        assets: &dyn AssetProvider,
        it: ItemStack,
        x: i32,
        y: i32,
    ) {
        if let Some(meta) = assets.thing(ThingCategory::Item, ThingId(it.id as u32)) {
            let stackable = meta.flags.stackable;
            let (px, py) = if stackable {
                if meta.layout.pattern_y > 1 {
                    meta.layout.cumulative_pattern_xy(it.count_or_subtype)
                } else {
                    (meta.cumulative_pattern(it.count_or_subtype), 0)
                }
            } else if meta.flags.fluid_container || meta.flags.fluid {
                if meta.layout.pattern_y > 1 {
                    meta.layout.liquid_pattern_xy(it.count_or_subtype)
                } else {
                    (meta.liquid_pattern(it.count_or_subtype), 0)
                }
            } else {
                (0, 0)
            };
            let px = px.min(meta.layout.pattern_x.saturating_sub(1));
            let py = py.min(meta.layout.pattern_y.saturating_sub(1));
            let exact = (meta.layout.exact_size as f32).max(1.0);
            let w_tiles = meta.layout.width.max(1) as f32;
            let h_tiles = meta.layout.height.max(1) as f32;
            let scale = (32.0 / exact).min(1.0 / w_tiles.max(h_tiles));
            let cell_px = (32.0 * scale).round().max(1.0) as i32;
            let draw_w = cell_px * meta.layout.width as i32;
            let draw_h = cell_px * meta.layout.height as i32;
            let off_x = x + (32 - draw_w) / 2;
            let off_y = y + (32 - draw_h) / 2;
            for layer in 0..meta.layout.layers {
                for h in 0..meta.layout.height {
                    for w in 0..meta.layout.width {
                        if let Some(sid) = meta.layout.sprite_at(w, h, layer, px, py, 0, 0)
                            && let Some(bmp) = self.get_sprite(assets, sid)
                        {
                            let dx = off_x + (meta.layout.width as i32 - 1 - w as i32) * cell_px;
                            let dy = off_y + (meta.layout.height as i32 - 1 - h as i32) * cell_px;
                            fb.blit_sprite_scaled(bmp, dx, dy, cell_px, cell_px);
                        }
                    }
                }
            }
            if stackable && it.count_or_subtype > 1 {
                let txt = it.count_or_subtype.to_string();
                self.draw_ui_text(fb, x + 31, y + 23, 3, [0, 0, 0], TextAlign::Right, &txt);
                self.draw_ui_text(fb, x + 30, y + 22, 3, [255, 255, 255], TextAlign::Right, &txt);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_outfit_preview(
        &mut self,
        fb: &mut FrameBuffer,
        assets: &dyn AssetProvider,
        outfit: tibia_protocol::Outfit,
        dir: Direction,
        x: i32,
        y: i32,
        size: i32,
    ) {
        let Some(meta) = assets.thing(ThingCategory::Outfit, ThingId(outfit.look_type as u32))
        else {
            return;
        };
        let px = match dir {
            Direction::North | Direction::NorthEast | Direction::NorthWest => 0,
            Direction::East => 1,
            Direction::South | Direction::SouthEast | Direction::SouthWest => 2,
            Direction::West => 3,
        } % meta.layout.pattern_x.max(1);
        let Some(base_id) = meta.layout.sprite_at(0, 0, 0, px, 0, 0, 0) else {
            return;
        };
        let Some(base_bmp) = self.get_sprite(assets, base_id).cloned() else {
            return;
        };
        let final_bmp = if meta.layout.layers > 1
            && let Some(mask_id) = meta.layout.sprite_at(0, 0, 1, px, 0, 0, 0)
            && let Some(mask_bmp) = self.get_sprite(assets, mask_id)
        {
            compose_outfit_sprite(&base_bmp, mask_bmp, outfit)
        } else {
            base_bmp
        };
        fb.blit_sprite_scaled(&final_bmp, x, y, size, size);
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_overlays(
        &mut self,
        fb: &mut FrameBuffer,
        world: &WorldState,
        assets: &dyn AssetProvider,
        console: &ConsoleUiState,
        mode: ViewportMode,
        style: VisualStyle,
        area_w: i32,
        area_h: i32,
        layout: &mut UiLayout,
    ) {
        // 0. Death modal takes absolute precedence when player HP drops to 0.
        if world.player.id != 0 && world.player.stats.hp == 0 {
            let mw = 248;
            let mh = 112;
            let mx = (area_w - mw) / 2;
            let my = (area_h - mh) / 2;
            self.draw_modal_chrome(fb, mx, my, mw, mh, "You are dead.");
            self.draw_ui_text(fb, mx + mw / 2, my + 32, 4, [235, 195, 195], TextAlign::Center, "Alas! Brave adventurer,");
            self.draw_ui_text(fb, mx + mw / 2, my + 48, 4, [235, 195, 195], TextAlign::Center, "you have met a sad fate.");
            self.draw_modal_divider(fb, mx, my + 74, mw);
            layout.overlays.death_ok_btn = Some(self.draw_button_43(fb, mx + mw - 56, my + 82, "Ok", false));
            return;
        }

        // 1. Server-driven Set Outfit dialog (`0xC8`).
        if let Some(dlg) = &world.outfit_dialog {
            let editor = console.outfit_editor.clone().unwrap_or(OutfitEditorState {
                draft: dlg.current,
                preview_dir: Direction::South,
                active_part: 0,
            });
            let mw = 356;
            let mh = 224;
            let mx = (area_w - mw) / 2;
            let my = (area_h - mh) / 2;
            self.draw_modal_chrome(fb, mx, my, mw, mh, "Set Outfit");

            // Left preview box + < / > + Rotate.
            let pv = Rect { x: mx + 14, y: my + 30, w: 72, h: 72 };
            fb.fill_rect(pv.x, pv.y, pv.w, pv.h, [48, 48, 52, 255]);
            if let Some(skin) = &self.skin {
                skin.draw_sunken_box(fb, pv.x, pv.y, pv.w, pv.h);
            }
            self.draw_outfit_preview(fb, assets, editor.draft, editor.preview_dir, pv.x + 4, pv.y + 4, 64);

            let prev_r = Rect { x: mx + 14, y: my + 108, w: 18, h: 18 };
            let next_r = Rect { x: mx + 68, y: my + 108, w: 18, h: 18 };
            if let Some(skin) = &self.skin {
                skin.draw_skin(fb, prev_r.x, prev_r.y, 18, 18, 203);
                skin.draw_skin(fb, next_r.x, next_r.y, 18, 18, 205);
            }
            self.draw_ui_text(fb, mx + 50, my + 111, 4, [230, 230, 230], TextAlign::Center, &editor.draft.look_type.to_string());
            layout.overlays.outfit_prev_btn = Some(prev_r);
            layout.overlays.outfit_next_btn = Some(next_r);
            layout.overlays.outfit_rotate_btn = Some(self.draw_button_43(fb, mx + 28, my + 132, "Turn", false));

            // 4 part tabs (`Skins[20/21]`, 48x16).
            let parts = ["Head", "Primary", "Second.", "Detail"];
            for (i, label) in parts.iter().enumerate() {
                let pr = Rect { x: mx + 104 + (i as i32) * 58, y: my + 30, w: 48, h: 16 };
                let active = editor.active_part == i as u8;
                if let Some(skin) = &self.skin {
                    skin.draw_skin(fb, pr.x, pr.y, 48, 16, if active { 21 } else { 20 });
                }
                self.draw_ui_text(fb, pr.x + 24, pr.y + 1, 3, if active { [255, 240, 170] } else { [200, 200, 200] }, TextAlign::Center, label);
                layout.overlays.outfit_part_btns.push((i as u8, pr));
            }

            // 19x7 Tibia outfit color swatch grid (133 colors).
            let selected_col = match editor.active_part {
                0 => editor.draft.head,
                1 => editor.draft.body,
                2 => editor.draft.legs,
                _ => editor.draft.feet,
            };
            let gx = mx + 104;
            let gy = my + 56;
            for idx in 0..133u8 {
                let col = (idx % 19) as i32;
                let row = (idx / 19) as i32;
                let cr = Rect { x: gx + col * 12, y: gy + row * 12, w: 11, h: 11 };
                let rgb = outfit_color_rgb(idx);
                fb.fill_rect(cr.x, cr.y, cr.w, cr.h, [rgb[0], rgb[1], rgb[2], 255]);
                if idx == selected_col {
                    fb.draw_rect_border(cr.x - 1, cr.y - 1, cr.w + 2, cr.h + 2, [255, 255, 255, 255]);
                }
                layout.overlays.outfit_color_cells.push((idx, cr));
            }

            self.draw_modal_divider(fb, mx, my + 180, mw);
            layout.overlays.outfit_ok_btn = Some(self.draw_button_43(fb, mx + mw - 106, my + 190, "Ok", false));
            layout.overlays.outfit_cancel_btn = Some(self.draw_button_43(fb, mx + mw - 56, my + 190, "Cancel", false));
            return;
        }

        // 2. Server-driven EditText / EditList modal (`0x96`/`0x97`).
        if let Some(td) = &world.text_dialog {
            let mw = 280;
            let mh = 196;
            let mx = (area_w - mw) / 2;
            let my = (area_h - mh) / 2;
            self.draw_modal_chrome(fb, mx, my, mw, mh, if td.is_list { "Edit List" } else { "Read / Edit Text" });
            self.draw_ui_text(fb, mx + 14, my + 24, 3, [200, 200, 170], TextAlign::Left, &format!("Author: {}  ({}/{})", td.writer, console.text_draft.len(), td.max_len));
            let bx = mx + 14;
            let by = my + 38;
            let bw = mw - 28;
            let bh = 108;
            fb.fill_rect(bx, by, bw, bh, [52, 52, 52, 255]);
            if let Some(skin) = &self.skin {
                skin.draw_sunken_box(fb, bx, by, bw, bh);
            }
            let text_shown = if console.text_draft.is_empty() { td.text.as_str() } else { console.text_draft.as_str() };
            if let Some(fonts) = &self.fonts {
                for (i, ln) in fonts.wrap_lines(4, text_shown, bw - 10).iter().take(7).enumerate() {
                    self.draw_ui_text(fb, bx + 5, by + 4 + (i as i32) * 14, 4, [240, 240, 240], TextAlign::Left, ln);
                }
            }
            self.draw_modal_divider(fb, mx, my + 154, mw);
            layout.overlays.text_ok_btn = Some(self.draw_button_43(fb, mx + mw - 106, my + 164, "Ok", false));
            layout.overlays.text_cancel_btn = Some(self.draw_button_43(fb, mx + mw - 56, my + 164, "Cancel", false));
            return;
        }

        // 3. Client-initiated modals (`ActiveOverlay` with legacy bool fallback).
        let overlay = match &console.active_overlay {
            ActiveOverlay::None if console.show_options_modal => ActiveOverlay::Options,
            ActiveOverlay::None if console.show_help_modal => ActiveOverlay::Help,
            other => other.clone(),
        };

        match overlay {
            ActiveOverlay::None => {}
            ActiveOverlay::Options => {
                let mw = 296;
                let mh = 228;
                let mx = (area_w - mw) / 2;
                let my = (area_h - mh) / 2;
                self.draw_modal_chrome(fb, mx, my, mw, mh, "Options");
                let r1 = Rect { x: mx + 14, y: my + 26, w: mw - 28, h: 20 };
                let r2 = Rect { x: mx + 14, y: my + 50, w: mw - 28, h: 20 };
                if let Some(skin) = &self.skin {
                    skin.draw_raised_box(fb, r1.x, r1.y, r1.w, r1.h);
                    skin.draw_raised_box(fb, r2.x, r2.y, r2.w, r2.h);
                }
                let style_label = match style {
                    VisualStyle::Classic1To1 => "Mode: Classic 1:1 (F1/F2)",
                    VisualStyle::HdEnhanced => "Mode: Enhanced HD (F1/F2)",
                };
                let vp_label = match mode {
                    ViewportMode::Classic1To1 => "800x600 • 15x11 Classic",
                    ViewportMode::ExtendedFogOfWar { .. } => "1280x720 • 21x13 Enhanced",
                };
                self.draw_ui_text(fb, r1.x + r1.w / 2, r1.y + 3, 4, [230, 230, 230], TextAlign::Center, style_label);
                self.draw_ui_text(fb, r2.x + r2.w / 2, r2.y + 3, 4, [230, 230, 230], TextAlign::Center, vp_label);
                layout.opt_toggle_style_btn = Some(r1);
                layout.opt_toggle_viewport_btn = Some(r2);

                let checks = [
                    (my + 80, "Classic Control", console.classic_control, 0u8),
                    (my + 100, "Show Light Effects", console.show_light, 1),
                    (my + 120, "Show Creature Names", console.show_names, 2),
                ];
                for (cy, label, val, id) in checks {
                    let hit = Rect { x: mx + 14, y: cy, w: 180, h: 14 };
                    if let Some(skin) = &self.skin {
                        skin.draw_checkbox(fb, hit.x, hit.y, val);
                    }
                    self.draw_ui_text(fb, hit.x + 18, hit.y - 1, 4, [215, 215, 215], TextAlign::Left, label);
                    match id {
                        0 => layout.overlays.opt_classic_ctrl_chk = Some(hit),
                        1 => layout.overlays.opt_light_chk = Some(hit),
                        _ => layout.overlays.opt_names_chk = Some(hit),
                    }
                }
                layout.overlays.opt_hotkeys_btn = Some(self.draw_button_86(fb, mx + 14, my + 148, "Hotkeys...", 4, false));
                layout.overlays.opt_save_automap_btn = Some(self.draw_button_86(fb, mx + 110, my + 148, "Save Map", 4, false));
                self.draw_modal_divider(fb, mx, my + 182, mw);
                layout.modal_close_btn = Some(self.draw_button_43(fb, mx + mw - 56, my + 192, "Ok", false));
            }
            ActiveOverlay::Help => {
                let mw = 310;
                let mh = 200;
                let mx = (area_w - mw) / 2;
                let my = (area_h - mh) / 2;
                self.draw_modal_chrome(fb, mx, my, mw, mh, "Help");
                let lines = [
                    "Left-click ground: Auto-walk (A*)",
                    "Left-click creature / Battle: Attack",
                    "Right-click: Use/Attack (Ctrl+RC: Menu)",
                    "Shift + Left-click: Look at tile",
                    "Drag & Drop: Move / stackable quantity",
                    "Arrows / Ctrl+Arrows: Walk / Turn",
                    "Ctrl+O: Channels  Ctrl+K: Hotkeys",
                    "Ctrl+S: Skills  Ctrl+B: Battle  Ctrl+P: VIP",
                    "F1-F12: Hotkeys (empty F1/F2 toggle view)",
                ];
                for (i, line) in lines.iter().enumerate() {
                    self.draw_ui_text(fb, mx + 14, my + 24 + (i as i32) * 14, 4, [205, 205, 205], TextAlign::Left, line);
                }
                self.draw_modal_divider(fb, mx, my + 158, mw);
                layout.modal_close_btn = Some(self.draw_button_43(fb, mx + mw - 56, my + 168, "Ok", false));
            }
            ActiveOverlay::Channels {
                selected,
                private_name,
            } => {
                let mw = 260;
                let mh = 206;
                let mx = (area_w - mw) / 2;
                let my = (area_h - mh) / 2;
                self.draw_modal_chrome(fb, mx, my, mw, mh, "Select Channel");
                let lx = mx + 14;
                let ly = my + 26;
                let lw = mw - 28;
                let lh = 96;
                fb.fill_rect(lx, ly, lw, lh, [50, 50, 50, 255]);
                if let Some(skin) = &self.skin {
                    skin.draw_sunken_box(fb, lx, ly, lw, lh);
                }
                for (idx, (_, name)) in world.player.available_channels.iter().enumerate() {
                    let rr = Rect { x: lx + 2, y: ly + 3 + (idx as i32) * 17, w: lw - 4, h: 16 };
                    if rr.y + rr.h > ly + lh - 2 {
                        break;
                    }
                    if idx == selected {
                        fb.fill_rect(rr.x, rr.y, rr.w, rr.h, [92, 92, 92, 255]);
                    }
                    self.draw_ui_text(fb, rr.x + 5, rr.y + 1, 4, [230, 230, 230], TextAlign::Left, name);
                    layout.overlays.channel_rows.push((idx, rr));
                }
                self.draw_ui_text(fb, mx + 14, my + 128, 4, [200, 200, 200], TextAlign::Left, "Open private chat:");
                let ix = mx + 14;
                let iy = my + 144;
                let iw = mw - 28;
                fb.fill_rect(ix, iy, iw, 16, [52, 52, 52, 255]);
                if let Some(skin) = &self.skin {
                    skin.draw_sunken_box(fb, ix, iy, iw, 16);
                }
                self.draw_ui_text(fb, ix + 4, iy + 1, 4, [240, 240, 240], TextAlign::Left, &format!("{private_name}|"));
                self.draw_modal_divider(fb, mx, my + 168, mw);
                layout.overlays.channel_open_btn = Some(self.draw_button_43(fb, mx + mw - 106, my + 176, "Open", false));
                layout.overlays.channel_cancel_btn = Some(self.draw_button_43(fb, mx + mw - 56, my + 176, "Cancel", false));
            }
            ActiveOverlay::Hotkeys { tab, selected } => {
                let mw = 316;
                let mh = 252;
                let mx = (area_w - mw) / 2;
                let my = (area_h - mh) / 2;
                self.draw_modal_chrome(fb, mx, my, mw, mh, "Hotkey Options");
                for (t, label) in [(0u8, "Normal"), (1, "Shift"), (2, "Ctrl")] {
                    let tr = Rect { x: mx + 14 + (t as i32) * 58, y: my + 24, w: 48, h: 16 };
                    let active = tab == t;
                    if let Some(skin) = &self.skin {
                        skin.draw_skin(fb, tr.x, tr.y, 48, 16, if active { 21 } else { 20 });
                    }
                    self.draw_ui_text(fb, tr.x + 24, tr.y + 1, 3, [230, 230, 230], TextAlign::Center, label);
                    layout.overlays.hotkey_tabs.push((t, tr));
                }
                let lx = mx + 14;
                let ly = my + 44;
                let lw = mw - 28;
                let lh = 112;
                fb.fill_rect(lx, ly, lw, lh, [50, 50, 50, 255]);
                if let Some(skin) = &self.skin {
                    skin.draw_sunken_box(fb, lx, ly, lw, lh);
                }
                let base = (tab as usize) * 12;
                for i in 0..8usize {
                    let idx = base + i + selected.saturating_sub(7).min(4);
                    if idx >= base + 12 {
                        break;
                    }
                    let local = idx - base;
                    let rr = Rect { x: lx + 2, y: ly + 2 + (i as i32) * 13, w: lw - 4, h: 13 };
                    if local == selected {
                        fb.fill_rect(rr.x, rr.y, rr.w, rr.h, [92, 92, 92, 255]);
                    }
                    let hk = &console.config_snapshot.hotkeys[idx];
                    let prefix = match tab {
                        1 => format!("Shift+F{}:", local + 1),
                        2 => format!("Ctrl+F{}:", local + 1),
                        _ => format!("F{}:", local + 1),
                    };
                    let val: String = hk.text.chars().take(28).collect();
                    self.draw_ui_text(fb, rr.x + 4, rr.y, 3, [235, 235, 235], TextAlign::Left, &format!("{prefix} {val}"));
                    layout.overlays.hotkey_rows.push((local, rr));
                }
                let cur_idx = base + selected.min(11);
                let cur = &console.config_snapshot.hotkeys[cur_idx];
                self.draw_ui_text(fb, mx + 14, my + 160, 4, [200, 200, 200], TextAlign::Left, "Hotkey text:");
                let ix = mx + 14;
                let iy = my + 176;
                fb.fill_rect(ix, iy, lw, 16, [52, 52, 52, 255]);
                if let Some(skin) = &self.skin {
                    skin.draw_sunken_box(fb, ix, iy, lw, 16);
                }
                self.draw_ui_text(fb, ix + 4, iy + 1, 4, [240, 240, 240], TextAlign::Left, &format!("{}|", cur.text));
                let chk = Rect { x: mx + 14, y: my + 198, w: 150, h: 12 };
                if let Some(skin) = &self.skin {
                    skin.draw_checkbox(fb, chk.x, chk.y, cur.auto_send);
                }
                self.draw_ui_text(fb, chk.x + 18, chk.y - 1, 4, [215, 215, 215], TextAlign::Left, "Send automatically");
                layout.overlays.hotkey_autosend_chk = Some(chk);
                self.draw_modal_divider(fb, mx, my + 216, mw);
                layout.overlays.hotkey_ok_btn = Some(self.draw_button_43(fb, mx + mw - 106, my + 224, "Ok", false));
                layout.overlays.hotkey_cancel_btn = Some(self.draw_button_43(fb, mx + mw - 56, my + 224, "Cancel", false));
            }
            ActiveOverlay::MoveQty {
                item_id,
                count,
                max_count,
                ..
            } => {
                let mw = 232;
                let mh = 112;
                let mx = (area_w - mw) / 2;
                let my = (area_h - mh) / 2;
                self.draw_modal_chrome(fb, mx, my, mw, mh, "Move Objects");
                if let Some(skin) = &self.skin {
                    skin.draw_skin(fb, mx + 14, my + 28, 34, 34, 102);
                }
                self.draw_slot_item(fb, assets, ItemStack { id: item_id, count_or_subtype: count }, mx + 15, my + 29);
                let slider_r = Rect { x: mx + 58, y: my + 34, w: 154, h: 12 };
                if let Some(skin) = &self.skin {
                    skin.draw_h_slider(fb, slider_r.x, slider_r.y, slider_r.w, count as u32, max_count as u32);
                }
                layout.overlays.qty_slider_rect = Some(slider_r);
                layout.overlays.qty_minus_btn = Some(Rect { x: slider_r.x, y: slider_r.y, w: 12, h: 12 });
                layout.overlays.qty_plus_btn = Some(Rect { x: slider_r.x + slider_r.w - 12, y: slider_r.y, w: 12, h: 12 });
                self.draw_ui_text(fb, mx + 135, my + 50, 4, [230, 230, 230], TextAlign::Center, &format!("{count} / {max_count}"));
                self.draw_modal_divider(fb, mx, my + 72, mw);
                layout.overlays.qty_ok_btn = Some(self.draw_button_43(fb, mx + mw - 106, my + 82, "Ok", false));
                layout.overlays.qty_cancel_btn = Some(self.draw_button_43(fb, mx + mw - 56, my + 82, "Cancel", false));
            }
            ActiveOverlay::AddVip { name } => {
                let mw = 236;
                let mh = 104;
                let mx = (area_w - mw) / 2;
                let my = (area_h - mh) / 2;
                self.draw_modal_chrome(fb, mx, my, mw, mh, "Add to VIP list");
                self.draw_ui_text(fb, mx + 14, my + 26, 4, [205, 205, 205], TextAlign::Left, "Character name:");
                let ix = mx + 14;
                let iy = my + 42;
                fb.fill_rect(ix, iy, mw - 28, 16, [52, 52, 52, 255]);
                if let Some(skin) = &self.skin {
                    skin.draw_sunken_box(fb, ix, iy, mw - 28, 16);
                }
                self.draw_ui_text(fb, ix + 4, iy + 1, 4, [240, 240, 240], TextAlign::Left, &format!("{name}|"));
                self.draw_modal_divider(fb, mx, my + 66, mw);
                layout.overlays.add_vip_ok_btn = Some(self.draw_button_43(fb, mx + mw - 106, my + 74, "Ok", false));
                layout.overlays.add_vip_cancel_btn = Some(self.draw_button_43(fb, mx + mw - 56, my + 74, "Cancel", false));
            }
            ActiveOverlay::AddMark {
                icon, description, ..
            } => {
                let mw = 246;
                let mh = 136;
                let mx = (area_w - mw) / 2;
                let my = (area_h - mh) / 2;
                self.draw_modal_chrome(fb, mx, my, mw, mh, "Add Minimap Mark");
                for i in 0..14u8 {
                    let col = (i % 7) as i32;
                    let row = (i / 7) as i32;
                    let mr = Rect { x: mx + 14 + col * 18, y: my + 26 + row * 18, w: 14, h: 14 };
                    if i == icon {
                        fb.draw_rect_border(mr.x - 1, mr.y - 1, mr.w + 2, mr.h + 2, [255, 220, 120, 255]);
                    }
                    if let Some(skin) = &self.skin {
                        skin.draw_minimap_mark(fb, mr.x + 1, mr.y + 1, i);
                    }
                    layout.overlays.mark_icon_btns.push((i, mr));
                }
                self.draw_ui_text(fb, mx + 14, my + 66, 4, [205, 205, 205], TextAlign::Left, "Description:");
                let ix = mx + 14;
                let iy = my + 80;
                fb.fill_rect(ix, iy, mw - 28, 16, [52, 52, 52, 255]);
                if let Some(skin) = &self.skin {
                    skin.draw_sunken_box(fb, ix, iy, mw - 28, 16);
                }
                self.draw_ui_text(fb, ix + 4, iy + 1, 4, [240, 240, 240], TextAlign::Left, &format!("{description}|"));
                self.draw_modal_divider(fb, mx, my + 100, mw);
                layout.overlays.mark_ok_btn = Some(self.draw_button_43(fb, mx + mw - 106, my + 108, "Ok", false));
                layout.overlays.mark_cancel_btn = Some(self.draw_button_43(fb, mx + mw - 56, my + 108, "Cancel", false));
            }
            ActiveOverlay::IgnoreList { input, selected } => {
                let mw = 252;
                let mh = 204;
                let mx = (area_w - mw) / 2;
                let my = (area_h - mh) / 2;
                self.draw_modal_chrome(fb, mx, my, mw, mh, "Ignore List");
                let lx = mx + 14;
                let ly = my + 26;
                let lw = mw - 28;
                let lh = 96;
                fb.fill_rect(lx, ly, lw, lh, [50, 50, 50, 255]);
                if let Some(skin) = &self.skin {
                    skin.draw_sunken_box(fb, lx, ly, lw, lh);
                }
                for (idx, name) in console.config_snapshot.ignored_players.iter().enumerate() {
                    let rr = Rect { x: lx + 2, y: ly + 2 + (idx as i32) * 15, w: lw - 4, h: 15 };
                    if rr.y + rr.h > ly + lh - 2 {
                        break;
                    }
                    if idx == selected {
                        fb.fill_rect(rr.x, rr.y, rr.w, rr.h, [92, 92, 92, 255]);
                    }
                    self.draw_ui_text(fb, rr.x + 5, rr.y + 1, 4, [235, 190, 190], TextAlign::Left, name);
                    layout.overlays.ignore_rows.push((idx, rr));
                }
                let ix = mx + 14;
                let iy = my + 130;
                let iw = lw - 96;
                fb.fill_rect(ix, iy, iw, 16, [52, 52, 52, 255]);
                if let Some(skin) = &self.skin {
                    skin.draw_sunken_box(fb, ix, iy, iw, 16);
                }
                self.draw_ui_text(fb, ix + 4, iy + 1, 4, [240, 240, 240], TextAlign::Left, &format!("{input}|"));
                layout.overlays.ignore_add_btn = Some(self.draw_button_43(fb, ix + iw + 6, iy - 2, "Add", false));
                layout.overlays.ignore_remove_btn = Some(self.draw_button_43(fb, ix + iw + 52, iy - 2, "Del", false));
                self.draw_modal_divider(fb, mx, my + 162, mw);
                layout.overlays.ignore_ok_btn = Some(self.draw_button_43(fb, mx + mw - 56, my + 172, "Ok", false));
            }
            ActiveOverlay::BugReport { text } => {
                let mw = 280;
                let mh = 170;
                let mx = (area_w - mw) / 2;
                let my = (area_h - mh) / 2;
                self.draw_modal_chrome(fb, mx, my, mw, mh, "Report Bug");
                self.draw_ui_text(fb, mx + 14, my + 24, 3, [205, 205, 175], TextAlign::Left, "Describe the bug briefly (Ctrl+Z):");
                let bx = mx + 14;
                let by = my + 38;
                let bw = mw - 28;
                let bh = 82;
                fb.fill_rect(bx, by, bw, bh, [52, 52, 52, 255]);
                if let Some(skin) = &self.skin {
                    skin.draw_sunken_box(fb, bx, by, bw, bh);
                }
                let shown = format!("{text}|");
                if let Some(fonts) = &self.fonts {
                    for (i, ln) in fonts.wrap_lines(4, &shown, bw - 10).iter().take(5).enumerate() {
                        self.draw_ui_text(fb, bx + 5, by + 4 + (i as i32) * 14, 4, [240, 240, 240], TextAlign::Left, ln);
                    }
                }
                self.draw_modal_divider(fb, mx, my + 128, mw);
                layout.overlays.bug_ok_btn = Some(self.draw_button_43(fb, mx + mw - 106, my + 138, "Send", false));
                layout.overlays.bug_cancel_btn = Some(self.draw_button_43(fb, mx + mw - 56, my + 138, "Cancel", false));
            }
            ActiveOverlay::RuleViolationReport { text } => {
                let mw = 286;
                let mh = 174;
                let mx = (area_w - mw) / 2;
                let my = (area_h - mh) / 2;
                self.draw_modal_chrome(fb, mx, my, mw, mh, "Report Rule Violation");
                self.draw_ui_text(
                    fb,
                    mx + 14,
                    my + 24,
                    3,
                    [205, 205, 175],
                    TextAlign::Left,
                    "Describe the violation (Ctrl+R):",
                );
                let bx = mx + 14;
                let by = my + 38;
                let bw = mw - 28;
                let bh = 84;
                fb.fill_rect(bx, by, bw, bh, [52, 52, 52, 255]);
                if let Some(skin) = &self.skin {
                    skin.draw_sunken_box(fb, bx, by, bw, bh);
                }
                let shown = format!("{text}|");
                if let Some(fonts) = &self.fonts {
                    for (i, ln) in fonts.wrap_lines(4, &shown, bw - 10).iter().take(5).enumerate() {
                        self.draw_ui_text(fb, bx + 5, by + 4 + (i as i32) * 14, 4, [240, 240, 240], TextAlign::Left, ln);
                    }
                }
                self.draw_modal_divider(fb, mx, my + 132, mw);
                layout.overlays.rv_ok_btn = Some(self.draw_button_43(fb, mx + mw - 106, my + 142, "Send", false));
                layout.overlays.rv_cancel_btn = Some(self.draw_button_43(fb, mx + mw - 56, my + 142, "Cancel", false));
            }
            ActiveOverlay::RuleViolationList {
                selected,
                reason_idx,
                action_idx,
                comment,
                ip_ban,
            } => {
                let mw = 356;
                let mh = 258;
                let mx = (area_w - mw) / 2;
                let my = (area_h - mh) / 2;
                self.draw_modal_chrome(fb, mx, my, mw, mh, "Rule Violations (GM)");
                let lx = mx + 14;
                let ly = my + 26;
                let lw = mw - 28;
                let lh = 74;
                fb.fill_rect(lx, ly, lw, lh, [50, 50, 50, 255]);
                if let Some(skin) = &self.skin {
                    skin.draw_sunken_box(fb, lx, ly, lw, lh);
                }
                if world.rule_violations.is_empty() {
                    self.draw_ui_text(fb, lx + 6, ly + 8, 3, [175, 175, 175], TextAlign::Left, "(No open rule violations)");
                } else {
                    for (idx, rv) in world.rule_violations.iter().enumerate() {
                        let rr = Rect { x: lx + 2, y: ly + 2 + (idx as i32) * 14, w: lw - 4, h: 14 };
                        if rr.y + rr.h > ly + lh - 2 {
                            break;
                        }
                        if idx == selected {
                            fb.fill_rect(rr.x, rr.y, rr.w, rr.h, [92, 92, 92, 255]);
                        }
                        let ch_label = rv.reporter.as_deref().unwrap_or("channel");
                        let status = if rv.locked { " [LOCKED]" } else { "" };
                        self.draw_ui_text(
                            fb,
                            rr.x + 4,
                            rr.y,
                            3,
                            [235, 225, 195],
                            TextAlign::Left,
                            &format!("{ch_label}{status}"),
                        );
                        layout.overlays.rv_rows.push((idx, rr));
                    }
                }
                const RV_REASON_COUNT: usize = 32;
                const RV_ACTION_COUNT: usize = 8;
                let ry = my + 108;
                self.draw_ui_text(fb, mx + 14, ry, 3, [205, 205, 205], TextAlign::Left, &format!("Reason ID: {}/{} ({reason_idx})", reason_idx + 1, RV_REASON_COUNT));
                layout.overlays.rv_reason_prev_btn = Some(self.draw_button_43(fb, mx + mw - 106, ry - 2, "<", false));
                layout.overlays.rv_reason_next_btn = Some(self.draw_button_43(fb, mx + mw - 56, ry - 2, ">", false));
                let ay = my + 130;
                self.draw_ui_text(fb, mx + 14, ay, 3, [205, 205, 205], TextAlign::Left, &format!("Action ID: {}/{} ({action_idx})", action_idx + 1, RV_ACTION_COUNT));
                layout.overlays.rv_action_prev_btn = Some(self.draw_button_43(fb, mx + mw - 106, ay - 2, "<", false));
                layout.overlays.rv_action_next_btn = Some(self.draw_button_43(fb, mx + mw - 56, ay - 2, ">", false));

                let cy = my + 154;
                fb.fill_rect(mx + 14, cy, mw - 28, 16, [52, 52, 52, 255]);
                if let Some(skin) = &self.skin {
                    skin.draw_sunken_box(fb, mx + 14, cy, mw - 28, 16);
                }
                self.draw_ui_text(fb, mx + 18, cy + 1, 4, [240, 240, 240], TextAlign::Left, &format!("{comment}|"));

                let chk = Rect { x: mx + 14, y: my + 178, w: 120, h: 12 };
                if let Some(skin) = &self.skin {
                    skin.draw_checkbox(fb, chk.x, chk.y, ip_ban);
                }
                self.draw_ui_text(fb, chk.x + 18, chk.y - 1, 4, [215, 215, 215], TextAlign::Left, "IP Banishment");
                layout.overlays.rv_ip_ban_chk = Some(chk);

                self.draw_modal_divider(fb, mx, my + 206, mw);
                layout.overlays.rv_process_btn = Some(self.draw_button_43(fb, mx + 14, my + 216, "Proc", false));
                layout.overlays.rv_close_btn = Some(self.draw_button_43(fb, mx + 64, my + 216, "Close", false));
                layout.overlays.rv_ban_btn = Some(self.draw_button_43(fb, mx + 114, my + 216, "Apply", false));
                layout.overlays.rv_cancel_btn = Some(self.draw_button_43(fb, mx + mw - 56, my + 216, "Done", false));
            }
        }
    }

    fn draw_popup_menu(
        &self,
        fb: &mut FrameBuffer,
        popup: &PopupMenuState,
        cursor: (i32, i32),
        total_w: i32,
        total_h: i32,
        layout: &mut UiLayout,
    ) {
        let item_h = 24;
        let max_lbl_w = popup
            .items
            .iter()
            .map(|(lbl, _)| self.fonts.as_ref().map_or(lbl.len() as i32 * 6, |f| f.measure(4, lbl)))
            .max()
            .unwrap_or(110);
        let mw = (max_lbl_w + 28).max(140);
        let mh = (popup.items.len() as i32) * item_h + 8;
        let mx = popup.x.clamp(4, (total_w - mw - 4).max(4));
        let my = popup.y.clamp(4, (total_h - mh - 4).max(4));
        // Subtle drop shadow + dark panel
        fb.fill_rect(mx + 3, my + 3, mw, mh, [6, 8, 12, 160]);
        fb.fill_rect(mx, my, mw, mh, [22, 28, 38, 250]);
        fb.draw_rect_border(mx, my, mw, mh, [86, 112, 154, 255]);
        for (idx, (label, action)) in popup.items.iter().enumerate() {
            let rr = Rect {
                x: mx + 4,
                y: my + 4 + (idx as i32) * item_h,
                w: mw - 8,
                h: item_h,
            };
            let hovered = rr.contains(cursor.0, cursor.1);
            if hovered {
                fb.fill_rect(rr.x, rr.y, rr.w, rr.h, [46, 86, 146, 255]);
            }
            self.draw_ui_text(
                fb,
                rr.x + 8,
                rr.y + 5,
                4,
                if hovered { [250, 252, 255] } else { [218, 226, 240] },
                TextAlign::Left,
                label,
            );
            layout.overlays.popup_entries.push((action.clone(), rr));
        }
    }
}
