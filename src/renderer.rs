//! Pure-Rust SDF vector cursor renderer.
//!
//! Renders a razor-sharp, anti-aliased arrow cursor with soft drop shadow directly
//! into a 32-bit straight-alpha BGRA buffer (ready for Win32 `CreateIconIndirect`)
//! with zero external graphics library dependencies.

/// Visual theme for the magnified cursor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CursorStyle {
    /// macOS-style high-contrast black fill with crisp white outline.
    MacDark,
    /// Windows-style crisp white fill with dark outline.
    WinLight,
}

/// Classic balanced pointer arrow polygon in normalized coordinates.
/// Tip (hotspot) is at `(0.0, 0.0)`, total height ~ `0.96`, width ~ `0.62`.
const ARROW_VERTS: [(f32, f32); 7] = [
    (0.00, 0.00), // tip
    (0.00, 0.86), // bottom-left point
    (0.22, 0.66), // inner left notch
    (0.36, 0.96), // tail bottom-left
    (0.50, 0.90), // tail bottom-right
    (0.36, 0.60), // inner right notch
    (0.62, 0.60), // right wing tip
];

/// Maximum hardware/DWM cursor canvas dimension supported reliably on Windows 10/11.
pub const MAX_CURSOR_DIM: i32 = 256;

/// Metrics describing a rendered square cursor bitmap and its hotspot offset.
#[derive(Clone, Copy, Debug)]
pub struct CursorFrameLayout {
    pub size: i32,
    pub arrow_height_px: f32,
    pub hotspot_x: i32,
    pub hotspot_y: i32,
}

/// Compute square canvas dimensions (clamped to `32..=256`) and hotspot offset
/// for a desired arrow height in physical pixels.
pub fn layout_for_height(desired_arrow_height_px: f32) -> CursorFrameLayout {
    // Keep arrow + border + drop shadow comfortably inside MAX_CURSOR_DIM (256px).
    let max_arrow_h = (MAX_CURSOR_DIM as f32) * 0.78;
    let h = desired_arrow_height_px.clamp(16.0, max_arrow_h);

    let border_px = (h * 0.048).clamp(1.5, 7.5);
    let shadow_blur = (h * 0.075).clamp(2.0, 12.0);
    let shadow_ox = h * 0.025;
    let shadow_oy = h * 0.055;

    let pad_left = (border_px + shadow_blur * 0.6 + 2.0).ceil() as i32;
    let pad_top = (border_px + shadow_blur * 0.6 + 2.0).ceil() as i32;
    let pad_right = (border_px + shadow_blur + shadow_ox + 2.0).ceil() as i32;
    let pad_bottom = (border_px + shadow_blur + shadow_oy + 2.0).ceil() as i32;

    let body_w = (h * 0.62).ceil() as i32;
    let body_h = (h * 0.96).ceil() as i32;

    let req_w = pad_left + body_w + pad_right;
    let req_h = pad_top + body_h + pad_bottom;
    let size = req_w.max(req_h).clamp(32, MAX_CURSOR_DIM);

    CursorFrameLayout {
        size,
        arrow_height_px: h,
        hotspot_x: pad_left.clamp(0, size - 1),
        hotspot_y: pad_top.clamp(0, size - 1),
    }
}

