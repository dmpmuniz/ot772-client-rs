use std::env;
use std::fs::File;
use std::io::BufWriter;
use std::path::Path;
use std::process::ExitCode;

use tibia_assets::{AssetProvider, ClassicAssetPack, DatSchema, SprFormat, SpriteBitmap, SpriteId};

fn parse_schema(ver: &str) -> Result<DatSchema, String> {
    match ver {
        "772" | "7.72" => Ok(DatSchema::Classic755To772),
        "780" | "7.80" | "781" | "7.81" | "792" | "7.92" => Ok(DatSchema::Classic780To854),
        other => Err(format!("unsupported version tag '{other}' (expected 772, 780, 781, or 792)")),
    }
}

fn write_png(path: &Path, bmp: &SpriteBitmap) -> Result<(), String> {
    let file = File::create(path).map_err(|e| format!("create {}: {e}", path.display()))?;
    let writer = BufWriter::new(file);
    let mut encoder = png::Encoder::new(writer, bmp.width, bmp.height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut png_writer = encoder
        .write_header()
        .map_err(|e| format!("png header {}: {e}", path.display()))?;
    png_writer
        .write_image_data(&bmp.rgba)
        .map_err(|e| format!("png data {}: {e}", path.display()))?;
    Ok(())
}

fn run() -> Result<(), String> {
    let args: Vec<String> = env::args().skip(1).collect();
    let Some(cmd) = args.first().map(String::as_str) else {
        return Err(
            "usage:\n  dump_asset inspect <dir> [772|780|781|792]\n  dump_asset dump-sprite <dir> <sprite_id> <out.png> [772|780|781|792]\n  dump_asset dump-pic <dir> <pic_idx> <out.png> [772|780|781|792]"
                .to_owned(),
        );
    };

    match cmd {
        "inspect" => {
            let dir = args.get(1).ok_or("missing <dir>")?;
            let schema = parse_schema(args.get(2).map_or("772", String::as_str))?;
            let pack = ClassicAssetPack::from_dir(dir, schema, SprFormat::ClassicU16)
                .map_err(|e| e.to_string())?;
            println!(
                "DAT sig={:#010X} schema={:?} items={} (max {}) outfits={} effects={} missiles={}",
                pack.dat.signature,
                pack.dat.schema,
                pack.dat.items.len(),
                pack.dat.max_item_id,
                pack.dat.outfits.len(),
                pack.dat.effects.len(),
                pack.dat.missiles.len(),
            );
            println!(
                "SPR sig={:#010X} format={:?} count={}",
                pack.spr.signature, pack.spr.format, pack.spr.sprite_count
            );
            println!(
                "PIC sig={:#010X} images={}",
                pack.pic.signature,
                pack.pic.images.len()
            );
            for img in &pack.pic.images {
                println!(
                    "  pic[{}]: {}x{} blocks ({}x{} px) colorkey={:?}",
                    img.index,
                    img.width_blocks,
                    img.height_blocks,
                    img.pixel_width(),
                    img.pixel_height(),
                    img.colorkey_rgb,
                );
            }
            Ok(())
        }
        "dump-sprite" => {
            let dir = args.get(1).ok_or("missing <dir>")?;
            let id: u32 = args
                .get(2)
                .ok_or("missing <sprite_id>")?
                .parse()
                .map_err(|e| format!("invalid sprite_id: {e}"))?;
            let out = args.get(3).ok_or("missing <out.png>")?;
            let schema = parse_schema(args.get(4).map_or("772", String::as_str))?;
            let pack = ClassicAssetPack::from_dir(dir, schema, SprFormat::ClassicU16)
                .map_err(|e| e.to_string())?;
            let bmp = pack.load_sprite(SpriteId(id)).map_err(|e| e.to_string())?;
            write_png(Path::new(out), &bmp)?;
            println!("wrote sprite {id} ({}x{}) to {out}", bmp.width, bmp.height);
            Ok(())
        }
        "dump-pic" => {
            let dir = args.get(1).ok_or("missing <dir>")?;
            let idx: usize = args
                .get(2)
                .ok_or("missing <pic_idx>")?
                .parse()
                .map_err(|e| format!("invalid pic_idx: {e}"))?;
            let out = args.get(3).ok_or("missing <out.png>")?;
            let schema = parse_schema(args.get(4).map_or("772", String::as_str))?;
            let pack = ClassicAssetPack::from_dir(dir, schema, SprFormat::ClassicU16)
                .map_err(|e| e.to_string())?;
            let bmp = pack.load_pic(idx).map_err(|e| e.to_string())?;
            write_png(Path::new(out), &bmp)?;
            println!("wrote pic[{idx}] ({}x{}) to {out}", bmp.width, bmp.height);
            Ok(())
        }
        other => Err(format!("unknown subcommand '{other}'")),
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(msg) => {
            eprintln!("error: {msg}");
            ExitCode::FAILURE
        }
    }
}
