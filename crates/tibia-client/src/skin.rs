//! 1:1 `Tibia.pic` skin atlas (`FUN_004e3cb0`, `FUN_00497a00`) and 4 bitmap fonts
//! (`FUN_00492c30`, `FUN_00492640`, `FUN_00491b80`, `FUN_00492e30`) reconstructed
//! from `reference/extracted/7.72/Tibia.exe` via REA/Ghidra 12.2.

use tibia_assets::{AssetProvider, SpriteBitmap};

use crate::renderer::FrameBuffer;

/// Pixel rectangle inside `Tibia.pic[3]` (`352x288`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SkinRect {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

const fn sr(x: u32, y: u32, w: u32, h: u32) -> SkinRect {
    SkinRect { x, y, w, h }
}

/// Verified `Skins[id]` lookup table extracted from `7.72/Tibia.exe` `FUN_004e3cb0`
/// (array `DAT_0071c454`, count `DAT_0071c450 = 0x106`).
#[must_use]
pub const fn skin_rect(id: usize) -> Option<SkinRect> {
    let r = match id {
        // Null slot + header/title/misc icons (0..=6)
        0 => sr(0, 0, 0, 0),
        1 => sr(290, 12, 11, 19),
        2 => sr(301, 12, 9, 20),
        3 => sr(329, 10, 13, 22),
        4 => sr(310, 12, 19, 19),
        5 => sr(310, 12, 19, 19),
        6 => sr(271, 96, 17, 17),

        // Dark stone background + 1px borders
        7 => sr(0, 0, 96, 96),
        8 => sr(2, 197, 96, 1),
        9 => sr(0, 96, 96, 1),
        10 => sr(276, 0, 1, 96),
        11 => sr(0, 98, 1, 96),

        // Stone buttons (up / down)
        12 => sr(2, 138, 43, 20),
        13 => sr(2, 158, 43, 20),
        14 => sr(174, 138, 34, 20),
        15 => sr(174, 158, 34, 20),
        16 => sr(236, 252, 58, 20),
        17 => sr(294, 252, 58, 20),
        18 => sr(45, 138, 86, 20),
        19 => sr(45, 158, 86, 20),
        20 => sr(0, 255, 48, 16),
        21 => sr(48, 255, 48, 16),
        22 => sr(222, 122, 12, 12),
        23 => sr(222, 134, 12, 12),
        24 => sr(272, 146, 16, 16),
        25 => sr(272, 162, 16, 16),

        // 2px raised frame (26..33)
        26 => sr(98, 197, 2, 2),
        27 => sr(100, 197, 2, 2),
        28 => sr(98, 199, 2, 2),
        29 => sr(100, 199, 2, 2),
        30 => sr(276, 0, 2, 96),
        31 => sr(0, 98, 2, 96),
        32 => sr(2, 197, 96, 2),
        33 => sr(0, 96, 96, 2),

        // 2px sunken frame (34..41)
        34 => sr(100, 199, 2, 2),
        35 => sr(102, 197, 2, 2),
        36 => sr(102, 199, 2, 2),
        37 => sr(98, 197, 2, 2),
        38 => sr(0, 98, 2, 96),
        39 => sr(276, 0, 2, 96),
        40 => sr(0, 96, 96, 2),
        41 => sr(2, 197, 96, 2),
        42 => sr(258, 101, 13, 13),

        // Dialog window 9-slice (43..51)
        43 => sr(106, 183, 4, 17),
        44 => sr(110, 183, 4, 17),
        45 => sr(98, 193, 4, 4),
        46 => sr(102, 193, 4, 4),
        47 => sr(256, 0, 4, 96),
        48 => sr(260, 0, 4, 96),
        49 => sr(114, 183, 96, 17),
        50 => sr(2, 193, 96, 4),
        51 => sr(0, 0, 96, 96),

        // Ornate login menu 9-slice (`FUN_004ad7f0`, 52..60)
        52 => sr(43, 225, 5, 5),
        53 => sr(48, 225, 6, 5),
        54 => sr(43, 230, 5, 6),
        55 => sr(48, 230, 6, 6),
        56 => sr(0, 214, 5, 32),
        57 => sr(5, 214, 6, 32),
        58 => sr(43, 214, 32, 5),
        59 => sr(43, 219, 32, 6),
        60 => sr(11, 214, 32, 32),
        61 => sr(256, 218, 32, 32),
        62 => sr(320, 218, 32, 32),
        63 => sr(288, 218, 32, 32),
        64 => sr(320, 218, 32, 32),

        // Automap controls (65..73)
        65 => sr(131, 138, 43, 43), // blue compass rose
        66 => sr(2, 98, 20, 20),    // zoom+ up
        67 => sr(2, 118, 20, 20),   // zoom+ down
        68 => sr(22, 98, 20, 20),   // zoom- up
        69 => sr(22, 118, 20, 20),  // zoom- down
        70 => sr(42, 98, 20, 20),   // floor up
        71 => sr(42, 118, 20, 20),  // floor up down
        72 => sr(62, 98, 20, 20),   // floor down
        73 => sr(62, 118, 20, 20),  // floor down pressed

        // Minimap marks (11x11, 74..=87)
        74 => sr(98, 218, 11, 11),
        75 => sr(109, 218, 11, 11),
        76 => sr(120, 218, 11, 11),
        77 => sr(131, 218, 11, 11),
        78 => sr(142, 218, 11, 11),
        79 => sr(153, 218, 11, 11),
        80 => sr(164, 218, 11, 11),
        81 => sr(98, 229, 11, 11),
        82 => sr(109, 229, 11, 11),
        83 => sr(120, 229, 11, 11),
        84 => sr(131, 229, 11, 11),
        85 => sr(142, 229, 11, 11),
        86 => sr(153, 229, 11, 11),
        87 => sr(164, 229, 11, 11),

        // Empty equipment slot silhouettes (32x32, 88..97)
        88 => sr(128, 0, 32, 32),  // Helmet (head)
        89 => sr(96, 0, 32, 32),   // Necklace (neck)
        90 => sr(160, 0, 32, 32),  // Backpack
        91 => sr(96, 32, 32, 32),  // Armor (body)
        92 => sr(192, 0, 32, 32),  // Right Hand
        93 => sr(224, 0, 32, 32),  // Left Hand
        94 => sr(128, 32, 32, 32), // Legs
        95 => sr(224, 32, 32, 32), // Boots (feet)
        96 => sr(160, 32, 32, 32), // Ring (finger)
        97 => sr(192, 32, 32, 32), // Ammo

        // Inventory chrome
        98 => sr(315, 32, 34, 21),  // Soul/Cap box
        99 => sr(320, 158, 32, 42), // Help parchment
        100 => sr(98, 240, 108, 13), // Player states bar
        101 => sr(205, 240, 1, 13),
        102 => sr(186, 64, 34, 34),  // 34x34 sunken item slot

        // Combat controls (20x20 up / down, 103..114)
        103 => sr(82, 98, 20, 20),   // Offensive up
        104 => sr(82, 118, 20, 20),  // Offensive down
        105 => sr(102, 98, 20, 20),  // Balanced up
        106 => sr(102, 118, 20, 20), // Balanced down
        107 => sr(122, 98, 20, 20),  // Defensive up
        108 => sr(122, 118, 20, 20), // Defensive down
        109 => sr(142, 98, 20, 20),  // Stand up
        110 => sr(142, 118, 20, 20), // Stand down
        111 => sr(162, 98, 20, 20),  // Chase up
        112 => sr(162, 118, 20, 20), // Chase down
        113 => sr(182, 98, 20, 20),  // Safe up
        114 => sr(182, 118, 20, 20), // Safe down
        115 => sr(312, 128, 20, 20), // Ignore icon up
        116 => sr(332, 128, 20, 20), // Ignore icon down
        117 => sr(202, 98, 20, 20),  // Help "?" up
        118 => sr(202, 118, 20, 20), // Help "?" down

        // Status vitals (`FUN_0042c1e0`, 119..124)
        119 => sr(220, 76, 12, 11), // Heart icon
        120 => sr(96, 64, 90, 11),  // Empty bar
        121 => sr(96, 75, 90, 11),  // Red HP bar
        122 => sr(220, 87, 12, 11), // Mana bolt icon
        123 => sr(96, 64, 90, 11),  // Empty bar
        124 => sr(96, 86, 90, 11),  // Blue Mana bar
        125 => sr(186, 64, 34, 34),

        // Mini-window chrome (126..145)
        126 => sr(246, 98, 12, 12),  // Up container up
        127 => sr(246, 110, 12, 12), // Up container down
        128 => sr(98, 178, 4, 15),   // Header TL
        129 => sr(102, 178, 4, 15),  // Header TR
        130 => sr(98, 193, 4, 4),    // Bottom BL
        131 => sr(102, 193, 4, 4),   // Bottom BR
        132 => sr(2, 178, 96, 15),   // Header mid
        133 => sr(2, 193, 96, 4),    // Bottom mid
        134 => sr(256, 0, 4, 96),    // Left border
        135 => sr(260, 0, 4, 96),    // Right border
        136 => sr(222, 98, 12, 12),  // Close X up
        137 => sr(222, 110, 12, 12), // Close X down
        138 => sr(234, 98, 12, 12),  // Minimize up
        139 => sr(234, 110, 12, 12), // Minimize down
        140 => sr(308, 158, 12, 12), // Maximize up
        141 => sr(308, 170, 12, 12), // Maximize down
        142 => sr(301, 60, 12, 12),  // Skills icon
        143 => sr(313, 60, 12, 12),  // Battle icon
        144 => sr(289, 60, 12, 12),  // VIP icon
        145 => sr(325, 60, 12, 12),  // Container icon
        146 => sr(0, 98, 1, 96),
        147 => sr(276, 0, 1, 96),
        148 => sr(0, 96, 96, 1),
        149 => sr(2, 197, 96, 1),

        // Checkboxes (12x12, 150..=151); 152 is uninitialized in original binary
        150 => sr(308, 108, 12, 12), // Checked
        151 => sr(308, 96, 12, 12),  // Unchecked
        152 => return None,

        // Vertical scrollbar (153..160)
        153 => sr(264, 0, 12, 96),   // Track
        154 => sr(220, 64, 12, 6),   // Thumb top
        155 => sr(278, 0, 12, 32),   // Thumb mid
        156 => sr(220, 70, 12, 6),   // Thumb bot
        157 => sr(232, 64, 12, 12),  // Up arrow up
        158 => sr(234, 122, 12, 12), // Up arrow down
        159 => sr(244, 64, 12, 12),  // Down arrow up
        160 => sr(246, 122, 12, 12), // Down arrow down

        // Horizontal scrollbar / slider (161..=168)
        161 => sr(2, 199, 96, 12),   // Track
        162 => sr(220, 64, 6, 12),   // Thumb left
        163 => sr(290, 0, 32, 12),   // Thumb mid
        164 => sr(226, 64, 6, 12),   // Thumb right
        165 => sr(232, 76, 12, 12),  // Left arrow up
        166 => sr(234, 134, 12, 12), // Left arrow down
        167 => sr(244, 76, 12, 12),  // Right arrow up
        168 => sr(246, 134, 12, 12), // Right arrow down

        // Popup context menu 3px bevel frame (169..=176)
        169 => sr(98, 201, 3, 3),
        170 => sr(101, 201, 3, 3),
        171 => sr(98, 204, 3, 3),
        172 => sr(101, 204, 3, 3),
        173 => sr(349, 0, 3, 96),
        174 => sr(349, 0, 3, 96),
        175 => sr(2, 211, 96, 3),
        176 => sr(2, 211, 96, 3),

        // Console chrome & tabs (177..202)
        177 => sr(210, 182, 2, 18),  // Tab bar left cap
        178 => sr(308, 182, 2, 18),  // Tab bar right cap
        179 => sr(98, 199, 2, 2),    // Bottom BL
        180 => sr(100, 199, 2, 2),   // Bottom BR
        181 => sr(276, 0, 2, 96),    // Left border
        182 => sr(0, 98, 2, 96),     // Right border
        183 => sr(212, 182, 96, 18), // Tab bar fill
        184 => sr(0, 96, 96, 2),     // Bottom border
        185 => sr(0, 0, 96, 96),     // Console stone fill
        186 => sr(114, 200, 96, 18), // Active tab
        187 => sr(210, 200, 96, 18), // Inactive tab
        188 => sr(208, 146, 16, 16), // Close channel up
        189 => sr(208, 162, 16, 16), // Close channel down
        190 => sr(256, 146, 16, 16), // Open channel up
        191 => sr(256, 162, 16, 16), // Open channel down
        192 => sr(288, 146, 16, 16), // Ignore up
        193 => sr(290, 98, 16, 16),
        194 => sr(288, 162, 16, 16), // Ignore down
        195 => sr(224, 146, 16, 16), // Server messages up
        196 => sr(224, 162, 16, 16), // Server messages down
        197 => sr(274, 114, 16, 16), // Yell up
        198 => sr(274, 130, 16, 16), // Yell down
        199 => sr(290, 114, 16, 16), // Say up
        200 => sr(290, 130, 16, 16), // Say down
        201 => sr(258, 114, 16, 16), // Whisper up
        202 => sr(258, 130, 16, 16), // Whisper down
        203 => sr(306, 200, 18, 18), // Outfit arrow left
        204 => sr(306, 200, 18, 18),
        205 => sr(324, 200, 18, 18), // Outfit arrow right
        206 => sr(324, 200, 18, 18),

        // Popup/console/status/skull/shield/progress bar skins (207..=261)
        207 => sr(0, 0, 96, 96),
        208 => sr(98, 201, 3, 3),
        209 => sr(101, 201, 3, 3),
        210 => sr(98, 204, 3, 3),
        211 => sr(101, 204, 3, 3),
        212 => sr(349, 0, 3, 96),
        213 => sr(349, 0, 3, 96),
        214 => sr(2, 211, 96, 3),
        215 => sr(2, 211, 96, 3),
        216 => sr(2, 211, 96, 3),
        217 => sr(320, 96, 32, 32),
        218 => sr(289, 72, 12, 12),
        219 => sr(301, 72, 12, 12),
        220 => sr(313, 72, 12, 12),
        221 => sr(325, 72, 12, 12),
        222 => sr(337, 72, 12, 12),
        223 => sr(289, 84, 12, 12),
        224 => sr(301, 84, 12, 12),
        225 => sr(313, 84, 12, 12),
        226 => sr(325, 84, 12, 12),
        227 => sr(337, 84, 12, 12),
        228 => sr(279, 32, 9, 9),
        229 => sr(288, 32, 9, 9),
        230 => sr(297, 32, 9, 9),
        231 => sr(279, 41, 9, 9),
        232 => sr(288, 41, 9, 9),
        233 => sr(306, 41, 9, 9),
        234 => sr(297, 41, 9, 9),
        235 => sr(306, 32, 9, 9),
        236 => sr(288, 50, 9, 9),
        237 => sr(279, 50, 9, 9),
        238 => sr(297, 50, 9, 9),
        239 => sr(306, 50, 9, 9),
        240 => sr(325, 148, 9, 9),
        241 => sr(316, 148, 9, 9),
        242 => sr(334, 148, 9, 9),
        243 => sr(343, 148, 9, 9),
        244 => sr(65, 225, 11, 11),
        245 => sr(54, 225, 11, 11),
        246 => sr(76, 225, 11, 11),
        247 => sr(87, 225, 11, 11),
        248 => sr(18, 246, 9, 9),
        249 => sr(27, 246, 9, 9),
        250 => sr(9, 246, 9, 9),
        251 => sr(0, 246, 9, 9),
        252 => sr(76, 236, 11, 11),
        253 => sr(87, 236, 11, 11),
        254 => sr(65, 236, 11, 11),
        255 => sr(54, 236, 11, 11),
        256 => sr(96, 64, 6, 11),
        257 => sr(102, 64, 78, 11),
        258 => sr(180, 64, 6, 11),
        259 => sr(96, 75, 6, 11),
        260 => sr(102, 75, 78, 11),
        261 => sr(180, 75, 6, 11),

        _ => return None,
    };
    Some(r)
}

