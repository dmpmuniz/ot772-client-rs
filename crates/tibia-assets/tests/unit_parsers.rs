use tibia_assets::{
    AssetError, AssetProvider, ClassicAssetPack, DatFile, DatSchema, OverlayAssetProvider, PicFile,
    SprFile, SprFormat, SpriteBitmap, SpriteId, SpriteLayout, ThingCategory, ThingFlags, ThingId,
    ThingType,
};

fn push_minimal_layout(buf: &mut Vec<u8>, spr_id: u32, extended: bool) {
    // 1x1, 1 layer, 1x1x1 pattern, 1 anim
    buf.extend_from_slice(&[1, 1, 1, 1, 1, 1, 1]);
    if extended {
        buf.extend_from_slice(&spr_id.to_le_bytes());
    } else {
        buf.extend_from_slice(&(spr_id as u16).to_le_bytes());
    }
}

fn build_synthetic_dat(schema: DatSchema) -> Vec<u8> {
    let mut b = Vec::new();
    let sig: u32 = match schema {
        DatSchema::Classic755To772 => 0x439D_5A33,
        DatSchema::Classic780To854 => 0x44CE_4743,
    };
    b.extend_from_slice(&sig.to_le_bytes());
    b.extend_from_slice(&100u16.to_le_bytes()); // max_item_id (1 item: id 100)
    b.extend_from_slice(&1u16.to_le_bytes()); // max_outfit_id
    b.extend_from_slice(&1u16.to_le_bytes()); // max_effect_id
    b.extend_from_slice(&1u16.to_le_bytes()); // max_missile_id

    // Item 100
    b.push(0x00);
    b.extend_from_slice(&120u16.to_le_bytes()); // ground speed
    if schema == DatSchema::Classic780To854 {
        b.push(0x08); // HasCharges (inserted in 7.80)
        b.push(0x09); // Writable (shifted +1)
        b.extend_from_slice(&256u16.to_le_bytes());
        b.push(0x16); // Light (shifted +1)
        b.extend_from_slice(&5u16.to_le_bytes());
        b.extend_from_slice(&215u16.to_le_bytes());
        b.push(0x19); // Offset (shifted +1)
        b.extend_from_slice(&4u16.to_le_bytes());
        b.extend_from_slice(&8u16.to_le_bytes());
        b.push(0x1A); // Elevation (shifted +1)
        b.extend_from_slice(&16u16.to_le_bytes());
        b.push(0x1D); // MinimapColor (shifted +1)
        b.extend_from_slice(&129u16.to_le_bytes());
        b.push(0x1F); // FullGround (shifted +1)
    } else {
        b.push(0x08); // Writable
        b.extend_from_slice(&256u16.to_le_bytes());
        b.push(0x15); // Light
        b.extend_from_slice(&5u16.to_le_bytes());
        b.extend_from_slice(&215u16.to_le_bytes());
        b.push(0x18); // Offset
        b.extend_from_slice(&4u16.to_le_bytes());
        b.extend_from_slice(&8u16.to_le_bytes());
        b.push(0x19); // Elevation
        b.extend_from_slice(&16u16.to_le_bytes());
        b.push(0x1C); // MinimapColor
        b.extend_from_slice(&129u16.to_le_bytes());
        b.push(0x1E); // FullGround
    }
    b.push(0xFF);
    // 2x1 sprite with exact_size = 28
    b.extend_from_slice(&[2, 1, 28, 1, 1, 1, 1, 1]);
    b.extend_from_slice(&10u16.to_le_bytes());
    b.extend_from_slice(&11u16.to_le_bytes());

    // Outfit 1, Effect 1, Missile 1
    for spr_id in [20u32, 30, 40] {
        b.push(0xFF);
        push_minimal_layout(&mut b, spr_id, false);
    }
    b
}

