//! Shared element flights with GTK's Cairo renderer (software rendering): drawing the
//! container transform's shadow without blurring a whole page's outline in every frame.
//!
//! The Cairo renderer draws an outset shadow (`GskOutsetShadowNode`) in nine parts: the
//! four corners from blurred masks it keeps for each corner radius, the four sides blurred
//! across, the rest filled. Under a container transform the box changes size and corner
//! radius in every frame, so every frame misses the masks and blurs the corners again,
//! and the sides are drawn under a clip of the whole outline with the box cut out: about
//! 2 ms a frame for the box of a page, the largest part of what a container transform
//! costs with software rendering.
//!
//! [`shadow`] draws the same pixels another way. Away from its corners a shadow is the
//! same along each side: every column of its top and bottom sides is the same, and every
//! row of its left and right sides. So the renderer's own drawing of a smaller shadow, of
//! the same corner radius, blur and offset and at the same place on the pixel grid (its
//! corners on the same fractions of a pixel), cut through the middle of each side and put
//! together with the middle column and row repeated, is the shadow of the large box,
//! pixel for pixel. Only the small one is blurred. A box too small to be cut is drawn by
//! the renderer as it is.

use std::sync::atomic::{AtomicBool, Ordering};

use gtk::{cairo, gdk, glib, graphene, gsk, prelude::*};

/// Whether flights are drawn the cheaper way with the Cairo renderer; off only for
/// measuring and for comparing the two in tests.
static ON: AtomicBool = AtomicBool::new(true);

pub(crate) fn set_on(on: bool) {
    ON.store(on, Ordering::Relaxed);
}

/// The pixel grid `widget` is drawn on, if it is drawn by GTK's Cairo renderer at whole
/// device pixels: the surface's scale (1, 2 or 4, see [`exact`]) and nothing but a
/// translation by whole device pixels from the widget to the surface. `None` otherwise
/// (GPU renderers, other scales), and while switched off.
pub(crate) fn grid(widget: &gtk::Widget) -> Option<f64> {
    if !ON.load(Ordering::Relaxed) {
        return None;
    }
    let native = widget.native()?;
    if !native.renderer()?.is::<gsk::CairoRenderer>() {
        return None;
    }
    let scale = native.surface()?.scale();
    if !exact(scale) {
        return None;
    }
    let m = widget.compute_transform(&native)?;
    let whole = |v: f64| (v * scale - (v * scale).round()).abs() < 1e-3;
    if !m.is_2d() || m.value(0, 0) != 1.0 || m.value(1, 1) != 1.0 || m.value(0, 1) != 0.0 || m.value(1, 0) != 0.0 {
        return None;
    }
    let (sx, sy) = native.surface_transform();
    (whole(m.value(3, 0) as f64 + sx) && whole(m.value(3, 1) as f64 + sy)).then_some(scale)
}

/// Whether the shadow comes out the same, pixel for pixel, when it is put together at
/// `scale`: pixman steps through a scaled image in sixteenths of sixteen bits, which is
/// exact for 1, 2 and 4 device pixels per unit and not for 3 or fractional scales
/// (there the renderer's own rounding depends on where a run of pixels starts).
fn exact(scale: f64) -> bool {
    matches!(scale, 1.0 | 2.0 | 4.0)
}

/// The number of pixels a blur of `radius` reaches beyond what it blurs, as GSK counts
/// them (`gsk_cairo_blur_compute_pixels`).
fn blur_reach(radius: f64) -> f64 {
    (radius * (3.0 * (2.0 * std::f64::consts::PI).sqrt() / 4.0) * 1.5 + 0.5).floor()
}

/// Append an outset shadow of `outline` (one corner radius for all four corners), `dy`
/// down and blurred by `blur`, in `color`, the way the Cairo renderer draws a
/// `GskOutsetShadowNode` of these on a grid of `scale` device pixels per unit (see the
/// module docs). `false` when it can't be done this way (a box too small to cut, corners
/// that aren't all the same): append the node then.
pub(crate) fn shadow(snapshot: &gtk::Snapshot, outline: &gsk::RoundedRect, color: &gdk::RGBA, dy: f32, blur: f32, scale: f64) -> bool {
    match shadow_node(outline, color, dy, blur, scale) {
        Some(node) => {
            snapshot.append_node(&node);
            true
        }
        None => false,
    }
}

