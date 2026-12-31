/// Ambient light received via opcode `0x82`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AmbientLight {
    pub level: u8,
    pub color: u8,
}

impl Default for AmbientLight {
    fn default() -> Self {
        Self {
            level: 255,
            color: 215,
        }
    }
}

/// One point light emitted by a map item or creature.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LightSource {
    pub tx: i32,
    pub ty: i32,
    pub intensity: u8,
    pub rgb: [u8; 3],
}

/// Converts a classic 6x6x6 Tibia color index (`0..=215`) to RGB8.
#[must_use]
pub fn color_216_to_rgb(index: u8) -> [u8; 3] {
    if index >= 216 {
        return [0, 0, 0];
    }
    let r = (index / 36) * 51;
    let g = ((index / 6) % 6) * 51;
    let b = (index % 6) * 51;
    [r, g, b]
}

/// Per-tile RGB light accumulator for the visible viewport.
#[derive(Debug, Clone)]
pub struct LightGrid {
    pub width: usize,
    pub height: usize,
    ambient_rgb: [u8; 3],
    cells: Vec<[u8; 3]>,
}

impl LightGrid {
    /// Initializes a grid filled with ambient light (scaled identically to classic Tibia).
    #[must_use]
    pub fn new(width: usize, height: usize, ambient: AmbientLight) -> Self {
        let base = color_216_to_rgb(ambient.color);
        let scale = ambient.level as u16;
        // Clamp minimum floor so nighttime remains playable/readable.
        let min_lvl = 48u16;
        let eff = scale.max(min_lvl);
        let ambient_rgb = [
            ((base[0] as u16 * eff) / 255) as u8,
            ((base[1] as u16 * eff) / 255) as u8,
            ((base[2] as u16 * eff) / 255) as u8,
        ];
        Self {
            width,
            height,
            ambient_rgb,
            cells: vec![ambient_rgb; width * height],
        }
    }

    /// Initializes a grid matching `7.72/Tibia.exe` `Catch_004c7b28` + `FUN_004bf930`:
    /// underground (`floor_z >= 8`) forces ambient level 0; surface (`floor_z < 8`)
    /// scales `(color_216_to_rgb(ambient.color) * ambient.level) / 255`.
    #[must_use]
    pub fn new_for_floor(width: usize, height: usize, ambient: AmbientLight, floor_z: u8) -> Self {
        let eff = if floor_z >= 8 { 0u16 } else { ambient.level as u16 };
        let base = color_216_to_rgb(ambient.color);
        let ambient_rgb = [
            ((base[0] as u16 * eff) / 255) as u8,
            ((base[1] as u16 * eff) / 255) as u8,
            ((base[2] as u16 * eff) / 255) as u8,
        ];
        Self {
            width,
            height,
            ambient_rgb,
            cells: vec![ambient_rgb; width * height],
        }
    }

    /// Applies the exact `4 / 5` floor darkening from `7.72/Tibia.exe` `Catch_004c7b28`.
    pub fn dim_floor_4_5(&mut self) {
        for cell in &mut self.cells {
            cell[0] = ((cell[0] as u16 * 4) / 5) as u8;
            cell[1] = ((cell[1] as u16 * 4) / 5) as u8;
            cell[2] = ((cell[2] as u16 * 4) / 5) as u8;
        }
    }

    /// Propagates light from an upper floor onto a lower floor with the `4/5` vertical
    /// dimming factor (`0x4be570` / `TRANSLUCENT` flag `0x17`) for cells marked translucent.
    pub fn propagate_vertical_dimming(
        upper: &LightGrid,
        lower: &mut LightGrid,
        translucent_mask: &[bool],
    ) {
        let len = upper
            .cells
            .len()
            .min(lower.cells.len())
            .min(translucent_mask.len());
        for i in 0..len {
            if !translucent_mask[i] {
                continue;
            }
            let src = upper.cells[i];
            let dim = [
                ((src[0] as u16 * 4) / 5) as u8,
                ((src[1] as u16 * 4) / 5) as u8,
                ((src[2] as u16 * 4) / 5) as u8,
            ];
            let dst = &mut lower.cells[i];
            dst[0] = dst[0].max(dim[0]);
            dst[1] = dst[1].max(dim[1]);
            dst[2] = dst[2].max(dim[2]);
        }
    }