#[test]
fn dat_parses_772_and_780_schemas() {
    for schema in [DatSchema::Classic755To772, DatSchema::Classic780To854] {
        let bytes = build_synthetic_dat(schema);
        let dat = DatFile::from_bytes(&bytes, schema).expect("valid synthetic dat");
        let item = dat.get(ThingCategory::Item, ThingId(100)).unwrap();
        assert_eq!(item.flags.ground_speed, Some(120));
        assert_eq!(
            item.flags.has_charges,
            schema == DatSchema::Classic780To854
        );
        assert_eq!(item.flags.writable_max_len, Some(256));
        assert_eq!(item.flags.light.unwrap().intensity, 5);
        assert_eq!(item.flags.light.unwrap().color, 215);
        assert_eq!(item.flags.offset.unwrap().x, 4);
        assert_eq!(item.flags.offset.unwrap().y, 8);
        assert_eq!(item.flags.elevation, Some(16));
        assert_eq!(item.flags.minimap_color, Some(129));
        assert!(item.flags.full_ground);
        assert_eq!(item.layout.exact_size, 28);
        assert_eq!(
            item.layout.sprite_at(1, 0, 0, 0, 0, 0, 0),
            Some(SpriteId(11))
        );
    }
}

#[test]
fn dat_rejects_trailing_bytes() {
    let mut bytes = build_synthetic_dat(DatSchema::Classic755To772);
    bytes.push(0x00);
    let err = DatFile::from_bytes(&bytes, DatSchema::Classic755To772).unwrap_err();
    assert!(matches!(err, AssetError::TrailingBytes { trailing: 1, .. }));
}

#[test]
fn spr_decodes_classic_and_extended_rle() {
    for format in [SprFormat::ClassicU16, SprFormat::ExtendedU32] {
        let mut raw = Vec::new();
        raw.extend_from_slice(&0x4398_52BEu32.to_le_bytes());
        match format {
            SprFormat::ClassicU16 => raw.extend_from_slice(&2u16.to_le_bytes()),
            SprFormat::ExtendedU32 => raw.extend_from_slice(&2u32.to_le_bytes()),
        }
        let header_end = raw.len();
        raw.extend_from_slice(&[0u8; 8]); // two u32 offsets

        // Sprite 1 is empty (offset 0). Sprite 2 starts right after offset table.
        let spr2_off = raw.len() as u32;
        raw[header_end + 4..header_end + 8].copy_from_slice(&spr2_off.to_le_bytes());

        // Legacy RGB header (non-magenta to verify we do not depend on colorkey)
        raw.extend_from_slice(&[0, 255, 255]);
        // RLE: 33 transparent (row 1, col 1), 2 colored pixels (R, G)
        let rle = [
            33u16.to_le_bytes().as_slice(),
            2u16.to_le_bytes().as_slice(),
            &[200, 10, 20, 30, 210, 40],
        ]
        .concat();
        raw.extend_from_slice(&(rle.len() as u16).to_le_bytes());
        raw.extend_from_slice(&rle);

        let spr = SprFile::from_bytes(raw, format).expect("valid synthetic spr");
        let empty = spr.decode_sprite(SpriteId(1)).unwrap();
        assert_eq!(empty.get_pixel(0, 0), Some([0, 0, 0, 0]));

        let bmp = spr.decode_sprite(SpriteId(2)).unwrap();
        assert_eq!(bmp.get_pixel(0, 1), Some([0, 0, 0, 0]));
        assert_eq!(bmp.get_pixel(1, 1), Some([200, 10, 20, 255]));
        assert_eq!(bmp.get_pixel(2, 1), Some([30, 210, 40, 255]));
        assert_eq!(bmp.get_pixel(3, 1), Some([0, 0, 0, 0]));
    }
}

#[test]
fn spr_rejects_rle_pixel_overrun() {
    let mut raw = Vec::new();
    raw.extend_from_slice(&0x1234_5678u32.to_le_bytes());
    raw.extend_from_slice(&1u16.to_le_bytes());
    raw.extend_from_slice(&10u32.to_le_bytes()); // offset immediately after table
    raw.extend_from_slice(&[255, 0, 255]);
    // 1024 transparent + 1 colored = 1025 (> 1024)
    let rle = [
        1024u16.to_le_bytes().as_slice(),
        1u16.to_le_bytes().as_slice(),
        &[1, 2, 3],
    ]
    .concat();
    raw.extend_from_slice(&(rle.len() as u16).to_le_bytes());
    raw.extend_from_slice(&rle);

    let spr = SprFile::from_bytes(raw, SprFormat::ClassicU16).unwrap();
    let err = spr.decode_sprite(SpriteId(1)).unwrap_err();
    assert!(matches!(err, AssetError::InvalidSpriteRle { .. }));
}

