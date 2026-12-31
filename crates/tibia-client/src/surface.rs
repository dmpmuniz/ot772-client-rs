#![allow(dead_code)]

//! Logical `Surface` abstraction (22 surfaces) matching `Tibia.exe` 7.72
//! (`14_surfaces_dx_dx9_gl.md` / `16_schema_canonico_e_simbolos.md`).
//!
//! Strictly `#![forbid(unsafe_code)]` and **Vulkan-only** (`wgpu::Backends::VULKAN`,
//! zero DirectX).

use anyhow::Result;

use crate::renderer::FrameBuffer;
use crate::vulkan::VulkanHeadlessPipeline;

/// Total logical surfaces in `Tibia.exe` 7.72 (`NUMBER_OF_SURFACES = 22`).
pub const NUM_LOGICAL_SURFACES: usize = 22;

/// Validated logical surface identifier (`0..=21`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SurfaceId(pub u8);

impl SurfaceId {
    pub const PRIMARY: Self = Self(0);
    pub const SCREEN: Self = Self(1);
    pub const TEMP: Self = Self(2);
    pub const SCRATCH: Self = Self(3);
    pub const CACHE: Self = Self(4);
    pub const AUTOMAP: Self = Self(5);

    /// Validates an index in `0..=21`.
    #[must_use]
    pub const fn new(id: u8) -> Option<Self> {
        if (id as usize) < NUM_LOGICAL_SURFACES {
            Some(Self(id))
        } else {
            None
        }
    }

    /// Sprite atlas page (`0..=15` -> `SurfaceId(6..=21)`).
    #[must_use]
    pub const fn sprite_page(page: u8) -> Option<Self> {
        if page < 16 {
            Some(Self(6 + page))
        } else {
            None
        }
    }

    #[must_use]
    pub const fn index(self) -> usize {
        self.0 as usize
    }
}

/// Axis-aligned scissor clipping rectangle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClipRect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl ClipRect {
    /// Exact clipping algorithm matching `Surface::clipRect` (`0x4f0410`).
    /// Intersects destination `[dx, dx+w) x [dy, dy+h)` with `self`, adjusting
    /// `(sx, sy)` proportionally. Returns `None` when completely clipped.
    #[must_use]
    pub fn clip_blit(
        self,
        dx: i32,
        dy: i32,
        sx: i32,
        sy: i32,
        w: i32,
        h: i32,
    ) -> Option<(i32, i32, i32, i32, i32, i32)> {
        if w <= 0 || h <= 0 || self.w <= 0 || self.h <= 0 {
            return None;
        }
        let mut x0 = dx;
        let mut y0 = dy;
        let mut x1 = dx + w;
        let mut y1 = dy + h;
        let mut src_x = sx;
        let mut src_y = sy;

        let cx0 = self.x;
        let cy0 = self.y;
        let cx1 = self.x + self.w;
        let cy1 = self.y + self.h;

        if cx0 >= x1 || cy0 >= y1 || x0 >= cx1 || y0 >= cy1 {
            return None;
        }
        if x0 < cx0 {
            src_x += cx0 - x0;
            x0 = cx0;
        }
        if y0 < cy0 {
            src_y += cy0 - y0;
            y0 = cy0;
        }
        if x1 > cx1 {
            x1 = cx1;
        }
        if y1 > cy1 {
            y1 = cy1;
        }
        let cw = x1 - x0;
        let ch = y1 - y0;
        if cw <= 0 || ch <= 0 {
            return None;
        }
        Some((x0, y0, src_x, src_y, cw, ch))
    }
}

/// One multiplicative lightmap quad (`corners = [TL, TR, BR, BL]`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LightQuad {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub corners: [[u8; 3]; 4],
}