    #[must_use]
    pub fn ambient_rgb(&self) -> [u8; 3] {
        self.ambient_rgb
    }

    /// Overwrites a single cell RGB value directly.
    pub fn set_cell(&mut self, x: usize, y: usize, rgb: [u8; 3]) {
        if x < self.width && y < self.height {
            self.cells[y * self.width + x] = rgb;
        }
    }

    /// Component-wise max-blends `rgb` into a single cell.
    pub fn max_cell(&mut self, x: usize, y: usize, rgb: [u8; 3]) {
        if x < self.width && y < self.height {
            let cell = &mut self.cells[y * self.width + x];
            cell[0] = cell[0].max(rgb[0]);
            cell[1] = cell[1].max(rgb[1]);
            cell[2] = cell[2].max(rgb[2]);
        }
    }

    /// Adds a pixel-space point light matching `7.72/Tibia.exe` `AddPointLight` (`0x4c3c80`):
    /// `falloff = radius * 32 - trunc(sqrt(dx^2 + dy^2))`, scaled by `1 / 160` (creating
    /// a 100% plateau for `radius > 5` and 40% peak at `radius == 2`), attenuated by `4 / 5`
    /// on tiles without ground.
    pub fn add_point_light_px(
        &mut self,
        src_px_x: i32,
        src_px_y: i32,
        radius: u8,
        rgb: [u8; 3],
        has_ground: &[bool],
    ) {
        if radius == 0 {
            return;
        }
        let r = radius as i32;
        let center_gx = src_px_x.div_euclid(32);
        let center_gy = src_px_y.div_euclid(32);
        let w = self.width as i32;
        let h = self.height as i32;

        for gx in (center_gx - r + 1)..(center_gx + r) {
            if gx < 0 || gx >= w {
                continue;
            }
            for gy in (center_gy - r + 1)..(center_gy + r) {
                if gy < 0 || gy >= h {
                    continue;
                }
                let dx = gx * 32 + 16 - src_px_x;
                let dy = gy * 32 + 16 - src_px_y;
                let dist = ((dx * dx + dy * dy) as f64).sqrt() as i32;
                let falloff = r * 32 - dist;
                if falloff <= 0 {
                    continue;
                }
                let mut lr = (rgb[0] as i32 * falloff) / 160;
                let mut lg = (rgb[1] as i32 * falloff) / 160;
                let mut lb = (rgb[2] as i32 * falloff) / 160;

                let idx = (gy as usize) * self.width + (gx as usize);
                if !has_ground.get(idx).copied().unwrap_or(true) {
                    lr = (lr * 4) / 5;
                    lg = (lg * 4) / 5;
                    lb = (lb * 4) / 5;
                }

                let cell = &mut self.cells[idx];
                cell[0] = cell[0].max(lr.clamp(0, 255) as u8);
                cell[1] = cell[1].max(lg.clamp(0, 255) as u8);
                cell[2] = cell[2].max(lb.clamp(0, 255) as u8);
            }
        }
    }

    /// Adds a radial light source using max-channel blending (classic Tibia look).
    pub fn add_source(&mut self, src: LightSource) {
        if src.intensity == 0 {
            return;
        }
        let radius = src.intensity as i32;
        let r_f = radius as f32;
        let min_x = (src.tx - radius).max(0);
        let max_x = (src.tx + radius).min(self.width as i32 - 1);
        let min_y = (src.ty - radius).max(0);
        let max_y = (src.ty + radius).min(self.height as i32 - 1);

        for y in min_y..=max_y {
            for x in min_x..=max_x {
                let dx = (x - src.tx) as f32;
                let dy = (y - src.ty) as f32;
                let dist = (dx * dx + dy * dy).sqrt();
                if dist >= r_f {
                    continue;
                }
                let falloff = (1.0 - dist / r_f).clamp(0.0, 1.0);
                let idx = (y as usize) * self.width + (x as usize);
                let cell = &mut self.cells[idx];
                cell[0] = cell[0].max((src.rgb[0] as f32 * falloff) as u8);
                cell[1] = cell[1].max((src.rgb[1] as f32 * falloff) as u8);
                cell[2] = cell[2].max((src.rgb[2] as f32 * falloff) as u8);
            }
        }
    }

