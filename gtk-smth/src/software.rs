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

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};

use gtk::{cairo, gdk, glib, graphene, gsk, prelude::*};

/// Whether flights are drawn the cheaper way with the Cairo renderer; off only for
/// measuring and for comparing the two in tests.
static ON: AtomicBool = AtomicBool::new(true);

pub(crate) fn set_on(on: bool) {
    ON.store(on, Ordering::Relaxed);
}

/// See [`set_on`].
pub(crate) fn is_on() -> bool {
    ON.load(Ordering::Relaxed)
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

/// Where `widget` is on the device pixels of GTK's Cairo renderer, for the lighter
/// drawing ([`SharedEffects::Light`](crate::SharedEffects::Light)): drawn by the Cairo
/// renderer at a whole number of device pixels per unit, moved by nothing but a
/// translation from its surface. Unlike [`grid`], any whole scale (and a widget between
/// device pixels) will do, and it doesn't depend on `set_on`.
pub(crate) fn device(widget: &gtk::Widget) -> Option<Device> {
    let native = widget.native()?;
    if !native.renderer()?.is::<gsk::CairoRenderer>() {
        return None;
    }
    let scale = native.surface()?.scale();
    if scale < 1.0 || scale.fract() != 0.0 {
        return None;
    }
    let m = widget.compute_transform(&native)?;
    if !m.is_2d() || m.value(0, 0) != 1.0 || m.value(1, 1) != 1.0 || m.value(0, 1) != 0.0 || m.value(1, 0) != 0.0 {
        return None;
    }
    let (sx, sy) = native.surface_transform();
    let fraction = |v: f64| v - v.floor();
    Some(Device { scale, offset: (fraction((m.value(3, 0) as f64 + sx) * scale), fraction((m.value(3, 1) as f64 + sy) * scale)) })
}

/// A widget's place on the device pixels: how many there are per unit, and where its
/// origin is between two of them (0 to 1, across and down).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Device {
    pub(crate) scale: f64,
    pub(crate) offset: (f64, f64),
}

impl Device {
    /// `x` (in the widget's units, across) on the nearest device pixel edge.
    fn snap_x(&self, x: f64) -> f64 {
        ((x * self.scale + self.offset.0).round() - self.offset.0) / self.scale
    }

    fn snap_y(&self, y: f64) -> f64 {
        ((y * self.scale + self.offset.1).round() - self.offset.1) / self.scale
    }

