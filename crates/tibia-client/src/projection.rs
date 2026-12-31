/// Abstracts world-grid to screen-pixel mapping so classic oblique projection
/// can later be paired with alternative HD projections without rewriting gameplay.
pub trait Projection {
    fn tile_size_px(&self) -> f32;
    fn project_tile(&self, rel_x: i32, rel_y: i32, elevation_px: f32) -> (i32, i32);
}

/// Classic Tibia square oblique projection (`32x32` classic; `64x64`/`128x128` HD).
#[derive(Debug, Clone, Copy)]
pub struct ObliqueClassicProjection {
    pub tile_size: f32,
}

impl ObliqueClassicProjection {
    #[must_use]
    pub const fn new(tile_size: f32) -> Self {
        Self { tile_size }
    }
}

impl Projection for ObliqueClassicProjection {
    fn tile_size_px(&self) -> f32 {
        self.tile_size
    }

    fn project_tile(&self, rel_x: i32, rel_y: i32, elevation_px: f32) -> (i32, i32) {
        let sx = (rel_x as f32 * self.tile_size - elevation_px).round() as i32;
        let sy = (rel_y as f32 * self.tile_size - elevation_px).round() as i32;
        (sx, sy)
    }
}