#[test]
fn pic_assembles_multi_block_image() {
    let mut raw = Vec::new();
    raw.extend_from_slice(&0x4450_C8D8u32.to_le_bytes());
    raw.extend_from_slice(&1u16.to_le_bytes()); // 1 image
    raw.extend_from_slice(&[2, 1, 0, 0, 255]); // 2x1 blocks (64x32 px)
    let off_pos = raw.len();
    raw.extend_from_slice(&[0u8; 8]); // two u32 block offsets

    let b0_off = raw.len() as u32;
    let rle0 = [0u16.to_le_bytes().as_slice(), 1u16.to_le_bytes().as_slice(), &[10, 20, 30]].concat();
    raw.extend_from_slice(&(rle0.len() as u16).to_le_bytes());
    raw.extend_from_slice(&rle0);

    let b1_off = raw.len() as u32;
    let rle1 = [0u16.to_le_bytes().as_slice(), 1u16.to_le_bytes().as_slice(), &[40, 50, 60]].concat();
    raw.extend_from_slice(&(rle1.len() as u16).to_le_bytes());
    raw.extend_from_slice(&rle1);

    raw[off_pos..off_pos + 4].copy_from_slice(&b0_off.to_le_bytes());
    raw[off_pos + 4..off_pos + 8].copy_from_slice(&b1_off.to_le_bytes());

    let pic = PicFile::from_bytes(raw).expect("valid synthetic pic");
    let bmp = pic.decode_image(0).unwrap();
    assert_eq!((bmp.width, bmp.height), (64, 32));
    assert_eq!(bmp.get_pixel(0, 0), Some([10, 20, 30, 255]));
    assert_eq!(bmp.get_pixel(32, 0), Some([40, 50, 60, 255]));
}

struct DummyBaseProvider;

impl AssetProvider for DummyBaseProvider {
    fn tile_size_px(&self) -> u32 {
        32
    }

    fn thing(&self, _category: ThingCategory, _id: ThingId) -> Option<&ThingType> {
        None
    }

    fn load_sprite(&self, id: SpriteId) -> Result<SpriteBitmap, AssetError> {
        let mut bmp = SpriteBitmap::transparent(32, 32);
        bmp.set_pixel(0, 0, [id.0 as u8, 1, 2, 255]);
        Ok(bmp)
    }

    fn load_pic(&self, _index: usize) -> Result<SpriteBitmap, AssetError> {
        Ok(SpriteBitmap::transparent(32, 32))
    }
}

#[test]
fn overlay_provider_supports_hd_overrides_with_base_fallback() {
    let mut overlay = OverlayAssetProvider::new(DummyBaseProvider);
    overlay.set_tile_size_px(64);
    let mut hd = SpriteBitmap::transparent(64, 64);
    hd.set_pixel(63, 63, [255, 128, 0, 255]);
    overlay.override_sprite(SpriteId(7), hd);

    let custom_thing = ThingType {
        category: ThingCategory::Item,
        id: ThingId(100),
        flags: ThingFlags {
            ground_speed: Some(150),
            ..Default::default()
        },
        layout: SpriteLayout {
            width: 1,
            height: 1,
            exact_size: 64,
            layers: 1,
            pattern_x: 1,
            pattern_y: 1,
            pattern_z: 1,
            animation_phases: 1,
            sprites: vec![SpriteId(7)],
        },
    };
    overlay.override_thing(custom_thing);

    assert_eq!(overlay.tile_size_px(), 64);
    let overridden = overlay.load_sprite(SpriteId(7)).unwrap();
    assert_eq!((overridden.width, overridden.height), (64, 64));
    assert_eq!(overridden.get_pixel(63, 63), Some([255, 128, 0, 255]));

    let fallback = overlay.load_sprite(SpriteId(9)).unwrap();
    assert_eq!((fallback.width, fallback.height), (32, 32));
    assert_eq!(fallback.get_pixel(0, 0), Some([9, 1, 2, 255]));

    assert_eq!(
        overlay
            .thing(ThingCategory::Item, ThingId(100))
            .unwrap()
            .flags
            .ground_speed,
        Some(150)
    );
    assert!(overlay.thing(ThingCategory::Item, ThingId(101)).is_none());
}