/// Loaded `Tibia.pic[3]` GUI skin atlas with `DrawSkin` (`FUN_00497a00`) tiling.
#[derive(Debug, Clone)]
pub struct TibiaSkinAtlas {
    bitmap: SpriteBitmap,
}

impl TibiaSkinAtlas {
    #[must_use]
    pub fn from_assets(assets: &dyn AssetProvider) -> Option<Self> {
        let bitmap = assets.load_pic(3).ok()?;
        Some(Self { bitmap })
    }

    /// Blits sub-rectangle `(sx, sy, sw, sh)` from `pic[3]` into `fb` at `(dx, dy)`.
    #[allow(clippy::too_many_arguments)]
    pub fn blit_sub(
        &self,
        fb: &mut FrameBuffer,
        dx: i32,
        dy: i32,
        sx: u32,
        sy: u32,
        sw: u32,
        sh: u32,
    ) {
        let aw = self.bitmap.width;
        let ah = self.bitmap.height;
        let max_w = sw.min(aw.saturating_sub(sx));
        let max_h = sh.min(ah.saturating_sub(sy));
        for row in 0..max_h {
            let py = dy + row as i32;
            if py < 0 || py >= fb.height as i32 {
                continue;
            }
            for col in 0..max_w {
                let px = dx + col as i32;
                if px < 0 || px >= fb.width as i32 {
                    continue;
                }
                let src = (((sy + row) * aw + (sx + col)) * 4) as usize;
                let a = self.bitmap.rgba[src + 3];
                if a == 0 {
                    continue;
                }
                fb.set_px(
                    px,
                    py,
                    [
                        self.bitmap.rgba[src],
                        self.bitmap.rgba[src + 1],
                        self.bitmap.rgba[src + 2],
                        a,
                    ],
                );
            }
        }
    }