/// The shadow of [`shadow`] as a render node.
pub(crate) fn shadow_node(outline: &gsk::RoundedRect, color: &gdk::RGBA, dy: f32, blur: f32, scale: f64) -> Option<gsk::RenderNode> {
    let corners = outline.corner();
    let r = corners[0].width();
    if !exact(scale) || corners.iter().any(|c| c.width() != r || c.height() != r) || blur / 2.0 <= 1.0 || color.alpha() <= 0.0 {
        return None;
    }
    let b = outline.bounds();
    let (x, y, w, h) = (b.x() as f64, b.y() as f64, b.width() as f64, b.height() as f64);
    let (r, dy, s) = (r as f64, dy as f64, scale);
    // (A little more than the blur reaches: the middle of each side is beyond the
    // corners' blur and the hole's rounding.)
    let reach = blur_reach(blur as f64 / 2.0) + 2.0;
    let min_w = 2.0 * (r + reach) + 4.0;
    let min_h = 2.0 * (r + reach) + 2.0 * dy.abs() + 4.0;
    if w < min_w + 1.0 || h < min_h + 1.0 {
        return None;
    }
    // The small one: the same fractions of a pixel at all four edges, whole units
    // narrower and lower, near the origin.
    let (kw, kh) = ((w - min_w).floor(), (h - min_h).floor());
    let margin = reach + 2.0 * dy.abs().ceil() + 4.0;
    let (shift_x, shift_y) = (x.floor() - margin, y.floor() - margin);
    let small = gsk::RoundedRect::from_rect(graphene::Rect::new((x - shift_x) as f32, (y - shift_y) as f32, (w - kw) as f32, (h - kh) as f32), r as f32);
    let node = gsk::OutsetShadowNode::new(&small, color, 0.0, dy as f32, 0.0, blur);
    let nb = node.bounds();
    let (x0, y0) = (nb.x().floor() as f64, nb.y().floor() as f64);
    let (x1, y1) = ((nb.x() + nb.width()).ceil() as f64, (nb.y() + nb.height()).ceil() as f64);
    let (wd, hd) = (((x1 - x0) * s) as i32, ((y1 - y0) * s) as i32);
    let mut reference = cairo::ImageSurface::create(cairo::Format::ARgb32, wd, hd).ok()?;
    reference.set_device_scale(s, s);
    reference.set_device_offset(-x0 * s, -y0 * s);
    {
        let cr = cairo::Context::new(&reference).ok()?;
        node.draw(&cr);
    }
    reference.flush();
    let stride = reference.stride() as usize;
    let pixels = reference.data().ok()?.to_vec();
    // The cuts, in its pixels: through the middle of each side.
    let a = (((x - shift_x) + (w - kw) / 2.0 - x0) * s).floor() as usize;
    let bb = (((y - shift_y) + (h - kh) / 2.0 - y0) * s).floor() as usize;
    let (wd, hd) = (wd as usize, hd as usize);
    // Where the middle column and row are see-through (the hole the shadow leaves where
    // the box is): the long sides are drawn only where they aren't.
    let clear = |x: usize, y: usize| pixels[y * stride + x * 4..][..4] == [0, 0, 0, 0];
    let (ty0, ty1) = clear_run(hd, bb, |y| clear(a, y));
    let (tx0, tx1) = clear_run(wd, a, |x| clear(x, bb));
    // Where it goes on the large box's grid (device pixels of the widget's
    // coordinates): its left and top parts at `(ox, oy)`, its right and bottom parts
    // `(kw, kh)` units further.
    let (ox, oy) = ((x0 + shift_x) * s, (y0 + shift_y) * s);
    let (sw, sh) = ((kw * s) as usize, (kh * s) as usize);
    // The parts: a box of its pixels (left, top, right, bottom), and the box of the
    // large one's device pixels it goes to (stretched when it is one pixel wide or
    // high). Columns of the large one: [0, a] from the small one, (a, a + sw) its
    // column a, [a + sw, wd + sw) its columns from a on; rows the same way.
    let parts = [
        // The corners, as they are.
        ([0, 0, a + 1, bb + 1], [0, 0, a + 1, bb + 1]),
        ([a, 0, wd, bb + 1], [a + sw, 0, wd + sw, bb + 1]),
        ([0, bb, a + 1, hd], [0, bb + sh, a + 1, hd + sh]),
        ([a, bb, wd, hd], [a + sw, bb + sh, wd + sw, hd + sh]),
        // The top and bottom sides: the middle column stretched across, above and
        // below the hole.
        ([a, 0, a + 1, ty0], [a + 1, 0, a + sw, ty0]),
        ([a, ty1, a + 1, hd], [a + 1, ty1 + sh, a + sw, hd + sh]),
        // The left and right sides: the middle row stretched down, beside the hole.
        ([0, bb, tx0, bb + 1], [0, bb + 1, tx0, bb + sh]),
        ([tx1, bb, wd, bb + 1], [tx1 + sw, bb + 1, wd + sw, bb + sh]),
    ];
    // Texture nodes: the Cairo renderer paints a Cairo node through an image as large
    // as the node, a texture through a copy of the texture, which is small here.
    let mut nodes: Vec<gsk::RenderNode> = Vec::new();
    for ([l, t, r, b], [dl, dt, dr, db]) in parts {
        if r <= l || b <= t || dr <= dl || db <= dt {
            continue;
        }
        let (pw, ph) = (r - l, b - t);
        let mut bytes = Vec::with_capacity(pw * ph * 4);
        for row in t..b {
            bytes.extend_from_slice(&pixels[row * stride + l * 4..][..pw * 4]);
        }
        let texture = gdk::MemoryTexture::new(pw as i32, ph as i32, gdk::MemoryFormat::B8g8r8a8Premultiplied, &glib::Bytes::from_owned(bytes), pw * 4);
        let rect = graphene::Rect::new(((ox + dl as f64) / s) as f32, ((oy + dt as f64) / s) as f32, ((dr - dl) as f64 / s) as f32, ((db - dt) as f64 / s) as f32);
        nodes.push(gsk::TextureNode::new(&texture, &rect).upcast());
    }
    Some(gsk::ContainerNode::new(&nodes).upcast())
}

