use tibia_assets::SpriteBitmap;
use tibia_assets::palette::recolor_channel;
use tibia_protocol::Outfit;

/// Converts a classic Tibia 7.72 outfit color index (`0..=132`, 7 rows x 19 cols) to RGB8.
/// Delegates to [`tibia_assets::palette::outfit_color_rgb`] (`f64`, `PC=53`, `1.0/7.0`,
/// `0.667_f64`, `_ftol2` truncation toward zero).
#[must_use]
pub fn outfit_color_rgb(color: u8) -> [u8; 3] {
    tibia_assets::palette::outfit_color_rgb(color)
}

/// Applies Tibia's outfit color mask (`layer 1`) onto a base outfit sprite (`layer 0`).
/// Uses integer shift `(base * tint) >> 8` via [`tibia_assets::palette::recolor_channel`],
/// matching `SurfaceDX9::uploadOutfitBitmap` (`0x4f2040`) and `SurfaceGL` (`0x4fbbb0`).
/// - Yellow `(255, 255, 0)` -> head
/// - Red    `(255,   0, 0)` -> body
/// - Green  `(  0, 255, 0)` -> legs
/// - Blue   `(  0,   0, 255)` -> feet
#[must_use]
pub fn compose_outfit_sprite(base: &SpriteBitmap, mask: &SpriteBitmap, outfit: Outfit) -> SpriteBitmap {
    let mut out = base.clone();
    if base.width != mask.width || base.height != mask.height {
        return out;
    }
    let head = outfit_color_rgb(outfit.head);
    let body = outfit_color_rgb(outfit.body);
    let legs = outfit_color_rgb(outfit.legs);
    let feet = outfit_color_rgb(outfit.feet);

    for i in (0..out.rgba.len()).step_by(4) {
        if out.rgba[i + 3] == 0 || mask.rgba[i + 3] == 0 {
            continue;
        }
        let mr = mask.rgba[i];
        let mg = mask.rgba[i + 1];
        let mb = mask.rgba[i + 2];
        let tint = if mr > 200 && mg > 200 && mb < 50 {
            Some(head)
        } else if mr > 200 && mg < 50 && mb < 50 {
            Some(body)
        } else if mr < 50 && mg > 200 && mb < 50 {
            Some(legs)
        } else if mr < 50 && mg < 50 && mb > 200 {
            Some(feet)
        } else {
            None
        };
        if let Some(t) = tint {
            out.rgba[i] = recolor_channel(out.rgba[i], t[0]);
            out.rgba[i + 1] = recolor_channel(out.rgba[i + 1], t[1]);
            out.rgba[i + 2] = recolor_channel(out.rgba[i + 2], t[2]);
        }
    }
    out
}

/// Returns the health bar color matching classic Tibia thresholds.
#[must_use]
pub fn health_bar_rgb(percent: u8) -> [u8; 3] {
    match percent {
        92..=100 => [0, 192, 0],
        60..=91 => [96, 192, 96],
        30..=59 => [192, 192, 0],
        10..=29 => [192, 48, 48],
        _ => [96, 0, 0],
    }
}

