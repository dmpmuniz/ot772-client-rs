//! Canonical Tibia 7.72 color palettes and outfit recoloring math.
//!
//! Matches `Tibia.exe` 7.72 IEEE 754 `double` (`f64`, x87 `PC=53`) behavior:
//! - Outfit 133-color HSI->RGB palette (`0x00509280` / `0x00509080`)
//! - 6x6x6 RGB cube (216 colors) used for light and automap (`0x00425950`)
//! - Integer channel recolor `(tint * lum) >> 8`

/// Converts a 7.72 outfit palette index (`0..=132`) to RGB using `f64` (`PC=53`)
/// arithmetic and `_ftol2` truncation toward zero, matching `0x00509280` / `0x00509080`.
///
/// Indices `>= 133` wrap/clamp to `0` (`#FFFFFF`), matching `cmp eax, 0x85; jl; xor eax, eax`.
#[must_use]
pub fn outfit_color_rgb(color: u8) -> [u8; 3] {
    let idx = if color >= 133 { 0 } else { color };
    let row = idx / 19;
    let col = idx % 19;

    // Constants from .rdata (0x00573f00..0x00573f50):
    const INV_7: f64 = 1.0_f64 / 7.0_f64; // 0x00573f50: 0.14285714285714285
    const INV_18: f64 = 1.0_f64 / 18.0_f64; // 0x00573f48: 0.05555555555555555
    const S_ROW3: f64 = 0.667_f64; // 0x00573f30: exact 0.667, NOT 2.0/3.0
    const INV_6: f64 = 1.0_f64 / 6.0_f64; // 0x00573f20
    const TWO_SIXTHS: f64 = 2.0_f64 / 6.0_f64; // 0x00573f10
    const HALF: f64 = 0.5_f64; // 0x0056f478
    const FOUR_SIXTHS: f64 = 4.0_f64 / 6.0_f64; // 0x00573f08
    const FIVE_SIXTHS: f64 = 5.0_f64 / 6.0_f64; // 0x00573f00

    let (h, s, i) = if col == 0 {
        (0.0_f64, 0.0_f64, 1.0_f64 - (row as f64) * INV_7)
    } else {
        let h = (col as f64) * INV_18;
        let (s, i) = match row {
            0 => (0.25_f64, 1.0_f64),
            1 => (0.25_f64, 0.75_f64),
            2 => (0.5_f64, 0.75_f64),
            3 => (S_ROW3, 0.75_f64),
            4 => (1.0_f64, 1.0_f64),
            5 => (1.0_f64, 0.75_f64),
            _ => (1.0_f64, 0.5_f64),
        };
        (h, s, i)
    };

    let (r, g, b) = if i == 0.0_f64 {
        (0.0_f64, 0.0_f64, 0.0_f64)
    } else if s == 0.0_f64 {
        (i, i, i)
    } else {
        let c = (1.0_f64 - s) * i;
        if h < INV_6 {
            (i, ((i - c) * h) * 6.0_f64 + c, c)
        } else if h < TWO_SIXTHS {
            (i - ((i - c) * (h - INV_6)) * 6.0_f64, i, c)
        } else if h < HALF {
            (c, i, ((i - c) * (h - TWO_SIXTHS)) * 6.0_f64 + c)
        } else if h < FOUR_SIXTHS {
            (c, i - ((i - c) * (h - HALF)) * 6.0_f64, i)
        } else if h < FIVE_SIXTHS {
            (((i - c) * (h - FOUR_SIXTHS)) * 6.0_f64 + c, c, i)
        } else {
            (i, c, i - ((i - c) * (h - FIVE_SIXTHS)) * 6.0_f64)
        }
    };

    // `_ftol2` truncates toward zero (Rust `as u8`), NOT `.round()`.
    [
        (r.clamp(0.0_f64, 1.0_f64) * 255.0_f64) as u8,
        (g.clamp(0.0_f64, 1.0_f64) * 255.0_f64) as u8,
        (b.clamp(0.0_f64, 1.0_f64) * 255.0_f64) as u8,
    ]
}

/// Applies outfit mask recoloring to a single RGB channel using integer shift
/// `(tint * base_lum) >> 8`.
#[must_use]
pub const fn recolor_channel(base_lum: u8, tint: u8) -> u8 {
    (((tint as u16) * (base_lum as u16)) >> 8) as u8
}

/// Converts a 6x6x6 RGB cube palette index (`0..=215`) to RGB, matching `0x00425950`.
#[must_use]
pub const fn palette_216_rgb(color: u8) -> [u8; 3] {
    let idx = color as u16;
    let r = (idx / 36) * 51;
    let g = ((idx / 6) % 6) * 51;
    let b = (idx % 6) * 51;
    [r as u8, g as u8, b as u8]
}