/// Core contract mapping the essential operations of the 48-slot `Surface` vtable
/// (`14_surfaces_dx_dx9_gl.md` §2.3) onto Rust.
pub trait SurfaceBackend {
    fn begin_frame(&mut self);
    fn end_frame(&mut self);
    fn set_clip_rect(&mut self, rect: Option<ClipRect>);
    fn clear_surface(&mut self, dst: SurfaceId, rgba: [u8; 4]);
    #[allow(clippy::too_many_arguments)]
    fn blit_rgba(
        &mut self,
        dst: SurfaceId,
        dx: i32,
        dy: i32,
        src: SurfaceId,
        sx: i32,
        sy: i32,
        w: i32,
        h: i32,
    );
    #[allow(clippy::too_many_arguments)]
    fn blit_stretched(
        &mut self,
        dst: SurfaceId,
        dx: i32,
        dy: i32,
        dw: i32,
        dh: i32,
        src: SurfaceId,
        sx: i32,
        sy: i32,
        sw: i32,
        sh: i32,
    );
    fn fill_rect(&mut self, dst: SurfaceId, x: i32, y: i32, w: i32, h: i32, rgba: [u8; 4]);
    fn draw_lightmap_multiplicative(&mut self, dst: SurfaceId, quads: &[LightQuad]);
    fn present(&mut self, smooth: bool) -> Result<Option<FrameBuffer>>;
}

/// CPU implementation of the 22-surface logical pool.
#[derive(Debug, Clone)]
pub struct SoftwareSurfaceBackend {
    surfaces: [FrameBuffer; NUM_LOGICAL_SURFACES],
    clip: Option<ClipRect>,
    in_frame: bool,
    pub draw_calls: u64,
}

impl SoftwareSurfaceBackend {
    /// Creates the 22-surface pool with authentic default dimensions:
    /// - `0, 1`: `screen_w x screen_h`
    /// - `2` (`TEMP`): `640 x 480`
    /// - `3` (`SCRATCH`): `64 x 64`
    /// - `4` (`CACHE`): `512 x 384`
    /// - `5` (`AUTOMAP`): `106 x 106`
    /// - `6..=21` (`SPRITE_SURFACE`): `256 x 256`
    #[must_use]
    pub fn new(screen_w: u32, screen_h: u32) -> Self {
        let surfaces = std::array::from_fn(|id| {
            let (w, h) = match id {
                0 | 1 => (screen_w.max(1), screen_h.max(1)),
                2 => (640, 480),
                3 => (64, 64),
                4 => (512, 384),
                5 => (106, 106),
                _ => (256, 256),
            };
            FrameBuffer::new(w, h, [0, 0, 0, 255])
        });
        Self {
            surfaces,
            clip: None,
            in_frame: false,
            draw_calls: 0,
        }
    }

    #[must_use]
    pub fn surface(&self, id: SurfaceId) -> &FrameBuffer {
        &self.surfaces[id.index()]
    }

    pub fn surface_mut(&mut self, id: SurfaceId) -> &mut FrameBuffer {
        &mut self.surfaces[id.index()]
    }

    /// Uploads raw RGBA8 pixels into a sub-rectangle of `dst`.
    pub fn upload_rgba(&mut self, dst: SurfaceId, x: u32, y: u32, w: u32, h: u32, rgba: &[u8]) {
        let fb = &mut self.surfaces[dst.index()];
        for row in 0..h {
            let py = y + row;
            if py >= fb.height {
                break;
            }
            for col in 0..w {
                let px = x + col;
                if px >= fb.width {
                    break;
                }
                let src_i = ((row * w + col) * 4) as usize;
                if src_i + 4 > rgba.len() {
                    return;
                }
                let dst_i = ((py * fb.width + px) * 4) as usize;
                fb.rgba[dst_i..dst_i + 4].copy_from_slice(&rgba[src_i..src_i + 4]);
            }
        }
    }

    fn effective_clip(&self, dst: SurfaceId) -> ClipRect {
        let fb = &self.surfaces[dst.index()];
        let full = ClipRect {
            x: 0,
            y: 0,
            w: fb.width as i32,
            h: fb.height as i32,
        };
        match self.clip {
            None => full,
            Some(c) => {
                let x0 = c.x.max(full.x);
                let y0 = c.y.max(full.y);
                let x1 = (c.x + c.w).min(full.x + full.w);
                let y1 = (c.y + c.h).min(full.y + full.h);
                ClipRect {
                    x: x0,
                    y: y0,
                    w: (x1 - x0).max(0),
                    h: (y1 - y0).max(0),
                }
            }
        }
    }
}

impl SurfaceBackend for SoftwareSurfaceBackend {
    fn begin_frame(&mut self) {
        self.in_frame = true;
        self.draw_calls = 0;
    }

    fn end_frame(&mut self) {
        self.in_frame = false;
    }

    fn set_clip_rect(&mut self, rect: Option<ClipRect>) {
        self.clip = rect;
    }

