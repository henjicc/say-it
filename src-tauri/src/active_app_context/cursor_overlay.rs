//! 智能助手看屏截图的光标高亮底与矢量光标合成器（仅用于多模态看屏，不参与 OCR 截图）。

use image::RgbaImage;

/// 将屏幕坐标系中的光标位置映射到截图内的像素坐标 `(x, y)`。
/// 仅当光标实际落在目标窗口截取区域内时返回 `Some`，避免把窗外光标误画到窗口边缘。
pub(crate) fn map_cursor_to_image(
    cursor: (f64, f64),
    bounds_left: f64,
    bounds_top: f64,
    bounds_width: f64,
    bounds_height: f64,
    image_width: u32,
    image_height: u32,
) -> Option<(f32, f32)> {
    if !cursor.0.is_finite()
        || !cursor.1.is_finite()
        || !bounds_left.is_finite()
        || !bounds_top.is_finite()
        || !bounds_width.is_finite()
        || !bounds_height.is_finite()
        || bounds_width <= 0.0
        || bounds_height <= 0.0
        || image_width == 0
        || image_height == 0
    {
        return None;
    }
    let rel_x = (cursor.0 - bounds_left) / bounds_width;
    let rel_y = (cursor.1 - bounds_top) / bounds_height;
    if !(0.0..1.0).contains(&rel_x) || !(0.0..1.0).contains(&rel_y) {
        return None;
    }
    Some((
        (rel_x * image_width as f64) as f32,
        (rel_y * image_height as f64) as f32,
    ))
}

/// 在光标热点 `(cx, cy)` 下方绘制半透明荧光黄圆底 + 醒目琥珀橙描边环：
/// 兼顾亮色/暗色界面可见性，同时保持圆底内文字清晰可读，便于多模态模型定位光标指向内容。
pub(crate) fn draw_cursor_highlight_backdrop(img: &mut RgbaImage, cx: f32, cy: f32) {
    let width = img.width();
    let height = img.height();
    if width == 0 || height == 0 || !cx.is_finite() || !cy.is_finite() {
        return;
    }
    let min_dim = width.min(height) as f32;
    let radius = (min_dim * 0.028).clamp(18.0, 26.0);
    let ring_width = 2.4_f32;
    let glow_width = 2.5_f32;
    let total_r = radius + glow_width;

    let min_x = (cx - total_r - 1.0).floor().max(0.0) as u32;
    let max_x = (cx + total_r + 1.0).ceil().min((width - 1) as f32) as u32;
    let min_y = (cy - total_r - 1.0).floor().max(0.0) as u32;
    let max_y = (cy + total_r + 1.0).ceil().min((height - 1) as f32) as u32;

    let inner_r = radius - ring_width * 0.5;
    let half_ring = ring_width * 0.5;

    for py in min_y..=max_y {
        let dy = (py as f32 + 0.5) - cy;
        for px in min_x..=max_x {
            let dx = (px as f32 + 0.5) - cx;
            let dist = dx.hypot(dy);
            if dist > total_r + 0.5 {
                continue;
            }
            let pixel = img.get_pixel_mut(px, py);

            let fill_cov = (inner_r + 0.5 - dist).clamp(0.0, 1.0);
            if fill_cov > 0.0 {
                let t = (dist / inner_r.max(1.0)).clamp(0.0, 1.0);
                let alpha = (0.42 - 0.06 * t) * fill_cov;
                blend_over(pixel, [255, 224, 38], alpha);
            }

            let ring_dist = (dist - inner_r).abs();
            let ring_cov = (half_ring + 0.5 - ring_dist).clamp(0.0, 1.0);
            if ring_cov > 0.0 {
                blend_over(pixel, [245, 124, 0], 0.92 * ring_cov);
            } else if dist > radius && dist < total_r {
                let g = 1.0 - (dist - radius) / glow_width;
                blend_over(pixel, [255, 160, 0], 0.30 * g * g);
            }
        }
    }
}

