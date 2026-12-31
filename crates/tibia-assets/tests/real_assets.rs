use std::path::PathBuf;

use tibia_assets::{AssetProvider, ClassicAssetPack, DatSchema, SprFormat, SpriteId};

fn extracted_root() -> PathBuf {
    if let Ok(custom) = std::env::var("OT772_ASSETS_DIR").or_else(|_| std::env::var("TIBIA_ASSETS_DIR")) {
        return PathBuf::from(custom);
    }
    PathBuf::from("assets")
}

fn version_dir(ver: &str) -> PathBuf {
    if let Ok(custom) = std::env::var("OT772_ASSETS_ROOT") {
        return PathBuf::from(custom).join(ver);
    }
    PathBuf::from("assets").join(ver)
}

#[test]
#[ignore = "requires proprietary extracted Tibia 7.72 assets"]
fn load_and_decode_all_772_assets() {
    let dir = extracted_root();
    let pack = ClassicAssetPack::from_dir(&dir, DatSchema::Classic755To772, SprFormat::ClassicU16)
        .expect("load 7.72 assets");

    assert_eq!(pack.dat.signature, 0x439D_5A33);
    assert_eq!(pack.dat.max_item_id, 5089);
    assert_eq!(pack.dat.max_outfit_id, 254);
    assert_eq!(pack.dat.max_effect_id, 25);
    assert_eq!(pack.dat.max_missile_id, 15);
    assert_eq!(pack.spr.signature, 0x4398_52BE);
    assert_eq!(pack.spr.sprite_count, 10_962);
    assert_eq!(pack.pic.signature, 0x4450_C8D8);
    assert_eq!(pack.pic.images.len(), 8);

    // Ensure no item in 7.72 has has_charges set.
    assert!(pack.dat.items.iter().all(|it| !it.flags.has_charges));

    // Decode every sprite in 7.72.
    for id in 1..=pack.spr.sprite_count {
        let bmp = pack.load_sprite(SpriteId(id)).expect("decode 7.72 sprite");
        assert_eq!((bmp.width, bmp.height), (32, 32));
        assert_eq!(bmp.rgba.len(), 32 * 32 * 4);
    }

    // Decode every image in Tibia.pic.
    for idx in 0..pack.pic.images.len() {
        let bmp = pack.load_pic(idx).expect("decode 7.72 pic");
        assert!(bmp.width >= 32 && bmp.height >= 32);
    }
}

#[test]
#[ignore = "requires proprietary extracted Tibia 7.80/7.81/7.92 assets"]
fn load_and_decode_780_781_792_assets() {
    let cases = [
        ("7.80", 0x44CE_4743, 6131, 0x44CE_4206, 16_410u32, 56usize),
        ("7.81", 0x44CE_4743, 6131, 0x44CE_4206, 16_410u32, 56usize),
        ("7.92", 0x459E_7B73, 6579, 0x4588_0FE8, 18_087u32, 56usize),
    ];

    for (ver, dat_sig, max_item, spr_sig, spr_count, expected_charges) in cases {
        let pack = ClassicAssetPack::from_dir(
            version_dir(ver),
            DatSchema::Classic780To854,
            SprFormat::ClassicU16,
        )
        .unwrap_or_else(|e| panic!("load {ver} assets: {e}"));

        assert_eq!(pack.dat.signature, dat_sig, "{ver} dat sig");
        assert_eq!(pack.dat.max_item_id, max_item, "{ver} max_item_id");
        assert_eq!(pack.spr.signature, spr_sig, "{ver} spr sig");
        assert_eq!(pack.spr.sprite_count, spr_count, "{ver} spr_count");

        let charges_count = pack
            .dat
            .items
            .iter()
            .filter(|it| it.flags.has_charges)
            .count();
        assert_eq!(charges_count, expected_charges, "{ver} HasCharges count");

        if ver == "7.92" {
            for id in 1..=pack.spr.sprite_count {
                let bmp = pack.load_sprite(SpriteId(id)).expect("decode 7.92 sprite");
                assert_eq!((bmp.width, bmp.height), (32, 32));
            }
        }
        for idx in 0..pack.pic.images.len() {
            pack.load_pic(idx)
                .unwrap_or_else(|e| panic!("decode {ver} pic[{idx}]: {e}"));
        }
    }
}