    fn clear_surface(&mut self, dst: SurfaceId, rgba: [u8; 4]) {
        let fb = &mut self.surfaces[dst.index()];
        for px in fb.rgba.as_chunks_mut::<4>().0 {
            *px = rgba;
        }
        self.draw_calls += 1;
    }

    fn blit_rgba(
        &mut self,
        dst: SurfaceId,
        dx: i32,
        dy: i32,
        src: SurfaceId,
        sx: i32,
        sy: i32,
        w: i32,
        h: i32,
    ) {
        let clip = self.effective_clip(dst);
        let Some((x0, y0, src_x, src_y, cw, ch)) = clip.clip_blit(dx, dy, sx, sy, w, h) else {
            return;
        };
        if dst == src {
            let copy = self.surfaces[src.index()].clone();
            let dst_fb = &mut self.surfaces[dst.index()];
            blit_loop(dst_fb, &copy, x0, y0, src_x, src_y, cw, ch);
        } else {
            let (di, si) = (dst.index(), src.index());
            if di < si {
                let (head, tail) = self.surfaces.split_at_mut(si);
                blit_loop(&mut head[di], &tail[0], x0, y0, src_x, src_y, cw, ch);
            } else {
                let (head, tail) = self.surfaces.split_at_mut(di);
                blit_loop(&mut tail[0], &head[si], x0, y0, src_x, src_y, cw, ch);
            }
        }
        self.draw_calls += 1;
    }

    fn blit_stretched(
        &mut self,
        dst: SurfaceId,
        dx: i32,
        dy: i32,
        dw: i32,
        dh: i32,
        src: SurfaceId,
        sx: i32,
        sy: i32,
        sw: i32,
        sh: i32,
    ) {
        if dw <= 0 || dh <= 0 || sw <= 0 || sh <= 0 {
            return;
        }
        let clip = self.effective_clip(dst);
        let src_snapshot = self.surfaces[src.index()].clone();
        let dst_fb = &mut self.surfaces[dst.index()];
        let x0 = dx.max(clip.x);
        let y0 = dy.max(clip.y);
        let x1 = (dx + dw).min(clip.x + clip.w);
        let y1 = (dy + dh).min(clip.y + clip.h);
        for py in y0..y1 {
            let v = sy + ((py - dy) * sh) / dh;
            if v < 0 || v >= src_snapshot.height as i32 {
                continue;
            }
            for px in x0..x1 {
                let u = sx + ((px - dx) * sw) / dw;
                if u < 0 || u >= src_snapshot.width as i32 {
                    continue;
                }
                let si = ((v as usize) * (src_snapshot.width as usize) + (u as usize)) * 4;
                dst_fb.set_px(
                    px,
                    py,
                    [
                        src_snapshot.rgba[si],
                        src_snapshot.rgba[si + 1],
                        src_snapshot.rgba[si + 2],
                        src_snapshot.rgba[si + 3],
                    ],
                );
            }
        }
        self.draw_calls += 1;
    }

    fn fill_rect(&mut self, dst: SurfaceId, x: i32, y: i32, w: i32, h: i32, rgba: [u8; 4]) {
        let clip = self.effective_clip(dst);
        let Some((x0, y0, _, _, cw, ch)) = clip.clip_blit(x, y, 0, 0, w, h) else {
            return;
        };
        let fb = &mut self.surfaces[dst.index()];
        fb.fill_rect(x0, y0, cw, ch, rgba);
        self.draw_calls += 1;
    }

    fn draw_lightmap_multiplicative(&mut self, dst: SurfaceId, quads: &[LightQuad]) {
        let clip = self.effective_clip(dst);
        let fb = &mut self.surfaces[dst.index()];
        for q in quads {
            if q.w <= 0 || q.h <= 0 {
                continue;
            }
            let x0 = q.x.max(clip.x);
            let y0 = q.y.max(clip.y);
            let x1 = (q.x + q.w).min(clip.x + clip.w);
            let y1 = (q.y + q.h).min(clip.y + clip.h);
            let [c00, c10, c11, c01] = q.corners;
            let inv_w = 1.0_f32 / (q.w as f32);
            let inv_h = 1.0_f32 / (q.h as f32);
            for py in y0..y1 {
                let ty = ((py - q.y) as f32 + 0.5) * inv_h;
                let row_off = (py as usize) * (fb.width as usize);
                for px in x0..x1 {
                    let tx = ((px - q.x) as f32 + 0.5) * inv_w;
                    let idx = (row_off + px as usize) * 4;
                    for ch in 0..3 {
                        let top = (c00[ch] as f32) * (1.0 - tx) + (c10[ch] as f32) * tx;
                        let bot = (c01[ch] as f32) * (1.0 - tx) + (c11[ch] as f32) * tx;
                        let lum = (top * (1.0 - ty) + bot * ty).clamp(0.0, 255.0) as u16;
                        fb.rgba[idx + ch] = ((fb.rgba[idx + ch] as u16 * lum) / 255) as u8;
                    }
                }
            }
            self.draw_calls += 1;
        }
    }