    #[must_use]
    pub fn get(&self, x: usize, y: usize) -> [u8; 3] {
        if x < self.width && y < self.height {
            self.cells[y * self.width + x]
        } else {
            self.ambient_rgb
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn floor_light_matches_tibia_exe_rules() {
        let amb = AmbientLight {
            level: 200,
            color: 215,
        };
        let underground = LightGrid::new_for_floor(4, 4, amb, 8);
        assert_eq!(underground.ambient_rgb(), [0, 0, 0]);
        assert_eq!(underground.get(1, 1), [0, 0, 0]);

        let mut surface = LightGrid::new_for_floor(2, 2, amb, 7);
        assert_eq!(surface.get(0, 0), [200, 200, 200]);
        surface.cells[0] = [200, 150, 100];
        surface.dim_floor_4_5();
        assert_eq!(surface.get(0, 0), [160, 120, 80]);
    }

    #[test]
    fn propagate_vertical_dimming_applies_only_on_translucent_cells() {
        let amb = AmbientLight {
            level: 200,
            color: 215,
        };
        let upper = LightGrid::new_for_floor(2, 2, amb, 7);
        let mut lower = LightGrid::new_for_floor(2, 2, amb, 8);
        let mask = [true, false, true, false];
        LightGrid::propagate_vertical_dimming(&upper, &mut lower, &mask);
        assert_eq!(lower.get(0, 0), [160, 160, 160]);
        assert_eq!(lower.get(1, 0), [0, 0, 0]);
        assert_eq!(lower.get(0, 1), [160, 160, 160]);
        assert_eq!(lower.get(1, 1), [0, 0, 0]);
    }

    #[test]
    fn point_light_px_matches_div_160_plateau_and_non_ground_attenuation() {
        let amb = AmbientLight {
            level: 0,
            color: 215,
        };
        let mut grid = LightGrid::new_for_floor(15, 15, amb, 8);
        let mut has_ground = vec![true; 15 * 15];
        // Mark one tile next to center as lacking ground -> 4/5 attenuation.
        has_ground[7 * 15 + 8] = false;

        // Radius 2 at tile (7, 7) center = (7*32+16, 7*32+16):
        // Peak falloff = 2 * 32 - 0 = 64; 255 * 64 / 160 = 102 (~40%).
        grid.add_point_light_px(7 * 32 + 16, 7 * 32 + 16, 2, [255, 255, 255], &has_ground);
        assert_eq!(grid.get(7, 7), [102, 102, 102]);
        // At (8, 7), dist = 32, falloff = 32, base = 255*32/160 = 51, no ground => 51*4/5 = 40.
        assert_eq!(grid.get(8, 7), [40, 40, 40]);
        // At (6, 7), dist = 32, falloff = 32, with ground => 51.
        assert_eq!(grid.get(6, 7), [51, 51, 51]);

        // Radius 7 scales each channel by `falloff / 160` before clamping to 0..=255 (`0x4c3c80`).
        let mut g2 = LightGrid::new_for_floor(15, 15, amb, 8);
        let all_ground = vec![true; 15 * 15];
        g2.add_point_light_px(7 * 32 + 16, 7 * 32 + 16, 7, [255, 200, 100], &all_ground);
        // dist=0 => falloff=224 => [357->255, 280->255, 140]
        assert_eq!(g2.get(7, 7), [255, 255, 140]);
        // dist=32 => falloff=192 => [306->255, 240, 120]
        assert_eq!(g2.get(8, 7), [255, 240, 120]);
        // dist=64 => falloff=160 => exact [255, 200, 100]
        assert_eq!(g2.get(9, 7), [255, 200, 100]);
    }
}