    /// Exact port of `DrawSkin` (`FUN_00497a00`): blits 1:1 or tiles to fill `(dst_w, dst_h)`.
    pub fn draw_skin(
        &self,
        fb: &mut FrameBuffer,
        dst_x: i32,
        dst_y: i32,
        dst_w: i32,
        dst_h: i32,
        skin_id: usize,
    ) {
        self.draw_skin_offset(fb, dst_x, dst_y, dst_w, dst_h, skin_id, 0, 0);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_skin_offset(
        &self,
        fb: &mut FrameBuffer,
        dst_x: i32,
        dst_y: i32,
        dst_w: i32,
        dst_h: i32,
        skin_id: usize,
        off_x: i32,
        off_y: i32,
    ) {
        if dst_w <= 0 || dst_h <= 0 {
            return;
        }
        let Some(rect) = skin_rect(skin_id) else {
            return;
        };
        let rw = rect.w as i32;
        let rh = rect.h as i32;
        if rw <= 0 || rh <= 0 {
            return;
        }
        if rw == dst_w && rh == dst_h && off_x == 0 && off_y == 0 {
            self.blit_sub(fb, dst_x, dst_y, rect.x, rect.y, rect.w, rect.h);
            return;
        }
        let mut cy = 0;
        let mut rem_h = dst_h;
        while rem_h > 0 {
            let (sy, take_h) = if cy == 0 && off_y > 0 {
                let oh = off_y.min(rh - 1);
                (rect.y + oh as u32, (rh - oh).min(rem_h))
            } else {
                (rect.y, rh.min(rem_h))
            };
            let mut cx = 0;
            let mut rem_w = dst_w;
            while rem_w > 0 {
                let (sx, take_w) = if cx == 0 && off_x > 0 {
                    let ow = off_x.min(rw - 1);
                    (rect.x + ow as u32, (rw - ow).min(rem_w))
                } else {
                    (rect.x, rw.min(rem_w))
                };
                self.blit_sub(
                    fb,
                    dst_x + cx,
                    dst_y + cy,
                    sx,
                    sy,
                    take_w as u32,
                    take_h as u32,
                );
                cx += take_w;
                rem_w -= take_w;
            }
            cy += take_h;
            rem_h -= take_h;
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_nine_slice(
        &self,
        fb: &mut FrameBuffer,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        tl: usize,
        tr: usize,
        bl: usize,
        br: usize,
        left: usize,
        right: usize,
        top: usize,
        bottom: usize,
        fill: Option<usize>,
    ) {
        let (Some(tl_r), Some(tr_r), Some(bl_r), Some(br_r)) =
            (skin_rect(tl), skin_rect(tr), skin_rect(bl), skin_rect(br))
        else {
            return;
        };
        let lw = tl_r.w as i32;
        let rw = tr_r.w as i32;
        let th = tl_r.h as i32;
        let bh = bl_r.h as i32;
        let mid_w = (w - lw - rw).max(0);
        let mid_h = (h - th - bh).max(0);

        if let Some(fill_id) = fill
            && mid_w > 0
            && mid_h > 0
        {
            self.draw_skin(fb, x + lw, y + th, mid_w, mid_h, fill_id);
        }
        if mid_w > 0 {
            self.draw_skin(fb, x + lw, y, mid_w, th, top);
            self.draw_skin(fb, x + lw, y + h - bh, mid_w, bh, bottom);
        }
        if mid_h > 0 {
            self.draw_skin(fb, x, y + th, lw, mid_h, left);
            self.draw_skin(fb, x + w - rw, y + th, rw, mid_h, right);
        }
        self.blit_sub(fb, x, y, tl_r.x, tl_r.y, tl_r.w, tl_r.h);
        self.blit_sub(fb, x + w - rw, y, tr_r.x, tr_r.y, tr_r.w, tr_r.h);
        self.blit_sub(fb, x, y + h - bh, bl_r.x, bl_r.y, bl_r.w, bl_r.h);
        self.blit_sub(fb, x + w - rw, y + h - bh, br_r.x, br_r.y, br_r.w, br_r.h);
    }

    pub fn draw_raised_box(&self, fb: &mut FrameBuffer, x: i32, y: i32, w: i32, h: i32) {
        self.draw_nine_slice(fb, x, y, w, h, 26, 27, 28, 29, 30, 31, 32, 33, Some(7));
    }

    pub fn draw_sunken_box(&self, fb: &mut FrameBuffer, x: i32, y: i32, w: i32, h: i32) {
        self.draw_nine_slice(fb, x, y, w, h, 34, 35, 36, 37, 38, 39, 40, 41, None);
    }

    pub fn draw_dialog_frame(&self, fb: &mut FrameBuffer, x: i32, y: i32, w: i32, h: i32) {
        self.draw_nine_slice(fb, x, y, w, h, 43, 44, 45, 46, 47, 48, 49, 50, Some(51));
    }

    pub fn draw_ornate_menu_frame(&self, fb: &mut FrameBuffer, x: i32, y: i32, w: i32, h: i32) {
        self.draw_nine_slice(fb, x, y, w, h, 52, 53, 54, 55, 56, 57, 58, 59, Some(60));
    }

    pub fn draw_checkbox(&self, fb: &mut FrameBuffer, x: i32, y: i32, checked: bool) {
        self.draw_skin(fb, x, y, 12, 12, if checked { 150 } else { 151 });
    }

    pub fn draw_h_slider(
        &self,
        fb: &mut FrameBuffer,
        x: i32,
        y: i32,
        w: i32,
        value: u32,
        max_value: u32,
    ) {
        if w < 36 {
            return;
        }
        self.draw_skin(fb, x, y, 12, 12, 165);
        self.draw_skin(fb, x + w - 12, y, 12, 12, 167);
        let track_w = (w - 24).max(0);
        if track_w > 0 {
            self.draw_skin(fb, x + 12, y, track_w, 12, 161);
            let thumb_w = 16.min(track_w);
            let usable = (track_w - thumb_w).max(0) as u64;
            let mv = max_value.max(1) as u64;
            let frac = (value.min(max_value) as u64 * usable) / mv;
            let tx = x + 12 + frac as i32;
            self.draw_skin(fb, tx, y, 6.min(thumb_w), 12, 162);
            if thumb_w > 12 {
                self.draw_skin(fb, tx + 6, y, thumb_w - 12, 12, 163);
            }
            self.draw_skin(fb, tx + thumb_w - 6, y, 6.min(thumb_w), 12, 164);
        }
    }

    pub fn draw_minimap_mark(&self, fb: &mut FrameBuffer, x: i32, y: i32, icon_idx: u8) {
        self.draw_skin(fb, x, y, 11, 11, 74 + (icon_idx % 14) as usize);
    }

    /// Draws a classic 9x9 player condition icon from `pic[3]` (pixel-verified).
    /// Bits: 0=Poison, 1=Burn, 2=Energy, 3=Drunk, 4=ManaShield, 5=Paralyze, 6=Haste, 7=Battle.
    pub fn draw_condition_icon(&self, fb: &mut FrameBuffer, x: i32, y: i32, bit: u8) {
        let (sx, sy) = match bit {
            0 => (279, 32), // Poison
            1 => (288, 32), // Burn
            2 => (297, 32), // Energy
            3 => (279, 41), // Drunk
            4 => (288, 41), // Mana Shield
            5 => (297, 41), // Paralyze
            6 => (306, 41), // Haste
            7 => (306, 32), // Battle / PZ Swords
            _ => return,
        };
        self.blit_sub(fb, x, y, sx, sy, 9, 9);
    }

    /// Draws a creature skull (`1=Yellow, 2=Green, 3=White, 4=Red`) from `pic[3]`.
    pub fn draw_skull(&self, fb: &mut FrameBuffer, x: i32, y: i32, skull: u8, small: bool) {
        if small {
            let (sx, sy) = match skull {
                1 => (288, 50),
                2 => (279, 50),
                3 => (297, 50),
                4 => (306, 50),
                _ => return,
            };
            self.blit_sub(fb, x, y, sx, sy, 9, 9);
        } else {
            let (sx, sy) = match skull {
                1 => (65, 225),
                2 => (54, 225),
                3 => (76, 225),
                4 => (87, 225),
                _ => return,
            };
            self.blit_sub(fb, x, y, sx, sy, 11, 11);
        }
    }

    /// Draws a creature party shield (`1/2=Invited, 3=Blue Member, 4=Leader, 5=Shared`) from `pic[3]`.
    pub fn draw_party_shield(&self, fb: &mut FrameBuffer, x: i32, y: i32, shield: u8) {
        let (sx, sy) = match shield {
            1 | 2 => (54, 236),
            3 => (65, 236),
            4 => (76, 236),
            5 => (87, 236),
            _ => return,
        };
        self.blit_sub(fb, x, y, sx, sy, 11, 11);
    }
}

/// Horizontal text alignment matching `7.72/Tibia.exe` `FUN_00493f60`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextAlign {
    Left,
    Center,
    Right,
}

/// Single proportional bitmap font loaded from `Tibia.pic` (`FUN_00492640`).
#[derive(Debug, Clone)]
pub struct TibiaFont {
    bitmap: SpriteBitmap,
    chars_per_line: usize,
    cell_w: u32,
    cell_h: u32,
    kerning: i32,
    line_height: i32,
    glyph_widths: [i32; 224],
}

impl TibiaFont {
    /// Builds a proportional font by scanning right-to-left for `alpha > 0` (`FUN_00492640`).
    #[must_use]
    pub fn from_bitmap(
        bitmap: SpriteBitmap,
        chars_per_line: usize,
        cell_w: u32,
        cell_h: u32,
        kerning: i32,
        line_height: i32,
    ) -> Self {
        let mut glyph_widths = [cell_w as i32; 224];
        let bw = bitmap.width;
        let bh = bitmap.height;

        for (gi, width_slot) in glyph_widths.iter_mut().enumerate() {
            let gx = ((gi % chars_per_line) as u32) * cell_w;
            let gy = ((gi / chars_per_line) as u32) * cell_h;
            let mut found = -1i32;
            let mut x = cell_w as i32 - 1;
            while x > 0 && found == -1 {
                let sx = gx + x as u32;
                if sx < bw {
                    for y in 0..cell_h {
                        let sy = gy + y;
                        if sy < bh {
                            let a = bitmap.rgba[((sy * bw + sx) * 4 + 3) as usize];
                            if a > 0 {
                                found = x + 1;
                                break;
                            }
                        }
                    }
                }
                x -= 1;
            }
            *width_slot = if found != -1 { found } else { cell_w as i32 };
        }

        Self {
            bitmap,
            chars_per_line,
            cell_w,
            cell_h,
            kerning,
            line_height,
            glyph_widths,
        }
    }

    #[must_use]
    fn glyph_index(ch: char) -> Option<usize> {
        let code = ch as u32;
        if ch == ' ' || ch == '\n' {
            return None;
        }
        if (0x21..=0xFF).contains(&code) {
            Some((code - 0x20) as usize)
        } else {
            // 0x5F maps to the fallback glyph slot just like FUN_00492e30.
            Some(0x5F)
        }
    }

    #[must_use]
    fn advance_of(&self, ch: char) -> i32 {
        match Self::glyph_index(ch) {
            // `piVar3[0x10]` in FUN_00491b80 / FUN_00492e30 is glyph_widths[12] (',').
            None => self.glyph_widths[12],
            Some(idx) => self.glyph_widths[idx.min(223)],
        }
    }

    /// Exact width measurement matching `FUN_00491b80`.
    #[must_use]
    pub fn measure(&self, text: &str) -> i32 {
        let mut total = 0i32;
        let mut count = 0usize;
        for ch in text.chars() {
            total += self.advance_of(ch) + self.kerning;
            count += 1;
        }
        if count > 0 {
            total -= self.kerning;
        }
        total.max(0)
    }

    #[must_use]
    pub const fn line_height(&self) -> i32 {
        self.line_height
    }

    /// Word-wraps `text` cleanly to fit within `max_width` pixels.
    #[must_use]
    pub fn wrap_lines(&self, text: &str, max_width: i32) -> Vec<String> {
        if max_width <= 0 || text.is_empty() {
            return vec![String::new()];
        }
        let mut lines = Vec::new();
        for paragraph in text.split('\n') {
            let mut cur = String::new();
            for word in paragraph.split_whitespace() {
                let candidate = if cur.is_empty() {
                    word.to_owned()
                } else {
                    format!("{cur} {word}")
                };
                if !cur.is_empty() && self.measure(&candidate) > max_width {
                    lines.push(cur);
                    cur = word.to_owned();
                } else {
                    cur = candidate;
                }
            }
            lines.push(cur);
        }
        if lines.is_empty() {
            lines.push(String::new());
        }
        lines
    }

    /// Renders tinted text matching `FUN_00492e30` (preserving black outlines & AA shades).
    pub fn draw(
        &self,
        fb: &mut FrameBuffer,
        mut x: i32,
        y: i32,
        rgb: [u8; 3],
        align: TextAlign,
        text: &str,
    ) {
        match align {
            TextAlign::Left => {}
            TextAlign::Center => x -= self.measure(text) / 2,
            TextAlign::Right => x -= self.measure(text),
        }

        let bw = self.bitmap.width;
        let bh = self.bitmap.height;
        for ch in text.chars() {
            let Some(gi) = Self::glyph_index(ch) else {
                x += self.glyph_widths[12] + self.kerning;
                continue;
            };
            let gi = gi.min(223);
            let gx = ((gi % self.chars_per_line) as u32) * self.cell_w;
            let gy = ((gi / self.chars_per_line) as u32) * self.cell_h;
            for row in 0..self.cell_h {
                let py = y + row as i32;
                if py < 0 || py >= fb.height as i32 {
                    continue;
                }
                let sy = gy + row;
                if sy >= bh {
                    continue;
                }
                for col in 0..self.cell_w {
                    let px = x + col as i32;
                    if px < 0 || px >= fb.width as i32 {
                        continue;
                    }
                    let sx = gx + col;
                    if sx >= bw {
                        continue;
                    }
                    let idx = ((sy * bw + sx) * 4) as usize;
                    let a = self.bitmap.rgba[idx + 3];
                    if a == 0 {
                        continue;
                    }
                    let tr = ((self.bitmap.rgba[idx] as u16 * rgb[0] as u16) / 255) as u8;
                    let tg = ((self.bitmap.rgba[idx + 1] as u16 * rgb[1] as u16) / 255) as u8;
                    let tb = ((self.bitmap.rgba[idx + 2] as u16 * rgb[2] as u16) / 255) as u8;
                    fb.set_px(px, py, [tr, tg, tb, a]);
                }
            }
            x += self.glyph_widths[gi] + self.kerning;
        }
    }
}

/// Complete set of 4 bitmap fonts initialized per `7.72/Tibia.exe` `FUN_00492c30`:
/// - Font 1 -> `pic[2]` (32/line, `8x16`, kerning `+1`, line_h `12`)
/// - Font 2 -> `pic[4]` (32/line, `16x16`, kerning `-1`, line_h `15`) — 1px outlined world text
/// - Font 3 -> `pic[5]` (32/line, `8x8`, kerning `0`, line_h `10`) — compact UI labels
/// - Font 4 -> `pic[7]` (32/line, `8x16`, kerning `+1`, line_h `14`) — crisp console/UI text
#[derive(Debug, Clone)]
pub struct TibiaFontSet {
    fonts: [TibiaFont; 4],
}

impl TibiaFontSet {
    #[must_use]
    pub fn from_assets(assets: &dyn AssetProvider) -> Option<Self> {
        let f1 = TibiaFont::from_bitmap(assets.load_pic(2).ok()?, 32, 8, 16, 1, 12);
        let f2 = TibiaFont::from_bitmap(assets.load_pic(4).ok()?, 32, 16, 16, -1, 15);
        let f3 = TibiaFont::from_bitmap(assets.load_pic(5).ok()?, 32, 8, 8, 0, 10);
        let f4 = TibiaFont::from_bitmap(assets.load_pic(7).ok()?, 32, 8, 16, 1, 14);
        Some(Self {
            fonts: [f1, f2, f3, f4],
        })
    }

    #[must_use]
    pub fn get(&self, font_id: u8) -> &TibiaFont {
        let idx = font_id.saturating_sub(1).min(3) as usize;
        &self.fonts[idx]
    }

    #[must_use]
    pub fn measure(&self, font_id: u8, text: &str) -> i32 {
        self.get(font_id).measure(text)
    }

    #[must_use]
    pub fn line_height(&self, font_id: u8) -> i32 {
        self.get(font_id).line_height()
    }

    #[must_use]
    pub fn wrap_lines(&self, font_id: u8, text: &str, max_width: i32) -> Vec<String> {
        self.get(font_id).wrap_lines(text, max_width)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_text(
        &self,
        fb: &mut FrameBuffer,
        x: i32,
        y: i32,
        font_id: u8,
        rgb: [u8; 3],
        align: TextAlign,
        text: &str,
    ) {
        self.get(font_id).draw(fb, x, y, rgb, align, text);
    }
}

/// Parsed token from `CFormattedText` markup (`12_dialog_framework.md` §3.6).
#[allow(dead_code)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FormattedToken {
    Text(String),
    BoldColor,
    NormalColor,
    HighlightColor,
    Font(u8),
    Hspace(i32),
    Indent(i32),
    Br(i32),
    Color216(u8),
    Skin(usize),
    Red(u8),
    Green(u8),
    Blue(u8),
}

/// One laid-out element produced by [`CFormattedText::layout`].
#[allow(dead_code)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FormattedLayoutItem {
    Text {
        x: i32,
        y: i32,
        font_id: u8,
        rgb: [u8; 3],
        text: String,
    },
    Skin {
        x: i32,
        y: i32,
        skin_id: usize,
    },
}

/// Rich-text parser and layout engine matching `CFormattedText` (`0x4563d0` + `0x466010`).
/// Supports `<B>`, `<N>`, `<H>`, `<br=N>`, `<indent=N>`, `<hspace=N>`, `<FONT=N>`,
/// `<SKIN=N>`, `<color=N>`, `<red=N>`, `<green=N>`, `<blue=N>`.
#[allow(dead_code)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CFormattedText {
    pub tokens: Vec<FormattedToken>,
}