/// Render the anti-aliased arrow cursor into `dst_bgra` (straight-alpha BGRA, top-down,
/// length >= `layout.size * layout.size * 4`, ready for `CreateIconIndirect`).
pub fn render_cursor_bgra(dst_bgra: &mut [u8], layout: CursorFrameLayout, style: CursorStyle) {
    let h = layout.arrow_height_px;
    let border_px = (h * 0.048).clamp(1.5, 7.5);
    let shadow_blur = (h * 0.075).clamp(2.0, 12.0);
    let shadow_ox = h * 0.025;
    let shadow_oy = h * 0.055;
    let aa = 0.72f32;

    // Offset polygon slightly so the outer border tip aligns cleanly with hotspot.
    let origin_x = layout.hotspot_x as f32 + border_px * 0.35;
    let origin_y = layout.hotspot_y as f32 + border_px * 0.60;

    let mut verts = [(0.0f32, 0.0f32); 7];
    for i in 0..7 {
        verts[i] = (
            origin_x + ARROW_VERTS[i].0 * h,
            origin_y + ARROW_VERTS[i].1 * h,
        );
    }

    let (fill_r, fill_g, fill_b, border_r, border_g, border_b, shadow_opacity) = match style {
        CursorStyle::MacDark => (0.06f32, 0.06f32, 0.07f32, 1.0f32, 1.0f32, 1.0f32, 0.34f32),
        CursorStyle::WinLight => (1.0f32, 1.0f32, 1.0f32, 0.08f32, 0.08f32, 0.10f32, 0.30f32),
    };

    let dim = layout.size as usize;

    // Precompute bounding box outside which alpha is guaranteed 0.
    let margin = border_px + shadow_blur + shadow_oy.max(shadow_ox) + aa + 1.0;
    let min_x = ((origin_x - margin).floor() as isize).clamp(0, dim as isize) as usize;
    let max_x = ((origin_x + 0.62 * h + margin).ceil() as isize).clamp(0, dim as isize) as usize;
    let min_y = ((origin_y - margin).floor() as isize).clamp(0, dim as isize) as usize;
    let max_y = ((origin_y + 0.96 * h + margin).ceil() as isize).clamp(0, dim as isize) as usize;

    let total_bytes = dim * dim * 4;
    dst_bgra[..total_bytes].fill(0);

    for y in min_y..max_y {
        let py = y as f32 + 0.5;
        let row_offset = y * dim * 4;
        for x in min_x..max_x {
            let px = x as f32 + 0.5;

            let d = sd_polygon(px, py, &verts);
            let d_shadow = sd_polygon(px - shadow_ox, py - shadow_oy, &verts);

            let shadow_a = if d_shadow < border_px + shadow_blur {
                let s =
                    smoothstep(border_px + shadow_blur, border_px - shadow_blur * 0.35, d_shadow);
                shadow_opacity * s * s
            } else {
                0.0
            };

            let border_a = smoothstep(border_px + aa, border_px - aa, d);
            let fill_a = smoothstep(aa, -aa, d);

            if shadow_a <= 0.001 && border_a <= 0.001 && fill_a <= 0.001 {
                continue;
            }

            // Composite in premultiplied space: fill over border over shadow
            let mut pr = 0.0f32;
            let mut pg = 0.0f32;
            let mut pb = 0.0f32;
            let mut pa = shadow_a;

            if border_a > 0.0 {
                let inv = 1.0 - border_a;
                pr = border_r * border_a + pr * inv;
                pg = border_g * border_a + pg * inv;
                pb = border_b * border_a + pb * inv;
                pa = border_a + pa * inv;
            }

            if fill_a > 0.0 {
                let inv = 1.0 - fill_a;
                pr = fill_r * fill_a + pr * inv;
                pg = fill_g * fill_a + pg * inv;
                pb = fill_b * fill_a + pb * inv;
                pa = fill_a + pa * inv;
            }

            if pa <= 0.001 {
                continue;
            }

            // Convert to straight-alpha BGRA for Win32 CreateIconIndirect (32-bit HCURSOR).
            let inv_a = 1.0 / pa;
            let r = (pr * inv_a).clamp(0.0, 1.0);
            let g = (pg * inv_a).clamp(0.0, 1.0);
            let b = (pb * inv_a).clamp(0.0, 1.0);

            let idx = row_offset + x * 4;
            dst_bgra[idx] = (b * 255.0 + 0.5) as u8;
            dst_bgra[idx + 1] = (g * 255.0 + 0.5) as u8;
            dst_bgra[idx + 2] = (r * 255.0 + 0.5) as u8;
            dst_bgra[idx + 3] = (pa.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
        }
    }
}

/// Exact signed distance from `(px, py)` to a closed polygon (negative inside, positive outside).
#[inline]
fn sd_polygon(px: f32, py: f32, verts: &[(f32, f32)]) -> f32 {
    let n = verts.len();
    let mut d = (px - verts[0].0).powi(2) + (py - verts[0].1).powi(2);
    let mut s = 1.0f32;
    let mut j = n - 1;

    for i in 0..n {
        let (vx, vy) = verts[i];
        let (wx, wy) = verts[j];
        let ex = wx - vx;
        let ey = wy - vy;
        let px_v = px - vx;
        let py_v = py - vy;

        let denom = ex * ex + ey * ey;
        let t = if denom > 1e-12 {
            ((px_v * ex + py_v * ey) / denom).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let bx = px_v - ex * t;
        let by = py_v - ey * t;
        d = d.min(bx * bx + by * by);

        let c1 = py >= vy;
        let c2 = py < wy;
        let c3 = ex * py_v > ey * px_v;
        if (c1 && c2 && c3) || (!c1 && !c2 && !c3) {
            s = -s;
        }
        j = i;
    }

    s * d.sqrt()
}

#[inline]
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn polygon_sdf_sign_is_correct() {
        let sq = [(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)];
        assert!(sd_polygon(5.0, 5.0, &sq) < -4.9);
        assert!(sd_polygon(-2.0, 5.0, &sq) > 1.9);
        assert!(sd_polygon(13.0, 5.0, &sq) > 2.9);
    }

    #[test]
    fn rendered_cursor_fits_in_square_256_limit() {
        let layout = layout_for_height(180.0);
        assert!(layout.size >= 32 && layout.size <= MAX_CURSOR_DIM);
        let mut buf = vec![0u8; (layout.size * layout.size * 4) as usize];
        render_cursor_bgra(&mut buf, layout, CursorStyle::MacDark);

        let opaque_count = buf.chunks_exact(4).filter(|px| px[3] == 255).count();
        assert!(opaque_count > 1000, "cursor should have substantial solid body");
    }
}