    fn present(&mut self, _smooth: bool) -> Result<Option<FrameBuffer>> {
        Ok(Some(self.surfaces[SurfaceId::SCREEN.index()].clone()))
    }
}

#[allow(clippy::too_many_arguments)]
fn blit_loop(
    dst: &mut FrameBuffer,
    src: &FrameBuffer,
    dx: i32,
    dy: i32,
    sx: i32,
    sy: i32,
    w: i32,
    h: i32,
) {
    for row in 0..h {
        let v = sy + row;
        if v < 0 || v >= src.height as i32 {
            continue;
        }
        for col in 0..w {
            let u = sx + col;
            if u < 0 || u >= src.width as i32 {
                continue;
            }
            let si = ((v as usize) * (src.width as usize) + (u as usize)) * 4;
            dst.set_px(
                dx + col,
                dy + row,
                [
                    src.rgba[si],
                    src.rgba[si + 1],
                    src.rgba[si + 2],
                    src.rgba[si + 3],
                ],
            );
        }
    }
}

/// Vulkan-backed `SurfaceBackend` reusing [`VulkanHeadlessPipeline`] (`wgpu::Backends::VULKAN`,
/// strictly zero DirectX) for final GPU upload/present over the 22-surface logical pool.
pub struct VulkanSurfaceBackend {
    pool: SoftwareSurfaceBackend,
    pipeline: VulkanHeadlessPipeline,
}

impl VulkanSurfaceBackend {
    pub fn new(screen_w: u32, screen_h: u32) -> Result<Self> {
        let pipeline = VulkanHeadlessPipeline::new()?;
        Ok(Self {
            pool: SoftwareSurfaceBackend::new(screen_w, screen_h),
            pipeline,
        })
    }

    #[must_use]
    pub fn adapter_name(&self) -> &str {
        self.pipeline.adapter_name()
    }

    /// Uploads RGBA8 pixels into a logical surface slot (e.g. sprite atlas page `6..=21`).
    pub fn upload_surface_texture(
        &mut self,
        dst: SurfaceId,
        x: u32,
        y: u32,
        w: u32,
        h: u32,
        rgba: &[u8],
    ) {
        self.pool.upload_rgba(dst, x, y, w, h, rgba);
    }

    #[must_use]
    pub fn pool(&self) -> &SoftwareSurfaceBackend {
        &self.pool
    }
}

impl SurfaceBackend for VulkanSurfaceBackend {
    fn begin_frame(&mut self) {
        self.pool.begin_frame();
    }

    fn end_frame(&mut self) {
        self.pool.end_frame();
    }

    fn set_clip_rect(&mut self, rect: Option<ClipRect>) {
        self.pool.set_clip_rect(rect);
    }

    fn clear_surface(&mut self, dst: SurfaceId, rgba: [u8; 4]) {
        self.pool.clear_surface(dst, rgba);
    }

    fn blit_rgba(
        &mut self,
        dst: SurfaceId,
        dx: i32,
        dy: i32,
        src: SurfaceId,
        sx: i32,
        sy: i32,
        w: i32,
        h: i32,
    ) {
        self.pool.blit_rgba(dst, dx, dy, src, sx, sy, w, h);
    }

    fn blit_stretched(
        &mut self,
        dst: SurfaceId,
        dx: i32,
        dy: i32,
        dw: i32,
        dh: i32,
        src: SurfaceId,
        sx: i32,
        sy: i32,
        sw: i32,
        sh: i32,
    ) {
        self.pool
            .blit_stretched(dst, dx, dy, dw, dh, src, sx, sy, sw, sh);
    }

    fn fill_rect(&mut self, dst: SurfaceId, x: i32, y: i32, w: i32, h: i32, rgba: [u8; 4]) {
        self.pool.fill_rect(dst, x, y, w, h, rgba);
    }