/// 在热点 `(hx, hy)` 绘制带深色描边的白色矢量箭头光标（尖端精确锚定于 `(hx, hy)`）。
pub(crate) fn draw_arrow_cursor(img: &mut RgbaImage, hx: f32, hy: f32) {
    const BASE_POLY: [(f32, f32); 7] = [
        (0.0, 0.0),
        (0.0, 20.5),
        (4.9, 15.8),
        (8.4, 22.8),
        (11.2, 21.4),
        (7.7, 14.5),
        (14.5, 14.5),
    ];

    let width = img.width();
    let height = img.height();
    if width == 0 || height == 0 || !hx.is_finite() || !hy.is_finite() {
        return;
    }
    let scale = cursor_visual_scale(width, height);
    let mut poly = [(0.0_f32, 0.0_f32); 7];
    for (idx, &(vx, vy)) in BASE_POLY.iter().enumerate() {
        poly[idx] = (hx + vx * scale, hy + vy * scale);
    }

    let outline = 1.35 * scale;
    let pad = outline + 2.0;
    let min_x = (hx - pad).floor().max(0.0) as u32;
    let max_x = (hx + 15.0 * scale + pad)
        .ceil()
        .min((width - 1) as f32) as u32;
    let min_y = (hy - pad).floor().max(0.0) as u32;
    let max_y = (hy + 23.5 * scale + pad)
        .ceil()
        .min((height - 1) as f32) as u32;

    for py in min_y..=max_y {
        let sample_y = py as f32 + 0.5;
        for px in min_x..=max_x {
            let sample_x = px as f32 + 0.5;
            let sd = signed_distance_polygon(sample_x, sample_y, &poly);
            if sd > outline + 0.75 {
                continue;
            }
            let pixel = img.get_pixel_mut(px, py);
            let outline_cov = (outline + 0.5 - sd).clamp(0.0, 1.0);
            if outline_cov > 0.0 {
                blend_over(pixel, [17, 24, 39], 0.96 * outline_cov);
            }
            let fill_cov = (0.35 - sd).clamp(0.0, 1.0);
            if fill_cov > 0.0 {
                blend_over(pixel, [255, 255, 255], fill_cov);
            }
        }
    }
}

/// 在热点 `(cx, cy)` 绘制高对比度工字文本光标（白边 + 深色内芯，避免纯反色 1px 细线在截图里发虚）。
pub(crate) fn draw_ibeam_cursor(img: &mut RgbaImage, cx: f32, cy: f32) {
    let width = img.width();
    let height = img.height();
    if width == 0 || height == 0 || !cx.is_finite() || !cy.is_finite() {
        return;
    }
    let s = cursor_visual_scale(width, height);
    let half_h = 10.5 * s;
    let half_serif = 4.4 * s;
    let outer_r = 2.35 * s;
    let inner_r = 1.05 * s;

    let min_x = (cx - half_serif - outer_r - 1.5).floor().max(0.0) as u32;
    let max_x = (cx + half_serif + outer_r + 1.5)
        .ceil()
        .min((width - 1) as f32) as u32;
    let min_y = (cy - half_h - outer_r - 1.5).floor().max(0.0) as u32;
    let max_y = (cy + half_h + outer_r + 1.5)
        .ceil()
        .min((height - 1) as f32) as u32;

    for py in min_y..=max_y {
        let y = (py as f32 + 0.5) - cy;
        for px in min_x..=max_x {
            let x = (px as f32 + 0.5) - cx;
            let d_stem = distance_to_segment(x, y, 0.0, -half_h, 0.0, half_h);
            let d_top = distance_to_segment(x, y, -half_serif, -half_h, half_serif, -half_h);
            let d_bottom = distance_to_segment(x, y, -half_serif, half_h, half_serif, half_h);
            let dist = d_stem.min(d_top).min(d_bottom);
            if dist > outer_r + 0.75 {
                continue;
            }
            let pixel = img.get_pixel_mut(px, py);
            let outer_cov = (outer_r + 0.5 - dist).clamp(0.0, 1.0);
            if outer_cov > 0.0 {
                blend_over(pixel, [255, 255, 255], 0.96 * outer_cov);
            }
            let inner_cov = (inner_r + 0.5 - dist).clamp(0.0, 1.0);
            if inner_cov > 0.0 {
                blend_over(pixel, [17, 24, 39], inner_cov);
            }
        }
    }
}

fn cursor_visual_scale(width: u32, height: u32) -> f32 {
    (width.min(height) as f32 * 0.0016).clamp(1.0, 1.25)
}

#[inline]
fn blend_over(dst: &mut image::Rgba<u8>, src_rgb: [u8; 3], alpha: f32) {
    let a = alpha.clamp(0.0, 1.0);
    if a <= 0.0 {
        return;
    }
    let inv = 1.0 - a;
    dst.0[0] = (src_rgb[0] as f32 * a + dst.0[0] as f32 * inv)
        .round()
        .clamp(0.0, 255.0) as u8;
    dst.0[1] = (src_rgb[1] as f32 * a + dst.0[1] as f32 * inv)
        .round()
        .clamp(0.0, 255.0) as u8;
    dst.0[2] = (src_rgb[2] as f32 * a + dst.0[2] as f32 * inv)
        .round()
        .clamp(0.0, 255.0) as u8;
    dst.0[3] = 255;
}