    /// The largest box of whole device pixels inside `rect`.
    pub(crate) fn inside(&self, rect: &graphene::Rect) -> graphene::Rect {
        let (s, (ox, oy)) = (self.scale, self.offset);
        let x0 = ((rect.x() as f64 * s + ox).ceil() - ox) / s;
        let y0 = ((rect.y() as f64 * s + oy).ceil() - oy) / s;
        let x1 = (((rect.x() + rect.width()) as f64 * s + ox).floor() - ox) / s;
        let y1 = (((rect.y() + rect.height()) as f64 * s + oy).floor() - oy) / s;
        graphene::Rect::new(x0 as f32, y0 as f32, (x1 - x0).max(0.0) as f32, (y1 - y0).max(0.0) as f32)
    }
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
    let data = reference.data().ok()?;
    let pixels: &[u8] = &data;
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

/// The lighter shadow ([`SharedEffects::Light`](crate::SharedEffects::Light)): the
/// shadow of [`shadow`], on whole device pixels and with its corner radius on quarter
/// pixels, put together from one blurred once for its radius, blur and offset and kept.
///
/// The full look ([`shadow_node`]) draws the renderer's own pixels: those depend on
/// where the box's edges are between two device pixels and on the exact radius and
/// opacity, all of which change in every frame of a flight, so its small reference is
/// blurred again in every frame (0.4–0.7 ms, about what GSK's own shadow costs). This
/// one is the same shadow up to half a device pixel of place, an eighth of a pixel of
/// radius (a few pixels under the box's corners differ by up to 16 of 255), the
/// rounding of its opacity (kept pixels are made fainter, not blurred again) and, at
/// scale 2 and more, the renderer's blur for a box between two units (up to 6 of 255).
/// In a flight it blurs once per quarter pixel of radius the first time it is seen.
/// `None` where it can't be put together (corners that aren't all the same, a box
/// smaller than the reference): draw the node then.
pub(crate) fn light_shadow_node(outline: &gsk::RoundedRect, color: &gdk::RGBA, dy: f32, blur: f32, device: Device) -> Option<gsk::RenderNode> {
    let corners = outline.corner();
    let r = corners[0].width();
    if corners.iter().any(|c| c.width() != r || c.height() != r) || blur / 2.0 <= 1.0 || color.alpha() <= 0.0 {
        return None;
    }
    let s = device.scale;
    let b = outline.bounds();
    let (x, y) = (device.snap_x(b.x() as f64), device.snap_y(b.y() as f64));
    let (w, h) = (device.snap_x((b.x() + b.width()) as f64) - x, device.snap_y((b.y() + b.height()) as f64) - y);
    let r = ((r as f64 * s * 4.0).round() / (s * 4.0)).min(w / 2.0).min(h / 2.0).max(0.0);
    let reference = reference(r, dy as f64, blur as f64, s)?;
    // How much longer the large box's sides are, in device pixels.
    let (sw, sh) = (((w - reference.size.0) * s).round(), ((h - reference.size.1) * s).round());
    if sw < 0.0 || sh < 0.0 {
        return None;
    }
    let (sw, sh) = (sw as usize, sh as usize);
    let level = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    let paint = [level(color.red()), level(color.green()), level(color.blue()), level(color.alpha())];
    let textures = textures(&reference, paint);
    // The reference's device pixel (0, 0) goes to the large box's grid here.
    let (ox, oy) = ((x - reference.box_origin.0) * s, (y - reference.box_origin.1) * s);
    let nodes: Vec<gsk::RenderNode> = textures
        .iter()
        .zip(reference.parts(sw, sh))
        .filter_map(|(texture, [dl, dt, dr, db])| {
            let texture = texture.as_ref()?;
            // (An empty piece is left out before its size is worked out: it would be
            // negative.)
            (dr > dl && db > dt).then(|| {
                let rect = graphene::Rect::new(((ox + dl as f64) / s) as f32, ((oy + dt as f64) / s) as f32, ((dr - dl) as f64 / s) as f32, ((db - dt) as f64 / s) as f32);
                gsk::TextureNode::new(texture, &rect).upcast()
            })
        })
        .collect();
    Some(gsk::ContainerNode::new(&nodes).upcast())
}

/// A shadow of an opaque black box, blurred once and kept: the pixels a large box's
/// shadow of the same radius, blur and offset is put together from (see [`shadow`]).
struct Reference {
    /// What it is kept under.
    key: ReferenceKey,
    /// The see-through-to-opaque of each device pixel (the shadow's alpha).
    alpha: Vec<u8>,
    /// Its size in device pixels.
    wd: usize,
    hd: usize,
    /// The box's size and its top left corner, in units of the reference.
    size: (f64, f64),
    box_origin: (f64, f64),
    /// Where it is cut (device pixels): through the middle column and row.
    a: usize,
    b: usize,
    /// The hole in the middle column (rows) and the middle row (columns).
    ty: (usize, usize),
    tx: (usize, usize),
}

impl Reference {
    /// The eight parts as boxes of its pixels (left, top, right, bottom).
    fn sources(&self) -> [[usize; 4]; 8] {
        let (a, b, wd, hd) = (self.a, self.b, self.wd, self.hd);
        let ((ty0, ty1), (tx0, tx1)) = (self.ty, self.tx);
        [
            [0, 0, a + 1, b + 1],
            [a, 0, wd, b + 1],
            [0, b, a + 1, hd],
            [a, b, wd, hd],
            [a, 0, a + 1, ty0],
            [a, ty1, a + 1, hd],
            [0, b, tx0, b + 1],
            [tx1, b, wd, b + 1],
        ]
    }