/// Minimal 5x7 ASCII glyph bitmap (MSB = leftmost column).
#[must_use]
pub fn glyph_5x7(ch: char) -> [u8; 7] {
    match ch.to_ascii_uppercase() {
        'A' => [0b01110, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
        'B' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10001, 0b10001, 0b11110],
        'C' => [0b01110, 0b10001, 0b10000, 0b10000, 0b10000, 0b10001, 0b01110],
        'D' => [0b11110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b11110],
        'E' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b11111],
        'F' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b10000],
        'G' => [0b01110, 0b10001, 0b10000, 0b10111, 0b10001, 0b10001, 0b01110],
        'H' => [0b10001, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
        'I' => [0b01110, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        'J' => [0b00111, 0b00010, 0b00010, 0b00010, 0b10010, 0b10010, 0b01100],
        'K' => [0b10001, 0b10010, 0b10100, 0b11000, 0b10100, 0b10010, 0b10001],
        'L' => [0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b11111],
        'M' => [0b10001, 0b11011, 0b10101, 0b10101, 0b10001, 0b10001, 0b10001],
        'N' => [0b10001, 0b11001, 0b10101, 0b10011, 0b10001, 0b10001, 0b10001],
        'O' => [0b01110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
        'P' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10000, 0b10000, 0b10000],
        'Q' => [0b01110, 0b10001, 0b10001, 0b10001, 0b10101, 0b10010, 0b01101],
        'R' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10100, 0b10010, 0b10001],
        'S' => [0b01111, 0b10000, 0b10000, 0b01110, 0b00001, 0b00001, 0b11110],
        'T' => [0b11111, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100],
        'U' => [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
        'V' => [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01010, 0b00100],
        'W' => [0b10001, 0b10001, 0b10001, 0b10101, 0b10101, 0b11011, 0b10001],
        'X' => [0b10001, 0b10001, 0b01010, 0b00100, 0b01010, 0b10001, 0b10001],
        'Y' => [0b10001, 0b10001, 0b01010, 0b00100, 0b00100, 0b00100, 0b00100],
        'Z' => [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b10000, 0b11111],
        '0' => [0b01110, 0b10011, 0b10101, 0b10101, 0b11001, 0b10001, 0b01110],
        '1' => [0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        '2' => [0b01110, 0b10001, 0b00001, 0b00110, 0b01000, 0b10000, 0b11111],
        '3' => [0b11110, 0b00001, 0b00001, 0b01110, 0b00001, 0b00001, 0b11110],
        '4' => [0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010],
        '5' => [0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110],
        '6' => [0b01110, 0b10000, 0b11110, 0b10001, 0b10001, 0b10001, 0b01110],
        '7' => [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000],
        '8' => [0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110],
        '9' => [0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00010, 0b01100],
        ':' => [0b00000, 0b00100, 0b00100, 0b00000, 0b00100, 0b00100, 0b00000],
        '.' => [0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b01100, 0b01100],
        ',' => [0b00000, 0b00000, 0b00000, 0b00000, 0b00100, 0b00100, 0b01000],
        '!' => [0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00000, 0b00100],
        '?' => [0b01110, 0b10001, 0b00010, 0b00100, 0b00100, 0b00000, 0b00100],
        '-' => [0b00000, 0b00000, 0b00000, 0b11111, 0b00000, 0b00000, 0b00000],
        '+' => [0b00000, 0b00100, 0b00100, 0b11111, 0b00100, 0b00100, 0b00000],
        '/' => [0b00001, 0b00010, 0b00010, 0b00100, 0b01000, 0b01000, 0b10000],
        '(' => [0b00010, 0b00100, 0b01000, 0b01000, 0b01000, 0b00100, 0b00010],
        ')' => [0b01000, 0b00100, 0b00010, 0b00010, 0b00010, 0b00100, 0b01000],
        '[' => [0b01110, 0b01000, 0b01000, 0b01000, 0b01000, 0b01000, 0b01110],
        ']' => [0b01110, 0b00010, 0b00010, 0b00010, 0b00010, 0b00010, 0b01110],
        '%' => [0b11001, 0b11010, 0b00010, 0b00100, 0b01000, 0b01011, 0b10011],
        '#' => [0b01010, 0b11111, 0b01010, 0b01010, 0b11111, 0b01010, 0b00000],
        '_' => [0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b11111],
        _ => [0; 7],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gray_column_matches_772_rdata_table() {
        // 15_tabelas_rdata_e_globais.md §3.2 (col 0, I = 1.0 - row * (1.0/7.0), _ftol2)
        let expected: &[(u8, [u8; 3])] = &[
            (0, [255, 255, 255]),   // #FFFFFF
            (19, [218, 218, 218]),  // #DADADA
            (38, [182, 182, 182]),  // #B6B6B6
            (57, [145, 145, 145]),  // #919191
            (76, [109, 109, 109]),  // #6D6D6D
            (95, [72, 72, 72]),     // #484848
            (114, [36, 36, 36]),    // #242424
        ];
        for &(idx, rgb) in expected {
            assert_eq!(outfit_color_rgb(idx), rgb, "gray index {idx}");
        }
        assert_eq!(outfit_color_rgb(133), [255, 255, 255]);
        assert_eq!(outfit_color_rgb(255), [255, 255, 255]);
    }

    #[test]
    fn chromatic_boundary_colors_match_pc53_ftol2() {
        // 15_tabelas_rdata_e_globais.md §3.1/§3.2 boundary indices
        let expected: &[(u8, [u8; 3])] = &[
            (15, [255, 191, 255]),  // #FFBFFF
            (58, [191, 106, 63]),   // #BF6A3F (row 3, S = 0.667 exact)
            (77, [255, 85, 0]),     // #FF5500
            (78, [255, 170, 0]),    // #FFAA00
            (81, [84, 255, 0]),     // #54FF00
            (83, [0, 255, 84]),     // #00FF54
            (84, [0, 255, 170]),    // #00FFAA
            (86, [0, 169, 255]),    // #00A9FF
            (90, [169, 0, 255]),    // #A900FF
            (91, [254, 0, 255]),    // #FE00FF
            (94, [255, 0, 0]),      // #FF0000
            (116, [127, 85, 0]),    // #7F5500
            (122, [0, 127, 85]),    // #007F55
            (124, [0, 84, 127]),    // #00547F
            (128, [84, 0, 127]),    // #54007F
            (132, [127, 0, 0]),     // #7F0000
        ];
        for &(idx, rgb) in expected {
            assert_eq!(outfit_color_rgb(idx), rgb, "chromatic index {idx}");
        }
    }

    #[test]
    fn recolor_channel_and_compose_use_shift_8_not_div_255() {
        // (255 * 255) >> 8 == 254 (whereas / 255 would be 255)
        assert_eq!(recolor_channel(255, 255), 254);
        assert_eq!(recolor_channel(200, 128), 100);
        assert_eq!(recolor_channel(0, 255), 0);

        let mut base = SpriteBitmap::transparent(2, 1);
        base.set_pixel(0, 0, [255, 255, 255, 255]);
        base.set_pixel(1, 0, [100, 100, 100, 255]);

        let mut mask = SpriteBitmap::transparent(2, 1);
        mask.set_pixel(0, 0, [255, 255, 0, 255]); // head
        mask.set_pixel(1, 0, [255, 0, 0, 255]);   // body

        let outfit = Outfit {
            look_type: 128,
            head: 0,  // #FFFFFF (255, 255, 255)
            body: 94, // #FF0000 (255, 0, 0)
            legs: 0,
            feet: 0,
            addons: 0,
            look_type_ex: 0,
        };
        let composed = compose_outfit_sprite(&base, &mask, outfit);
        assert_eq!(&composed.rgba[0..4], &[254, 254, 254, 255]);
        assert_eq!(&composed.rgba[4..8], &[99, 0, 0, 255]);
    }
}