/// The see-through run of the pixels `0..n` of a column or row (`clear(k)`: pixel `k`
/// is see-through) that has pixel `at` in it: its first pixel and the one after its
/// last (`(at + 1, at + 1)`, empty, when pixel `at` isn't see-through). Through the
/// middle of a shadow that run is the hole the box leaves.
fn clear_run(n: usize, at: usize, clear: impl Fn(usize) -> bool) -> (usize, usize) {
    if !clear(at) {
        return (at + 1, at + 1);
    }
    let (mut first, mut end) = (at, at + 1);
    while first > 0 && clear(first - 1) {
        first -= 1;
    }
    while end < n && clear(end) {
        end += 1;
    }
    (first, end)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `node` drawn with Cairo, the way GTK's Cairo renderer draws it, on a surface of
    /// `size` units at `scale` device pixels per unit.
    fn pixels(node: &gsk::RenderNode, size: (i32, i32), scale: f64) -> Vec<u8> {
        let surface = cairo::ImageSurface::create(cairo::Format::ARgb32, (size.0 as f64 * scale) as i32, (size.1 as f64 * scale) as i32).unwrap();
        surface.set_device_scale(scale, scale);
        {
            let cr = cairo::Context::new(&surface).unwrap();
            // (Something under it, as there is on screen.)
            cr.set_source_rgb(0.9, 0.85, 0.8);
            cr.paint().unwrap();
            node.draw(&cr);
        }
        surface.flush();
        let stride = surface.stride() as usize;
        let (w, h) = (surface.width() as usize, surface.height() as usize);
        let data = surface.take_data().unwrap();
        (0..h).flat_map(|y| data[y * stride..y * stride + w * 4].to_vec()).collect()
    }

    #[test]
    fn the_same_pixels_as_the_renderer() {
        let mut cut = 0;
        for scale in [1.0, 2.0, 4.0] {
            for &(x, y, w, h, r) in &[
                (40.0, 50.0, 300.0, 200.0, 0.0),
                (40.3, 50.7, 301.4, 188.2, 12.0),
                (12.5, 30.25, 520.75, 410.6, 7.3),
                (-30.6, -20.2, 700.0, 500.0, 3.1),
                (100.0, 90.0, 180.0, 170.0, 20.0),
                (55.1, 61.9, 120.0, 60.0, 12.0),
            ] {
                for &(dy, blur, alpha) in &[(6.0, 24.0, 0.18), (1.0, 4.0, 0.14), (6.0, 24.0, 0.07), (1.0, 4.0, 1.0)] {
                    let outline = gsk::RoundedRect::from_rect(graphene::Rect::new(x, y, w, h), r);
                    let color = gdk::RGBA::new(0.0, 0.0, 0.0, alpha);
                    let size = (800, 640);
                    let renderer = pixels(&gsk::OutsetShadowNode::new(&outline, &color, 0.0, dy, 0.0, blur).upcast(), size, scale);
                    let Some(node) = shadow_node(&outline, &color, dy, blur, scale) else { continue };
                    cut += 1;
                    let ours = pixels(&node, size, scale);
                    let differ = renderer.iter().zip(&ours).filter(|(a, b)| a != b).count();

                    assert_eq!(differ, 0, "{differ} bytes differ for {x} {y} {w} {h} r {r} dy {dy} blur {blur} alpha {alpha} at scale {scale}");
                }
            }
        }
        assert!(cut > 40, "most of them are cut: {cut}");
    }
}