    /// Where the parts go for a box `sw` and `sh` device pixels wider and taller, in
    /// device pixels from the reference's origin (as in [`shadow_node`]).
    fn parts(&self, sw: usize, sh: usize) -> [[usize; 4]; 8] {
        let (a, b, wd, hd) = (self.a, self.b, self.wd, self.hd);
        let ((ty0, ty1), (tx0, tx1)) = (self.ty, self.tx);
        [
            [0, 0, a + 1, b + 1],
            [a + sw, 0, wd + sw, b + 1],
            [0, b + sh, a + 1, hd + sh],
            [a + sw, b + sh, wd + sw, hd + sh],
            [a + 1, 0, a + sw, ty0],
            [a + 1, ty1 + sh, a + sw, hd + sh],
            [0, b + 1, tx0, b + sh],
            [tx1 + sw, b + 1, wd + sw, b + sh],
        ]
    }
}

type ReferenceKey = (u64, u64, u64, u64);
type TextureKey = (ReferenceKey, [u8; 4]);
/// The eight parts of a reference in one colour.
type Parts = [Option<gdk::Texture>; 8];

thread_local! {
    /// The references blurred so far, the latest last.
    static REFERENCES: RefCell<Vec<(ReferenceKey, Rc<Reference>)>> = const { RefCell::new(Vec::new()) };
    /// The parts of a reference in a colour, the latest last.
    static TEXTURES: RefCell<Vec<(TextureKey, Rc<Parts>)>> = const { RefCell::new(Vec::new()) };
}

/// How many bytes of references and of coloured parts are kept, each: a flight from a
/// corner radius of 12 to 0 meets 48 radii per device pixel per unit, two shadows each.
const KEEP_BYTES: usize = 16 << 20;

/// `v` looked up in `cache` by `key` (and moved to its end), or made by `make` and kept,
/// the oldest going while the kept ones are more than `keep` bytes (`size`).
fn cached<K: PartialEq + Copy, V>(cache: &RefCell<Vec<(K, Rc<V>)>>, key: K, keep: usize, size: impl Fn(&V) -> usize, make: impl FnOnce() -> Option<V>) -> Option<Rc<V>> {
    let mut cache = cache.borrow_mut();
    if let Some(at) = cache.iter().position(|(k, _)| *k == key) {
        let entry = cache.remove(at);
        let value = entry.1.clone();
        cache.push(entry);
        return Some(value);
    }
    let value = Rc::new(make()?);
    let mut total: usize = cache.iter().map(|(_, v)| size(v)).sum::<usize>() + size(&value);
    while total > keep && !cache.is_empty() {
        total -= size(&cache.remove(0).1);
    }
    cache.push((key, value.clone()));
    Some(value)
}

/// The reference for a corner radius `r`, an offset down `dy` and a blur, at `s` device
/// pixels per unit (a whole number).
fn reference(r: f64, dy: f64, blur: f64, s: f64) -> Option<Rc<Reference>> {
    let key = (r.to_bits(), dy.to_bits(), blur.to_bits(), s.to_bits());
    REFERENCES.with(|cache| cached(cache, key, KEEP_BYTES, |r: &Reference| r.alpha.len(), || make_reference(key, r, dy, blur, s)))
}

fn make_reference(key: ReferenceKey, r: f64, dy: f64, blur: f64, s: f64) -> Option<Reference> {
    let reach = blur_reach(blur / 2.0) + 2.0;
    // On whole units. (The renderer's blur steps through device pixels from where the
    // shadow begins: a box between two units at scale 2 is blurred a little
    // differently, by up to 6 of 255 at the shadow's strength.)
    let (left, top) = (reach + 2.0 * dy.abs().ceil() + 4.0, reach + 2.0 * dy.abs().ceil() + 4.0);
    let w = (2.0 * (r + reach) + 5.0).ceil();
    let h = (2.0 * (r + reach) + 2.0 * dy.abs() + 5.0).ceil();
    let outline = gsk::RoundedRect::from_rect(graphene::Rect::new(left as f32, top as f32, w as f32, h as f32), r as f32);
    let node = gsk::OutsetShadowNode::new(&outline, &gdk::RGBA::BLACK, 0.0, dy as f32, 0.0, blur as f32);
    let nb = node.bounds();
    let (x0, y0) = (nb.x().floor() as f64, nb.y().floor() as f64);
    let (x1, y1) = ((nb.x() + nb.width()).ceil() as f64, (nb.y() + nb.height()).ceil() as f64);
    let (wd, hd) = (((x1 - x0) * s) as i32, ((y1 - y0) * s) as i32);
    let mut surface = cairo::ImageSurface::create(cairo::Format::ARgb32, wd, hd).ok()?;
    surface.set_device_scale(s, s);
    surface.set_device_offset(-x0 * s, -y0 * s);
    {
        let cr = cairo::Context::new(&surface).ok()?;
        node.draw(&cr);
    }
    surface.flush();
    let stride = surface.stride() as usize;
    let (wd, hd) = (wd as usize, hd as usize);
    let data = surface.data().ok()?;
    // (ARGB32 in memory order: B, G, R, A on this side of the byte order; black has
    // only its alpha.)
    let at = if cfg!(target_endian = "little") { 3 } else { 0 };
    let alpha: Vec<u8> = (0..hd).flat_map(|row| (0..wd).map(move |col| (row, col))).map(|(row, col)| data[row * stride + col * 4 + at]).collect();
    let a = ((left + w / 2.0 - x0) * s).floor() as usize;
    let b = ((top + h / 2.0 - y0) * s).floor() as usize;
    let ty = clear_run(hd, b, |row| alpha[row * wd + a] == 0);
    let tx = clear_run(wd, a, |col| alpha[b * wd + col] == 0);
    Some(Reference { key, alpha, wd, hd, size: (w, h), box_origin: (left - x0, top - y0), a, b, ty, tx })
}

/// The eight parts of `reference` in `paint` (red, green, blue, alpha: 0 to 255), as
/// textures (`None` for an empty part).
fn textures(reference: &Rc<Reference>, paint: [u8; 4]) -> Rc<Parts> {
    let key = (reference.key, paint);
    TEXTURES.with(|cache| {
        let bytes = |parts: &Parts| parts.iter().flatten().map(|t| t.width() as usize * t.height() as usize * 4).sum();
        cached(cache, key, KEEP_BYTES, bytes, || {
            let mul = |v: u8, by: u8| ((v as u32 * by as u32 + 127) / 255) as u8;
            Some(reference.sources().map(|[l, t, r, b]| {
                if r <= l || b <= t {
                    return None;
                }
                let (pw, ph) = (r - l, b - t);
                let mut bytes = Vec::with_capacity(pw * ph * 4);
                for row in t..b {
                    for &m in &reference.alpha[row * reference.wd + l..row * reference.wd + r] {
                        let alpha = mul(m, paint[3]);
                        bytes.extend_from_slice(&[mul(paint[2], alpha), mul(paint[1], alpha), mul(paint[0], alpha), alpha]);
                    }
                }
                Some(gdk::MemoryTexture::new(pw as i32, ph as i32, gdk::MemoryFormat::B8g8r8a8Premultiplied, &glib::Bytes::from_owned(bytes), pw * 4).upcast())
            }))
        })
    })
    .expect("textures are always made")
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
        pixels_at(node, size, scale, (0.0, 0.0))
    }