#[test]
fn hd_pack_loader_reads_manifest_and_png_sprite_override() {
    use std::fs::{self, File};
    use std::io::BufWriter;
    use tibia_assets::load_hd_overlay;

    let tmp = std::env::temp_dir().join(format!("tibia_hd_pack_test_{}", std::process::id()));
    let sprites_dir = tmp.join("sprites");
    fs::create_dir_all(&sprites_dir).unwrap();
    fs::write(
        tmp.join("pack.toml"),
        "name = \"AoE2 Style Test\"\ntile_size = 64\n",
    )
    .unwrap();

    // Write a 64x64 RGBA PNG override for sprite 100.
    let png_path = sprites_dir.join("100.png");
    let file = File::create(&png_path).unwrap();
    let mut enc = png::Encoder::new(BufWriter::new(file), 64, 64);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut writer = enc.write_header().unwrap();
    let mut pixels = vec![0u8; 64 * 64 * 4];
    pixels[0..4].copy_from_slice(&[20, 180, 90, 255]);
    writer.write_image_data(&pixels).unwrap();
    drop(writer);

    let (overlay, manifest) = load_hd_overlay(DummyBaseProvider, &tmp).unwrap();
    assert_eq!(manifest.name, "AoE2 Style Test");
    assert_eq!(manifest.tile_size_px, 64);
    assert_eq!(overlay.tile_size_px(), 64);

    let hd = overlay.load_sprite(SpriteId(100)).unwrap();
    assert_eq!((hd.width, hd.height), (64, 64));
    assert_eq!(hd.get_pixel(0, 0), Some([20, 180, 90, 255]));

    let fallback = overlay.load_sprite(SpriteId(101)).unwrap();
    assert_eq!((fallback.width, fallback.height), (32, 32));

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn ass01_dat_772_ignores_unknown_flags_1f_to_fe_without_payload() {
    let mut b = Vec::new();
    b.extend_from_slice(&0x439D_5A33u32.to_le_bytes());
    b.extend_from_slice(&100u16.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());

    // Item 100: FULLGROUND (0x1E) plus unknown flags 0x1F, 0x20, 0xFE (no payload)
    b.extend_from_slice(&[0x1E, 0x1F, 0x20, 0xFE, 0xFF]);
    push_minimal_layout(&mut b, 5, false);

    // Outfit 1, Effect 1, Missile 1
    for spr_id in [20u32, 30, 40] {
        b.push(0xFF);
        push_minimal_layout(&mut b, spr_id, false);
    }

    let dat = DatFile::from_bytes(&b, DatSchema::Classic755To772).expect("must ignore 0x1F..=0xFE");
    let item = dat.get(ThingCategory::Item, ThingId(100)).unwrap();
    assert!(item.flags.full_ground);
    assert_eq!(item.layout.sprite_at(0, 0, 0, 0, 0, 0, 0), Some(SpriteId(5)));

    // 7.80 schema still rejects unknown normalized flags.
    let err = DatFile::from_bytes(&b, DatSchema::Classic780To854).unwrap_err();
    assert!(matches!(err, AssetError::UnknownDatFlag { .. }));
}

#[test]
fn ass02_dat_layout_normalizes_zero_exact_size_and_rejects_zero_dimensions() {
    // exact_size == 0 on 2x1 sprite should normalize to 32.
    let mut b = Vec::new();
    b.extend_from_slice(&0x439D_5A33u32.to_le_bytes());
    b.extend_from_slice(&100u16.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.push(0xFF);
    b.extend_from_slice(&[2, 1, 0, 1, 1, 1, 1, 1]);
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&2u16.to_le_bytes());
    for spr_id in [20u32, 30, 40] {
        b.push(0xFF);
        push_minimal_layout(&mut b, spr_id, false);
    }
    let dat = DatFile::from_bytes(&b, DatSchema::Classic755To772).expect("exact_size 0 defaults to 32");
    let item = dat.get(ThingCategory::Item, ThingId(100)).unwrap();
    assert_eq!(item.layout.exact_size, 32);

    // Zero width must fail clearly.
    let mut bad = Vec::new();
    bad.extend_from_slice(&0x439D_5A33u32.to_le_bytes());
    bad.extend_from_slice(&100u16.to_le_bytes());
    bad.extend_from_slice(&1u16.to_le_bytes());
    bad.extend_from_slice(&1u16.to_le_bytes());
    bad.extend_from_slice(&1u16.to_le_bytes());
    bad.push(0xFF);
    bad.extend_from_slice(&[0, 1, 1, 1, 1, 1, 1]);
    let err = DatFile::from_bytes(&bad, DatSchema::Classic755To772).unwrap_err();
    assert!(matches!(err, AssetError::InvalidHeader { .. }));
}

#[test]
fn ass03_spr_colorkey_and_strict_rle_edge_cases() {
    let mut raw = Vec::new();
    raw.extend_from_slice(&0x4398_52BEu32.to_le_bytes());
    raw.extend_from_slice(&4u16.to_le_bytes()); // 4 sprites
    let table_start = raw.len();
    raw.extend_from_slice(&[0u8; 16]); // 4 * u32 offsets

    // Sprite 1: empty (offset 0)

    // Sprite 2: exact 1024 px run (1023 transparent + 1 colored)
    let off2 = raw.len() as u32;
    raw.extend_from_slice(&[12, 34, 56]);
    let rle2 = [
        1023u16.to_le_bytes().as_slice(),
        1u16.to_le_bytes().as_slice(),
        &[250, 100, 50],
    ]
    .concat();
    raw.extend_from_slice(&(rle2.len() as u16).to_le_bytes());
    raw.extend_from_slice(&rle2);

    // Sprite 3: exact 1024 transparent pixels with 0 colored
    let off3 = raw.len() as u32;
    raw.extend_from_slice(&[255, 0, 255]);
    let rle3 = [1024u16.to_le_bytes().as_slice(), 0u16.to_le_bytes().as_slice()].concat();
    raw.extend_from_slice(&(rle3.len() as u16).to_le_bytes());
    raw.extend_from_slice(&rle3);

    // Sprite 4: truncated RLE run header (3 bytes)
    let off4 = raw.len() as u32;
    raw.extend_from_slice(&[1, 2, 3]);
    raw.extend_from_slice(&3u16.to_le_bytes());
    raw.extend_from_slice(&[0, 0, 0]);

    raw[table_start + 4..table_start + 8].copy_from_slice(&off2.to_le_bytes());
    raw[table_start + 8..table_start + 12].copy_from_slice(&off3.to_le_bytes());
    raw[table_start + 12..table_start + 16].copy_from_slice(&off4.to_le_bytes());

    let spr = SprFile::from_bytes(raw, SprFormat::ClassicU16).unwrap();

    // colorkey_rgb checks
    assert_eq!(spr.sprite_colorkey(0), None);
    assert_eq!(spr.sprite_colorkey(1), None);
    assert_eq!(spr.sprite_colorkey(2), Some([12, 34, 56]));
    assert_eq!(spr.sprite_colorkey(3), Some([255, 0, 255]));
    assert_eq!(spr.sprite_colorkey(99), None);

    // Empty sprite
    let s1 = spr.decode_sprite(SpriteId(1)).unwrap();
    assert!(s1.rgba.iter().all(|&c| c == 0));

    // Exact 1024 px run (last pixel at (31, 31))
    let s2 = spr.decode_sprite(SpriteId(2)).unwrap();
    assert_eq!(s2.get_pixel(30, 31), Some([0, 0, 0, 0]));
    assert_eq!(s2.get_pixel(31, 31), Some([250, 100, 50, 255]));

    // Exact 1024 transparent run
    let s3 = spr.decode_sprite(SpriteId(3)).unwrap();
    assert!(s3.rgba.iter().all(|&c| c == 0));

    // Truncated run header fails
    let err4 = spr.decode_sprite(SpriteId(4)).unwrap_err();
    assert!(matches!(err4, AssetError::InvalidSpriteRle { .. }));
}

#[test]
fn ass04_pic_skips_zero_block_offsets_as_transparent() {
    let mut raw = Vec::new();
    raw.extend_from_slice(&0x4450_C8D8u32.to_le_bytes());
    raw.extend_from_slice(&1u16.to_le_bytes()); // 1 image
    raw.extend_from_slice(&[2, 1, 255, 0, 255]); // 2x1 blocks (64x32)
    let off_pos = raw.len();
    raw.extend_from_slice(&[0u8; 8]); // block 0 = 0 (transparent), block 1 = filled

    let b1_off = raw.len() as u32;
    let rle1 = [0u16.to_le_bytes().as_slice(), 1u16.to_le_bytes().as_slice(), &[77, 88, 99]].concat();
    raw.extend_from_slice(&(rle1.len() as u16).to_le_bytes());
    raw.extend_from_slice(&rle1);
    raw[off_pos + 4..off_pos + 8].copy_from_slice(&b1_off.to_le_bytes());

    let pic = PicFile::from_bytes(raw).expect("valid pic with null block");
    let bmp = pic.decode_image(0).unwrap();
    assert_eq!((bmp.width, bmp.height), (64, 32));
    assert_eq!(bmp.get_pixel(0, 0), Some([0, 0, 0, 0]));
    assert_eq!(bmp.get_pixel(31, 31), Some([0, 0, 0, 0]));
    assert_eq!(bmp.get_pixel(32, 0), Some([77, 88, 99, 255]));
}

#[test]
fn ass05_layout_and_thing_pattern_helpers_match_772_formulas() {
    let layout = SpriteLayout {
        width: 1,
        height: 1,
        exact_size: 32,
        layers: 1,
        pattern_x: 4,
        pattern_y: 2,
        pattern_z: 1,
        animation_phases: 1,
        sprites: vec![SpriteId(1); 8],
    };
    let thing = ThingType {
        category: ThingCategory::Item,
        id: ThingId(100),
        flags: ThingFlags::default(),
        layout: layout.clone(),
    };

    // Cumulative (0x4d6800): 0-based (px, py)
    assert_eq!(layout.cumulative_pattern_xy(0), (0, 0));
    assert_eq!(layout.cumulative_pattern_xy(1), (0, 0));
    assert_eq!(layout.cumulative_pattern_xy(2), (1, 0));
    assert_eq!(layout.cumulative_pattern_xy(3), (2, 0));
    assert_eq!(layout.cumulative_pattern_xy(4), (3, 0));
    assert_eq!(layout.cumulative_pattern_xy(5), (0, 1));
    assert_eq!(layout.cumulative_pattern_xy(9), (0, 1));
    assert_eq!(layout.cumulative_pattern_xy(10), (1, 1));
    assert_eq!(layout.cumulative_pattern_xy(24), (1, 1));
    assert_eq!(layout.cumulative_pattern_xy(25), (2, 1));
    assert_eq!(layout.cumulative_pattern_xy(49), (2, 1));
    assert_eq!(layout.cumulative_pattern_xy(50), (3, 1));
    assert_eq!(thing.cumulative_pattern(100), 3);

    // Liquid (0x4d6b20): 0-based (px, py)
    assert_eq!(layout.liquid_pattern_xy(0), (0, 0));
    assert_eq!(layout.liquid_pattern_xy(3), (3, 0));
    assert_eq!(layout.liquid_pattern_xy(5), (1, 1));
    assert_eq!(thing.liquid_pattern(6), 2);

    // Hang (0x4d6df0) with 0x4b7de0 precedence (hook_south wins)
    assert_eq!(layout.hang_pattern(false, false), 0);
    assert_eq!(layout.hang_pattern(true, false), 1);
    assert_eq!(layout.hang_pattern(false, true), 2);
    assert_eq!(thing.hang_pattern(true, true), 1);

    let narrow = SpriteLayout {
        pattern_x: 2,
        ..layout
    };
    assert_eq!(narrow.hang_pattern(true, false), 1);
    assert_eq!(narrow.hang_pattern(false, true), 0);
}

#[test]
fn palette_outfit_133_golden_values_and_recolor_and_216_cube() {
    use tibia_assets::{outfit_color_rgb, palette_216_rgb, recolor_channel};

    // Key indices from docs/re/15_tabelas_rdata_e_globais.md §3.2
    let golden: &[(u8, [u8; 3])] = &[
        // Grayscale column (row * 1/7)
        (0, [255, 255, 255]),
        (19, [218, 218, 218]),
        (38, [182, 182, 182]),
        (57, [145, 145, 145]),
        (76, [109, 109, 109]),
        (95, [72, 72, 72]),
        (114, [36, 36, 36]),
        // Chromatic requested + boundary PC=53 indices
        (1, [255, 212, 191]),
        (7, [191, 255, 212]),
        (13, [212, 191, 255]),
        (15, [255, 191, 255]),
        (18, [255, 191, 191]),
        (20, [191, 159, 143]),
        (40, [191, 159, 95]),
        (77, [255, 85, 0]),
        (78, [255, 170, 0]),
        (81, [84, 255, 0]),
        (83, [0, 255, 84]),
        (84, [0, 255, 170]),
        (86, [0, 169, 255]),
        (90, [169, 0, 255]),
        (91, [254, 0, 255]),
        (94, [255, 0, 0]),
        (116, [127, 85, 0]),
        (122, [0, 127, 85]),
        (124, [0, 84, 127]),
        (128, [84, 0, 127]),
        (132, [127, 0, 0]),
        // Out of range wraps to 0
        (133, [255, 255, 255]),
        (255, [255, 255, 255]),
    ];

    for &(idx, expected) in golden {
        assert_eq!(
            outfit_color_rgb(idx),
            expected,
            "outfit_color_rgb({idx}) mismatch"
        );
    }

    // Recolor integer shift: (tint * base_lum) >> 8
    assert_eq!(recolor_channel(255, 255), 254);
    assert_eq!(recolor_channel(128, 255), 127);
    assert_eq!(recolor_channel(0, 255), 0);

    // 6x6x6 cube (0x00425950)
    assert_eq!(palette_216_rgb(0), [0, 0, 0]);
    assert_eq!(palette_216_rgb(5), [0, 0, 255]);
    assert_eq!(palette_216_rgb(30), [0, 255, 0]);
    assert_eq!(palette_216_rgb(180), [255, 0, 0]);
    assert_eq!(palette_216_rgb(215), [255, 255, 255]);
}

#[test]
fn missing_assets_dir_returns_err_without_panic() {
    let missing = std::env::temp_dir().join("ot772_nonexistent_assets_dir_phase4");
    let res = ClassicAssetPack::from_dir(&missing, DatSchema::Classic755To772, SprFormat::ClassicU16);
    assert!(res.is_err());
}

#[test]
fn malformed_dat_oversized_layout_returns_err_without_oom() {
    // Valid header declaring 1 item (id 100), empty flags (0xFF), and huge sprite layout.
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&0x439D_5A33u32.to_le_bytes());
    bytes.extend_from_slice(&100u16.to_le_bytes()); // max_item_id
    bytes.extend_from_slice(&0u16.to_le_bytes()); // max_outfit_id
    bytes.extend_from_slice(&0u16.to_le_bytes()); // max_effect_id
    bytes.extend_from_slice(&0u16.to_le_bytes()); // max_missile_id
    bytes.push(0xFF); // end flags
    bytes.extend_from_slice(&[20, 20, 32, 10, 10, 10, 10, 10]); // oversized layout, no sprite ids
    let res = DatFile::from_bytes(&bytes, DatSchema::Classic755To772);
    assert!(res.is_err());
}

#[test]
fn malformed_pic_oversized_image_count_returns_err_without_oom() {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&0x4450_C8D8u32.to_le_bytes());
    bytes.extend_from_slice(&u16::MAX.to_le_bytes());
    let res = PicFile::from_bytes(bytes);
    assert!(res.is_err());
}