#[allow(dead_code)]
impl CFormattedText {
    #[must_use]
    pub fn parse(input: &str) -> Self {
        let mut tokens = Vec::new();
        let mut cur = String::new();
        let mut chars = input.char_indices().peekable();

        while let Some((idx, ch)) = chars.next() {
            if ch == '<'
                && let Some(rel_end) = input[idx + 1..].find('>')
            {
                let tag = &input[idx + 1..idx + 1 + rel_end];
                if let Some(tok) = parse_markup_tag(tag) {
                    if !cur.is_empty() {
                        tokens.push(FormattedToken::Text(std::mem::take(&mut cur)));
                    }
                    tokens.push(tok);
                    let end_idx = idx + 1 + rel_end;
                    while let Some(&(ni, _)) = chars.peek() {
                        if ni <= end_idx {
                            chars.next();
                        } else {
                            break;
                        }
                    }
                    continue;
                }
            }
            cur.push(ch);
        }
        if !cur.is_empty() {
            tokens.push(FormattedToken::Text(cur));
        }
        Self { tokens }
    }

    /// Computes item positions within `max_width` using caller-supplied font metrics.
    #[must_use]
    pub fn layout(
        &self,
        default_font: u8,
        max_width: i32,
        line_height_fn: impl Fn(u8) -> i32,
        measure_fn: impl Fn(u8, &str) -> i32,
    ) -> (Vec<FormattedLayoutItem>, i32, i32) {
        let mut items = Vec::new();
        let mut cur_x = 0i32;
        let mut cur_y = 0i32;
        let mut indent = 0i32;
        let mut font_id = default_font;
        let mut rgb = [224u8, 224, 224];
        let mut used_w = 0i32;
        let mut used_h = 0i32;

        for tok in &self.tokens {
            match tok {
                FormattedToken::BoldColor => rgb = [255, 128, 128],
                FormattedToken::NormalColor => rgb = [224, 224, 224],
                FormattedToken::HighlightColor => rgb = [224, 224, 0],
                FormattedToken::Font(f) => font_id = *f,
                FormattedToken::Hspace(v) if (1..=200).contains(v) => cur_x += *v,
                FormattedToken::Indent(v) if (0..=200).contains(v) => indent = *v,
                FormattedToken::Br(v) if (1..=50).contains(v) => {
                    cur_y += *v;
                    cur_x = indent;
                }
                FormattedToken::Color216(idx) => {
                    rgb = tibia_assets::palette::palette_216_rgb(*idx);
                }
                FormattedToken::Red(r) => rgb[0] = *r,
                FormattedToken::Green(g) => rgb[1] = *g,
                FormattedToken::Blue(b) => rgb[2] = *b,
                FormattedToken::Skin(sid) => {
                    if let Some(rect) = skin_rect(*sid) {
                        items.push(FormattedLayoutItem::Skin {
                            x: cur_x,
                            y: cur_y,
                            skin_id: *sid,
                        });
                        cur_x += rect.w as i32;
                        used_w = used_w.max(cur_x);
                        used_h = used_h.max(cur_y + rect.h as i32);
                    }
                }
                FormattedToken::Text(text) => {
                    let lh = line_height_fn(font_id).max(1);
                    let mut parts = text.split('\n').peekable();
                    while let Some(part) = parts.next() {
                        if !part.is_empty() {
                            if max_width > 0 && cur_x > indent && cur_x + measure_fn(font_id, part) > max_width {
                                cur_y += lh;
                                cur_x = indent;
                            }
                            let w = measure_fn(font_id, part);
                            items.push(FormattedLayoutItem::Text {
                                x: cur_x,
                                y: cur_y,
                                font_id,
                                rgb,
                                text: part.to_owned(),
                            });
                            cur_x = (cur_x + w).max(indent);
                            used_w = used_w.max(cur_x);
                            used_h = used_h.max(cur_y + lh);
                        }
                        if parts.peek().is_some() {
                            cur_y += lh;
                            cur_x = indent;
                        }
                    }
                }
                _ => {}
            }
        }

        (items, used_w, used_h)
    }
}

