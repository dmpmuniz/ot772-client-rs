use std::fs::{self, File};
use std::io::BufReader;
use std::path::Path;

use crate::error::AssetError;
use crate::provider::{AssetProvider, OverlayAssetProvider};
use crate::types::{SpriteBitmap, SpriteId};

/// Metadata read from an optional `pack.toml` / `pack.cfg` inside a custom HD pack directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HdPackManifest {
    pub name: String,
    pub tile_size_px: u32,
}

impl Default for HdPackManifest {
    fn default() -> Self {
        Self {
            name: "Custom HD Pack".to_owned(),
            tile_size_px: 64,
        }
    }
}

impl HdPackManifest {
    /// Parses a minimal `key = value` manifest (`name = "..."`, `tile_size = 64`).
    #[must_use]
    pub fn parse(text: &str) -> Self {
        let mut manifest = Self::default();
        for raw_line in text.lines() {
            let line = raw_line.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            let key = k.trim().to_ascii_lowercase();
            let val = v.trim().trim_matches('"').trim_matches('\'');
            match key.as_str() {
                "name" if !val.is_empty() => manifest.name = val.to_owned(),
                "tile_size" | "tile_size_px" => {
                    if let Ok(sz) = val.parse::<u32>()
                        && (16..=512).contains(&sz)
                    {
                        manifest.tile_size_px = sz;
                    }
                }
                _ => {}
            }
        }
        manifest
    }
}

/// Loads a PNG file (RGB8 or RGBA8) into a [`SpriteBitmap`].
pub fn load_png_bitmap(path: impl AsRef<Path>) -> Result<SpriteBitmap, AssetError> {
    let path = path.as_ref();
    let file = File::open(path).map_err(|source| AssetError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    let mut decoder = png::Decoder::new_with_limits(
        BufReader::new(file),
        png::Limits {
            bytes: 16 * 1024 * 1024,
        },
    );
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().map_err(|e| AssetError::InvalidHeader {
        context: "HD pack PNG",
        reason: format!("{}: {e}", path.display()),
    })?;
    let (w, h) = {
        let info = reader.info();
        (info.width, info.height)
    };
    if w == 0 || h == 0 || w > 4096 || h > 4096 {
        return Err(AssetError::InvalidHeader {
            context: "HD pack PNG dimensions",
            reason: format!("invalid dimensions {w}x{h} in {}", path.display()),
        });
    }
    let mut buf = vec![0; reader.output_buffer_size()];
    let info = reader
        .next_frame(&mut buf)
        .map_err(|e| AssetError::InvalidHeader {
            context: "HD pack PNG frame",
            reason: format!("{}: {e}", path.display()),
        })?;
    let src = &buf[..info.buffer_size()];
    let rgba = match info.color_type {
        png::ColorType::Rgba => src.to_vec(),
        png::ColorType::Rgb => {
            let mut out = Vec::with_capacity((info.width * info.height * 4) as usize);
            for rgb in src.as_chunks::<3>().0 {
                out.extend_from_slice(&[rgb[0], rgb[1], rgb[2], 255]);
            }
            out
        }
        png::ColorType::GrayscaleAlpha => {
            let mut out = Vec::with_capacity((info.width * info.height * 4) as usize);
            for ga in src.as_chunks::<2>().0 {
                out.extend_from_slice(&[ga[0], ga[0], ga[0], ga[1]]);
            }
            out
        }
        png::ColorType::Grayscale => {
            let mut out = Vec::with_capacity((info.width * info.height * 4) as usize);
            for &g in src {
                out.extend_from_slice(&[g, g, g, 255]);
            }
            out
        }
        other => {
            return Err(AssetError::InvalidHeader {
                context: "HD pack PNG color type",
                reason: format!("unsupported color type {other:?} in {}", path.display()),
            });
        }
    };

    Ok(SpriteBitmap {
        width: info.width,
        height: info.height,
        rgba,
    })
}

/// Wraps `base` in an [`OverlayAssetProvider`] populated from `pack_dir`.
///
/// Expected directory layout (all optional):
/// - `pack.toml` (or `pack.cfg`): `name = "..."`, `tile_size = 64`
/// - `sprites/<sprite_id>.png`: per-sprite HD RGBA/RGB overrides
/// - `pic/<index>.png`: per-UI-image overrides
pub fn load_hd_overlay<B: AssetProvider>(
    base: B,
    pack_dir: impl AsRef<Path>,
) -> Result<(OverlayAssetProvider<B>, HdPackManifest), AssetError> {
    let dir = pack_dir.as_ref();
    let manifest_text = fs::read_to_string(dir.join("pack.toml"))
        .or_else(|_| fs::read_to_string(dir.join("pack.cfg")))
        .unwrap_or_default();
    let manifest = HdPackManifest::parse(&manifest_text);

    let mut overlay = OverlayAssetProvider::new(base);
    overlay.set_tile_size_px(manifest.tile_size_px);

    let sprites_dir = dir.join("sprites");
    if sprites_dir.is_dir() {
        for entry in fs::read_dir(&sprites_dir).map_err(|source| AssetError::Io {
            path: sprites_dir.clone(),
            source,
        })? {
            let entry = entry.map_err(|source| AssetError::Io {
                path: sprites_dir.clone(),
                source,
            })?;
            let path = entry.path();
            if path.extension().and_then(|s| s.to_str()).is_some_and(|ext| ext.eq_ignore_ascii_case("png"))
                && let Some(stem) = path.file_stem().and_then(|s| s.to_str())
                && let Ok(id) = stem.parse::<u32>()
            {
                let bmp = load_png_bitmap(&path)?;
                overlay.override_sprite(SpriteId(id), bmp);
            }
        }
    }

    let pic_dir = dir.join("pic");
    if pic_dir.is_dir() {
        for entry in fs::read_dir(&pic_dir).map_err(|source| AssetError::Io {
            path: pic_dir.clone(),
            source,
        })? {
            let entry = entry.map_err(|source| AssetError::Io {
                path: pic_dir.clone(),
                source,
            })?;
            let path = entry.path();
            if path.extension().and_then(|s| s.to_str()).is_some_and(|ext| ext.eq_ignore_ascii_case("png"))
                && let Some(stem) = path.file_stem().and_then(|s| s.to_str())
                && let Ok(idx) = stem.parse::<usize>()
            {
                let bmp = load_png_bitmap(&path)?;
                overlay.override_pic(idx, bmp);
            }
        }
    }

    Ok((overlay, manifest))
}