    /// `node` drawn with the widget's origin at `offset` device pixels.
    fn pixels_at(node: &gsk::RenderNode, size: (i32, i32), scale: f64, offset: (f64, f64)) -> Vec<u8> {
        let surface = cairo::ImageSurface::create(cairo::Format::ARgb32, (size.0 as f64 * scale) as i32, (size.1 as f64 * scale) as i32).unwrap();
        surface.set_device_scale(scale, scale);
        {
            let cr = cairo::Context::new(&surface).unwrap();
            // (Something under it, as there is on screen.)
            cr.set_source_rgb(0.9, 0.85, 0.8);
            cr.paint().unwrap();
            cr.translate(offset.0 / scale, offset.1 / scale);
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

    /// The lighter shadow: where the box is on whole units with a radius on quarter
    /// device pixels, within one step (of 255) of the renderer's in every pixel (the
    /// opacity is applied to kept pixels); on whole device pixels between two units (at
    /// scale 2), within 6 at the shadows' strength; elsewhere, the same up to half a pixel of place.
    #[test]
    fn the_light_shadow_is_close() {
        let mut cut = 0;
        for scale in [1.0, 2.0, 3.0] {
            for &(x, y, w, h, r) in &[(40.0, 50.0, 300.0, 200.0, 0.0), (41.0, 50.0, 301.0, 188.0, 12.0), (12.5, 30.5, 520.5, 410.5, 7.5), (100.0, 90.0, 180.0, 170.0, 20.0), (-30.0, -20.0, 700.0, 500.0, 3.0)] {
                if [x, y, w, h].iter().any(|v: &f32| (v * scale as f32).fract() != 0.0) {
                    continue;
                }
                let whole = [x, y, w, h].iter().all(|v: &f32| v.fract() == 0.0);
                for &(dy, blur, alpha) in &[(6.0, 24.0, 0.18), (1.0, 4.0, 0.14), (6.0, 24.0, 0.05), (1.0, 4.0, 1.0)] {
                    let outline = gsk::RoundedRect::from_rect(graphene::Rect::new(x, y, w, h), r);
                    let color = gdk::RGBA::new(0.0, 0.0, 0.0, alpha);
                    let size = (800, 640);
                    let renderer = pixels(&gsk::OutsetShadowNode::new(&outline, &color, 0.0, dy, 0.0, blur).upcast(), size, scale);
                    let Some(node) = light_shadow_node(&outline, &color, dy, blur, Device { scale, offset: (0.0, 0.0) }) else { continue };
                    cut += 1;
                    let ours = pixels(&node, size, scale);
                    let worst = renderer.iter().zip(&ours).map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0);
                    // (Between units, the blur's difference grows with the shadow's
                    // strength: 6 at its own, 37 for a shadow that is all black.)
                    assert!(worst <= if whole { 1 } else { 1 + (40.0 * alpha) as u8 }, "off by {worst} for {x} {y} {w} {h} r {r} dy {dy} blur {blur} alpha {alpha} at scale {scale}");
                }
            }
        }
        assert!(cut > 30, "most of them are cut: {cut}");
        // Between device pixels: the same shadow, moved by less than one.
        let outline = gsk::RoundedRect::from_rect(graphene::Rect::new(40.3, 50.6, 300.2, 200.7), 9.7);
        let color = gdk::RGBA::new(0.0, 0.0, 0.0, 0.18);
        let near = gsk::RoundedRect::from_rect(graphene::Rect::new(40.0, 51.0, 301.0, 200.0), 9.75);
        let snapped = pixels(&gsk::OutsetShadowNode::new(&near, &color, 0.0, 6.0, 0.0, 24.0).upcast(), (800, 640), 1.0);
        let ours = pixels(&light_shadow_node(&outline, &color, 6.0, 24.0, Device { scale: 1.0, offset: (0.0, 0.0) }).unwrap(), (800, 640), 1.0);
        let worst = snapped.iter().zip(&ours).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
        assert!(worst <= 1, "off by {worst} from the shadow on whole pixels");
        // A layer between device pixels: the box on whole device pixels there gets the
        // renderer's shadow, in the same place.
        for scale in [1.0, 2.0] {
            for offset in [(1.0, 2.0), (0.5, 0.0), (0.0, 0.25), (0.3, 0.7)] {
                let (x, y) = (40.0 - offset.0 / scale, 50.0 - offset.1 / scale);
                let outline = gsk::RoundedRect::from_rect(graphene::Rect::new(x as f32, y as f32, 300.0, 200.0), 8.0);
                let renderer = pixels_at(&gsk::OutsetShadowNode::new(&outline, &color, 0.0, 6.0, 0.0, 24.0).upcast(), (800, 640), scale, offset);
                let node = light_shadow_node(&outline, &color, 6.0, 24.0, Device { scale, offset }).unwrap();
                let ours = pixels_at(&node, (800, 640), scale, offset);
                let worst = renderer.iter().zip(&ours).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
                // (The renderer blurs a box between device pixels a little
                // differently: up to 2 of 255. Off the grid is 10 and more.)
                assert!(worst <= 2, "off by {worst} at scale {scale}, device offset {offset:?}");
            }
        }
    }

    /// The lighter shadow keeps what it blurred: a flight's frames blur once per radius.
    #[test]
    fn the_light_shadow_is_kept() {
        let device = Device { scale: 1.0, offset: (0.0, 0.0) };
        let shadow = |w: f32, r: f32, alpha: f32| light_shadow_node(&gsk::RoundedRect::from_rect(graphene::Rect::new(10.0, 10.0, w, 300.0), r), &gdk::RGBA::new(0.0, 0.0, 0.0, alpha), 6.0, 24.0, device).unwrap();
        let first = shadow(400.0, 4.0, 0.18);
        let textures = |node: &gsk::RenderNode| -> Vec<gdk::Texture> {
            let c = node.downcast_ref::<gsk::ContainerNode>().unwrap();
            (0..c.n_children()).map(|i| c.child(i).downcast::<gsk::TextureNode>().unwrap().texture()).collect()
        };
        // Another size: the same pieces.
        assert_eq!(textures(&first), textures(&shadow(531.6, 4.1, 0.18)));
        // Another radius or strength: others.
        assert_ne!(textures(&first), textures(&shadow(400.0, 6.0, 0.18)));
        assert_ne!(textures(&first), textures(&shadow(400.0, 4.0, 0.09)));
    }
}