fn parse_markup_tag(raw: &str) -> Option<FormattedToken> {
    let trimmed = raw.trim();
    if trimmed.eq_ignore_ascii_case("b") {
        return Some(FormattedToken::BoldColor);
    }
    if trimmed.eq_ignore_ascii_case("n") {
        return Some(FormattedToken::NormalColor);
    }
    if trimmed.eq_ignore_ascii_case("h") {
        return Some(FormattedToken::HighlightColor);
    }
    let (name, val) = trimmed.split_once('=')?;
    let val_num: i32 = val.trim().parse().ok()?;
    match name.trim().to_ascii_lowercase().as_str() {
        "font" => Some(FormattedToken::Font(val_num.clamp(1, 4) as u8)),
        "hspace" => Some(FormattedToken::Hspace(val_num)),
        "indent" => Some(FormattedToken::Indent(val_num)),
        "br" => Some(FormattedToken::Br(val_num)),
        "color" => Some(FormattedToken::Color216(val_num.clamp(0, 215) as u8)),
        "skin" => (0..=261).contains(&val_num).then_some(FormattedToken::Skin(val_num as usize)),
        "red" => Some(FormattedToken::Red(val_num.clamp(0, 255) as u8)),
        "green" => Some(FormattedToken::Green(val_num.clamp(0, 255) as u8)),
        "blue" => Some(FormattedToken::Blue(val_num.clamp(0, 255) as u8)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use tibia_assets::{ClassicAssetPack, DatSchema, SprFormat};

    #[test]
    fn skin_rect_has_261_valid_entries_and_152_is_none() {
        let mut valid_count = 0usize;
        for id in 0..=261 {
            if id == 152 {
                assert!(skin_rect(id).is_none(), "skin 152 must remain None");
            } else {
                assert!(skin_rect(id).is_some(), "missing skin_rect({id})");
                valid_count += 1;
            }
        }
        assert_eq!(valid_count, 261);
        assert!(skin_rect(262).is_none());
        assert_eq!(skin_rect(0), Some(sr(0, 0, 0, 0)));
        assert_eq!(skin_rect(1), Some(sr(290, 12, 11, 19)));
        assert_eq!(skin_rect(42), Some(sr(258, 101, 13, 13)));
        assert_eq!(skin_rect(193), Some(sr(290, 98, 16, 16)));
        assert_eq!(skin_rect(261), Some(sr(180, 75, 6, 11)));
    }

    #[test]
    fn formatted_text_parses_and_lays_out_tags() {
        let parsed = CFormattedText::parse(
            "<B>Title<N><br=6><indent=10><hspace=4><H>Hi<FONT=3><SKIN=65>",
        );
        assert_eq!(
            parsed.tokens,
            vec![
                FormattedToken::BoldColor,
                FormattedToken::Text("Title".to_owned()),
                FormattedToken::NormalColor,
                FormattedToken::Br(6),
                FormattedToken::Indent(10),
                FormattedToken::Hspace(4),
                FormattedToken::HighlightColor,
                FormattedToken::Text("Hi".to_owned()),
                FormattedToken::Font(3),
                FormattedToken::Skin(65),
            ]
        );
        let (items, w, h) = parsed.layout(4, 200, |_| 12, |_, s| (s.len() as i32) * 6);
        assert_eq!(items.len(), 3);
        assert!(matches!(
            &items[0],
            FormattedLayoutItem::Text {
                x: 0,
                y: 0,
                rgb: [255, 128, 128],
                text,
                ..
            } if text == "Title"
        ));
        assert!(matches!(
            &items[1],
            FormattedLayoutItem::Text {
                x: 4,
                y: 6,
                rgb: [224, 224, 0],
                text,
                ..
            } if text == "Hi"
        ));
        assert!(matches!(
            &items[2],
            FormattedLayoutItem::Skin {
                x: 16,
                y: 6,
                skin_id: 65,
            }
        ));
        assert!(w >= 16 + 43);
        assert!(h >= 6 + 43);
    }

    #[test]
    fn synthetic_font_scans_rightmost_alpha_and_uses_comma_space_width() {
        let mut bmp = SpriteBitmap::transparent(32 * 8, 16);
        // Glyph 1 ('!'): pixel at x=2 -> width 3
        bmp.set_pixel(8 + 2, 3, [255, 255, 255, 255]);
        // Glyph 12 (','): pixel at x=4 -> width 5 (used for space)
        bmp.set_pixel(12 * 8 + 4, 10, [255, 255, 255, 255]);

        let font = TibiaFont::from_bitmap(bmp, 32, 8, 16, 1, 12);
        assert_eq!(font.glyph_widths[1], 3);
        assert_eq!(font.glyph_widths[12], 5);
        // "! !" = 3 + (1) + 5 + (1) + 3 = 13
        assert_eq!(font.measure("! !"), 13);
        assert_eq!(font.line_height(), 12);
    }

    #[test]
    #[ignore = "requires extracted Tibia 7.72 assets in reference/extracted/7.72"]
    fn loads_real_772_pic_skin_and_fonts() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../reference/extracted/7.72");
        let pack = ClassicAssetPack::from_dir(dir, DatSchema::Classic755To772, SprFormat::ClassicU16)
            .expect("load 7.72 pack");
        assert!(TibiaSkinAtlas::from_assets(&pack).is_some());
        let fonts = TibiaFontSet::from_assets(&pack).expect("load 4 fonts");
        assert!(fonts.measure(2, "Guide Alaric says:") > 40);
        assert!(fonts.measure(4, "Knight Demo") > 30);
    }
}