fn distance_to_segment(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let abx = bx - ax;
    let aby = by - ay;
    let denom = abx * abx + aby * aby;
    let t = if denom > 1e-6 {
        ((px - ax) * abx + (py - ay) * aby) / denom
    } else {
        0.0
    }
    .clamp(0.0, 1.0);
    let qx = ax + abx * t;
    let qy = ay + aby * t;
    (px - qx).hypot(py - qy)
}

fn signed_distance_polygon(px: f32, py: f32, poly: &[(f32, f32)]) -> f32 {
    let mut min_dist = f32::INFINITY;
    let mut inside = false;
    let len = poly.len();
    for i in 0..len {
        let (ax, ay) = poly[i];
        let (bx, by) = poly[(i + 1) % len];
        let d = distance_to_segment(px, py, ax, ay, bx, by);
        if d < min_dist {
            min_dist = d;
        }
        let crosses_y = (ay > py) != (by > py);
        if crosses_y {
            let x_intersect = ax + (py - ay) * (bx - ax) / (by - ay);
            if px < x_intersect {
                inside = !inside;
            }
        }
    }
    if inside {
        -min_dist
    } else {
        min_dist
    }
}

#[cfg(test)]
mod tests {
    use super::{
        draw_arrow_cursor, draw_cursor_highlight_backdrop, draw_ibeam_cursor, map_cursor_to_image,
    };
    use image::{Rgba, RgbaImage};

    #[test]
    fn map_cursor_maps_scaled_coordinates_and_rejects_outside_points() {
        let mapped = map_cursor_to_image((600.0, 350.0), 100.0, 50.0, 2000.0, 1000.0, 1280, 640);
        assert_eq!(mapped, Some((320.0, 192.0)));

        // 负坐标（副屏在主屏左侧）同样正常映射。
        let negative_monitor =
            map_cursor_to_image((-500.0, 200.0), -1000.0, 0.0, 1000.0, 800.0, 1000, 800);
        assert_eq!(negative_monitor, Some((500.0, 200.0)));

        // 光标落在目标窗口外时必须返回 None，不得钳制到边缘。
        assert_eq!(
            map_cursor_to_image((99.0, 350.0), 100.0, 50.0, 2000.0, 1000.0, 1280, 640),
            None
        );
        assert_eq!(
            map_cursor_to_image((2100.0, 350.0), 100.0, 50.0, 2000.0, 1000.0, 1280, 640),
            None
        );
    }

    #[test]
    fn highlight_backdrop_tints_hotspot_without_obliterating_background_or_far_pixels() {
        let mut img = RgbaImage::from_pixel(400, 300, Rgba([24, 32, 48, 255]));
        draw_cursor_highlight_backdrop(&mut img, 200.0, 150.0);

        // 中心应叠加半透明暖黄底：亮度显著上升，且仍保留原底色通道贡献（非不透明遮死）。
        let center = img.get_pixel(200, 150).0;
        assert!(center[0] > 100 && center[1] > 90 && center[0] < 200);
        assert_eq!(center[3], 255);

        // 远离光标的像素应保持完全不变。
        assert_eq!(img.get_pixel(10, 10).0, [24, 32, 48, 255]);
    }

    #[test]
    fn arrow_and_ibeam_cursors_render_high_contrast_pixels_on_highlight_backdrop() {
        let mut dark = RgbaImage::from_pixel(400, 300, Rgba([18, 20, 26, 255]));
        draw_cursor_highlight_backdrop(&mut dark, 120.0, 100.0);
        draw_arrow_cursor(&mut dark, 120.0, 100.0);
        // 箭头内部（尖端右下方偏内）应渲染为纯白。
        assert_eq!(dark.get_pixel(124, 111).0, [255, 255, 255, 255]);

        let mut light = RgbaImage::from_pixel(400, 300, Rgba([250, 250, 250, 255]));
        draw_cursor_highlight_backdrop(&mut light, 220.0, 140.0);
        draw_ibeam_cursor(&mut light, 220.0, 140.0);
        // 工字光标中心主干应为高对比深色。
        let stem = light.get_pixel(220, 140).0;
        assert!(stem[0] < 40 && stem[1] < 45 && stem[2] < 60);
    }
}