    fn draw_lightmap_multiplicative(&mut self, dst: SurfaceId, quads: &[LightQuad]) {
        self.pool.draw_lightmap_multiplicative(dst, quads);
    }

    fn present(&mut self, smooth: bool) -> Result<Option<FrameBuffer>> {
        let fb = self.pipeline.render_offscreen(
            self.pool.surface(SurfaceId::SCREEN),
            smooth,
        )?;
        Ok(Some(fb))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn surface_pool_has_22_logical_surfaces_with_expected_dims() {
        let backend = SoftwareSurfaceBackend::new(800, 600);
        assert_eq!(backend.surface(SurfaceId::PRIMARY).width, 800);
        assert_eq!(backend.surface(SurfaceId::SCREEN).height, 600);
        assert_eq!(
            (
                backend.surface(SurfaceId::TEMP).width,
                backend.surface(SurfaceId::TEMP).height
            ),
            (640, 480)
        );
        assert_eq!(
            (
                backend.surface(SurfaceId::SCRATCH).width,
                backend.surface(SurfaceId::SCRATCH).height
            ),
            (64, 64)
        );
        assert_eq!(
            (
                backend.surface(SurfaceId::CACHE).width,
                backend.surface(SurfaceId::CACHE).height
            ),
            (512, 384)
        );
        assert_eq!(
            (
                backend.surface(SurfaceId::AUTOMAP).width,
                backend.surface(SurfaceId::AUTOMAP).height
            ),
            (106, 106)
        );
        for page in 0..16 {
            let sid = SurfaceId::sprite_page(page).expect("valid sprite page");
            assert_eq!(backend.surface(sid).width, 256);
            assert_eq!(backend.surface(sid).height, 256);
        }
        assert!(SurfaceId::sprite_page(16).is_none());
        assert!(SurfaceId::new(22).is_none());
    }

    #[test]
    fn clipping_and_blit_respect_scissor_rect() {
        let mut backend = SoftwareSurfaceBackend::new(32, 32);
        backend.begin_frame();
        backend.clear_surface(SurfaceId::SCREEN, [10, 20, 30, 255]);
        backend.set_clip_rect(Some(ClipRect {
            x: 8,
            y: 8,
            w: 8,
            h: 8,
        }));
        backend.fill_rect(SurfaceId::SCREEN, 0, 0, 32, 32, [200, 100, 50, 255]);

        let fb = backend.surface(SurfaceId::SCREEN);
        // Outside clip remains cleared
        assert_eq!(&fb.rgba[0..4], &[10, 20, 30, 255]);
        // Inside clip filled
        let idx = (10 * 32 + 10) * 4;
        assert_eq!(&fb.rgba[idx..idx + 4], &[200, 100, 50, 255]);
        // Blit from sprite page clipped too
        let sp = SurfaceId::sprite_page(0).unwrap();
        backend.clear_surface(sp, [0, 255, 0, 255]);
        backend.blit_rgba(SurfaceId::SCREEN, 0, 0, sp, 0, 0, 32, 32);
        assert_eq!(&backend.surface(SurfaceId::SCREEN).rgba[0..4], &[10, 20, 30, 255]);
        assert_eq!(
            &backend.surface(SurfaceId::SCREEN).rgba[idx..idx + 4],
            &[0, 255, 0, 255]
        );
        backend.end_frame();
    }

    #[test]
    fn multiplicative_lightmap_darkens_surface_proportionally() {
        let mut backend = SoftwareSurfaceBackend::new(16, 16);
        backend.clear_surface(SurfaceId::TEMP, [200, 100, 255, 255]);
        backend.draw_lightmap_multiplicative(
            SurfaceId::TEMP,
            &[LightQuad {
                x: 0,
                y: 0,
                w: 8,
                h: 8,
                corners: [[128, 128, 0]; 4],
            }],
        );
        let fb = backend.surface(SurfaceId::TEMP);
        let lit = (2 * 640 + 2) * 4;
        assert_eq!(fb.rgba[lit], 100);
        assert_eq!(fb.rgba[lit + 1], 50);
        assert_eq!(fb.rgba[lit + 2], 0);
        // Outside light quad untouched
        let untouched = (10 * 640 + 10) * 4;
        assert_eq!(&fb.rgba[untouched..untouched + 3], &[200, 100, 255]);
    }
}
