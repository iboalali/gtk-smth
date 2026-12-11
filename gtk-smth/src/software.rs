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
//!
//! [`kept_shadow_node`] goes one step further for a box whose corners and radius move in
//! every frame (a container transform's flight): it keeps the renderer's own drawings of
//! a shadow for each corner radius on a whole unit, with its edges at a few fixed
//! fractions of a device pixel, and mixes the two drawings each pixel lies between, by
//! where the box's edges and its radius fall between them. Only the pixels where those
//! drawings differ are mixed; the rest are copied. The drawings are rendered between
//! frames, when there is time before the next one; until they are there, the frame
//! draws the shadow as [`shadow`] does. Against the renderer's live drawing it is off by
//! up to 6–8 of 255 in a channel, at the edges of a rounded corner's mask, 0.01 on
//! average (exact on whole units).

use std::cell::{Cell, RefCell};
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
    place(widget)
}

/// Where `widget` is on the device pixels of its surface, with any renderer: as
/// [`device`] (a whole scale, nothing but a translation from the surface), but not only
/// for the Cairo renderer.
pub(crate) fn place(widget: &gtk::Widget) -> Option<Device> {
    let native = widget.native()?;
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

/// GSK draws shadows with Cairo from a cache of corners kept in a static table without a
/// lock: tests that draw shadows take turns.
#[cfg(test)]
pub(crate) static GSK_SHADOWS: std::sync::Mutex<()> = std::sync::Mutex::new(());

// The full look kept from frame to frame.
//
// [`shadow_node`] blurs its small reference again in every frame of a flight (the box's
// edges fall on new fractions of a device pixel, its corner radius and strength change),
// 0.4–0.5 ms a frame for the two shadows of a page's box. [`kept_shadow_node`] puts the
// same shadow together from references drawn by GSK once and kept: for each corner radius
// (on a grid of `RADIUS_STEP`), the box's edges at a few fractions of a unit (the device
// pixels' edges, and the ends of a unit, see `kept_point`). Between two fractions GSK's
// drawing is close to linear: a side is a blurred antialiased edge, linear in its
// coverage; a corner is a mask GSK keeps for the radius and draws on whole units
// (`floor` for the left and top corners, `ceil` for the right and bottom ones, so the
// fractions of a right or bottom edge run from above 0 to 1); the box is cut out of it
// with an antialiased clip, linear along a straight edge. So each corner is the
// references' corners mixed by the fractions of its two edges (and of the radius between
// two of the grid), each side the references' middle row or column mixed by its edge's,
// and coloured with the shadow's colour. Only the pixels where the references differ are
// mixed in a frame; the rest are copied.
//
// One more thing is GSK's (cairo's): with no corner radius the box's outline is
// rectilinear, and cairo masks through a rectilinear clip box by box, so on the device
// row a top or bottom edge crosses, the part outside the box gets only the coverage of
// the box drawn last on that row, `1 - t` of it (`t` how far into the row the edge is),
// not all of it. That row is drawn the same way here.

/// Whether the full look is drawn from kept references; off only for tests (with the
/// shadows from images off, `SMTH_SCALED_SHADOWS=0`, it is off too).
static KEPT_ON: AtomicBool = AtomicBool::new(true);

pub(crate) fn set_kept_on(on: bool) {
    KEPT_ON.store(on, Ordering::Relaxed);
}

/// The corner radii references are kept for are whole multiples of this (units); a
/// radius between two is drawn from both.
const RADIUS_STEP: f64 = 1.0;
/// How many bytes of references are kept (the oldest used go first).
const KEPT_BYTES: usize = 32 << 20;
/// What rendering a reference costs is guessed as this, per device pixel, until one was
/// timed (µs).
const KEPT_FIRST_GUESS_US: f64 = 0.02;

/// The fraction of a unit an edge is at in reference `i` of `s` device pixels per unit:
/// 0 the exact end of a unit (0 for a left or top edge, 1 for a right or bottom one,
/// `high`), then from just past the unit's start to just before its end, through the
/// device pixels' edges.
fn kept_point(s: f64, high: bool, i: usize) -> f64 {
    if i == 0 {
        return if high { 1.0 } else { 0.0 };
    }
    match i - 1 {
        0 => 1.0 / 256.0,
        k if k as f64 >= s => 255.0 / 256.0,
        k => k as f64 / s,
    }
}

/// Where an edge at `e` (units) is among the references' points: its whole unit (the one
/// it starts, or for a right or bottom edge, `high`, the one it ends), the reference
/// before it and how far it is on to the next (0 to 1; 0 alone on an exact end).
fn kept_bracket(e: f64, s: f64, high: bool) -> (f64, usize, f64) {
    let unit = if high { e.ceil() - 1.0 } else { e.floor() };
    let f = e - unit;
    if (high && f >= 1.0) || (!high && f <= 0.0) {
        return (unit, 0, 0.0);
    }
    let k = (f * s).floor().clamp(0.0, s - 1.0) as usize;
    let (p0, p1) = (kept_point(s, high, k + 1), kept_point(s, high, k + 2));
    (unit, k + 1, ((f - p0) / (p1 - p0)).clamp(0.0, 1.0))
}

/// How the references of one size are laid out: the box's left and top edges (units, at
/// fraction 0) and its size from those to the right and bottom edges at fraction 0 of
/// their units; the surface's origin (units) and size (device pixels); the middle column
/// and row they are cut through.
#[derive(Clone, Copy, PartialEq, Debug)]
struct KeptLayout {
    left: f64,
    top: f64,
    w: f64,
    h: f64,
    x0: f64,
    y0: f64,
    wd: usize,
    hd: usize,
    a: usize,
    b: usize,
}

fn kept_layout(rc: f64, dy: f64, blur: f64, s: f64) -> KeptLayout {
    let reach = blur_reach(blur / 2.0) + 2.0;
    let margin = reach + 2.0 * dy.abs().ceil() + 4.0;
    let w = (2.0 * (rc + reach) + 5.0).ceil();
    let h = (2.0 * (rc + reach) + 2.0 * dy.abs() + 5.0).ceil();
    // (Large enough for the edges a unit further on: the right and bottom ones at 1.)
    let node = gsk::OutsetShadowNode::new(&gsk::RoundedRect::from_rect(graphene::Rect::new(margin as f32, margin as f32, (w + 1.0) as f32, (h + 1.0) as f32), 0.0), &gdk::RGBA::BLACK, 0.0, dy as f32, 0.0, blur as f32);
    let nb = node.bounds();
    let (x0, y0) = (nb.x().floor() as f64, nb.y().floor() as f64);
    let (x1, y1) = ((nb.x() + nb.width()).ceil() as f64, (nb.y() + nb.height()).ceil() as f64);
    KeptLayout {
        left: margin,
        top: margin,
        w,
        h,
        x0,
        y0,
        wd: ((x1 - x0) * s) as usize,
        hd: ((y1 - y0) * s) as usize,
        a: ((margin + (w + 1.0) / 2.0 - x0) * s).floor() as usize,
        b: ((margin + (h + 1.0) / 2.0 - y0) * s).floor() as usize,
    }
}

/// [`kept_layout`], kept for the layouts in use (it measures a shadow node of GSK's, made
/// for it: once, not in every frame).
fn kept_layout_kept(rc: f64, dy: f64, blur: f64, s: f64) -> KeptLayout {
    let key = [rc.to_bits(), dy.to_bits(), blur.to_bits(), s.to_bits()];
    KEPT.with(|k| {
        let mut layouts = k.layouts.borrow_mut();
        if let Some((_, l)) = layouts.iter().find(|(kk, _)| *kk == key) {
            return *l;
        }
        let l = kept_layout(rc, dy, blur, s);
        if layouts.len() >= 16 {
            layouts.remove(0);
        }
        layouts.push((key, l));
        l
    })
}

/// A reference: the corner radius the layout was made for (`rc`, units), its own radius,
/// the indices of its left and right edges' point and of its top and bottom edges', the
/// offset down and the blur, and the device pixels per unit.
#[derive(Clone, Copy, PartialEq, Debug)]
struct KeptKey {
    rc: f64,
    r: f64,
    i: usize,
    j: usize,
    dy: f64,
    blur: f64,
    s: f64,
}

impl KeptKey {
    fn layout(&self) -> KeptLayout {
        kept_layout_kept(self.rc, self.dy, self.blur, self.s)
    }

    /// The reference all others of its radius are compared with (edges between units).
    fn base(&self) -> KeptKey {
        KeptKey { i: 1, j: 1, ..*self }
    }

    fn bits(&self) -> KeptBits {
        (self.rc.to_bits(), self.r.to_bits(), self.i, self.j, self.dy.to_bits(), self.blur.to_bits(), self.s.to_bits())
    }
}

type KeptBits = (u64, u64, usize, usize, u64, u64, u64);

/// A shadow of an opaque black box drawn by GSK, kept.
struct KeptRef {
    /// Its alpha, a byte a device pixel, row by row.
    alpha: Vec<u8>,
    /// For each row, the columns (first, end) where it differs from the base of its
    /// radius ([`KeptKey::base`]; none: `(0, 0)`): in its left part (to the middle
    /// column, with it) and in its right part (from the middle column on), one after the
    /// other.
    spans: Vec<(u32, u32)>,
}

impl KeptRef {
    fn bytes(&self) -> usize {
        self.alpha.len() + self.spans.len() * 8
    }
}

/// Where two references differ, row by row: the hull of the columns in the left part
/// (`0..=cut`) and in the right part (`cut..`) of each row (see [`KeptRef::spans`]).
fn row_spans(a: &[u8], b: &[u8], wd: usize, cut: usize) -> Vec<(u32, u32)> {
    let hull = |ra: &[u8], rb: &[u8], from: usize| match ra.iter().zip(rb).position(|(x, y)| x != y) {
        None => (0, 0),
        Some(first) => {
            let last = ra.iter().zip(rb).rposition(|(x, y)| x != y).unwrap_or(first);
            ((from + first) as u32, (from + last) as u32 + 1)
        }
    };
    a.chunks_exact(wd)
        .zip(b.chunks_exact(wd))
        .flat_map(|(ra, rb)| [hull(&ra[..=cut], &rb[..=cut], 0), hull(&ra[cut..], &rb[cut..], cut)])
        .collect()
}

/// GSK's drawing of the reference `key` (see [`KeptKey`]), as alpha.
fn render_kept(key: &KeptKey) -> Option<Vec<u8>> {
    let l = key.layout();
    let s = key.s;
    let (left, right) = (l.left + kept_point(s, false, key.i), l.left + l.w + kept_point(s, true, key.i));
    let (top, bottom) = (l.top + kept_point(s, false, key.j), l.top + l.h + kept_point(s, true, key.j));
    let outline = gsk::RoundedRect::from_rect(graphene::Rect::new(left as f32, top as f32, (right - left) as f32, (bottom - top) as f32), key.r as f32);
    let node = gsk::OutsetShadowNode::new(&outline, &gdk::RGBA::BLACK, 0.0, key.dy as f32, 0.0, key.blur as f32);
    let mut surface = cairo::ImageSurface::create(cairo::Format::ARgb32, l.wd as i32, l.hd as i32).ok()?;
    surface.set_device_scale(s, s);
    surface.set_device_offset(-l.x0 * s, -l.y0 * s);
    {
        let cr = cairo::Context::new(&surface).ok()?;
        node.draw(&cr);
    }
    surface.flush();
    let stride = surface.stride() as usize;
    let data = surface.data().ok()?;
    // (ARGB32 in memory order: B, G, R, A on this side of the byte order; black has
    // only its alpha.)
    let at = if cfg!(target_endian = "little") { 3 } else { 0 };
    let mut alpha = Vec::with_capacity(l.wd * l.hd);
    for row in 0..l.hd {
        alpha.extend(data[row * stride..][..l.wd * 4].as_chunks::<4>().0.iter().map(|p| p[at]));
    }
    Some(alpha)
}

/// Columns (first, end) of each row's two parts (see [`KeptRef::spans`]).
type Spans = Rc<Vec<(u32, u32)>>;
/// A base (its key) in a colour (alpha, red, green, blue: 0 to 255), and its pixels.
type Painted = ((KeptBits, [u32; 4]), Rc<Vec<u8>>);

#[derive(Default)]
struct Kept {
    /// The references, with when each was last used (`tick`), and their bytes.
    refs: RefCell<std::collections::HashMap<KeptBits, (Rc<KeptRef>, u64)>>,
    tick: Cell<u64>,
    bytes: Cell<usize>,
    /// The layouts in use (see [`kept_layout_kept`]).
    layouts: RefCell<Vec<([u64; 4], KeptLayout)>>,
    /// Where two bases of neighbouring radii differ, row by row (as [`KeptRef::spans`]).
    pairs: RefCell<Vec<((KeptKey, KeptKey), Spans)>>,
    /// Bases in a colour (BGRA, premultiplied), the latest last: what doesn't differ
    /// between the references is copied from them.
    painted: RefCell<Vec<Painted>>,
    /// The references a frame wanted and didn't have, to render between frames.
    waiting: RefCell<Vec<KeptKey>>,
    scheduled: Cell<bool>,
    /// When the frame after the last one that asked is expected to start (µs).
    next_frame: Cell<i64>,
    /// What rendering a reference cost per device pixel (µs; 0: none timed yet).
    per_pixel: Cell<f64>,
    /// References rendered, shadows drawn from them, frames that wanted one not there,
    /// and the time the references took (µs).
    counts: Cell<(u64, u64, u64, u64)>,
}

thread_local! {
    static KEPT: Kept = Kept::default();
}

/// References of the full look's box shadow rendered, the shadows drawn from them, the
/// shadows drawn the per-frame way because a reference wasn't there yet, and the time
/// the references took to render (µs), since the start (this thread).
pub(crate) fn kept_counts() -> (u64, u64, u64, u64) {
    KEPT.with(|k| k.counts.get())
}

fn kept_count(f: impl FnOnce(&mut (u64, u64, u64, u64))) {
    KEPT.with(|k| {
        let mut c = k.counts.get();
        f(&mut c);
        k.counts.set(c);
    });
}

/// The reference `key` if it is kept (and now the latest used).
fn kept_get(key: &KeptKey) -> Option<Rc<KeptRef>> {
    KEPT.with(|k| {
        let tick = k.tick.get() + 1;
        k.tick.set(tick);
        let mut refs = k.refs.borrow_mut();
        let entry = refs.get_mut(&key.bits())?;
        entry.1 = tick;
        Some(entry.0.clone())
    })
}

/// Render `key` (its base first, if that isn't kept) and keep it.
fn kept_render(key: &KeptKey) -> Option<Rc<KeptRef>> {
    if let Some(r) = kept_get(key) {
        return Some(r);
    }
    let base = if key.base() == *key { None } else { Some(kept_render(&key.base())?) };
    let started = glib::monotonic_time();
    let alpha = render_kept(key)?;
    let spent = (glib::monotonic_time() - started) as f64;
    let l = key.layout();
    let spans = match &base {
        Some(b) => row_spans(&alpha, &b.alpha, l.wd, l.a),
        None => vec![(0, 0); 2 * l.hd],
    };
    let value = Rc::new(KeptRef { alpha, spans });
    KEPT.with(|k| {
        let px = (l.wd * l.hd) as f64;
        let per = spent / px;
        let old = k.per_pixel.get();
        k.per_pixel.set(if old == 0.0 { per } else { 0.7 * old + 0.3 * per });
        let mut refs = k.refs.borrow_mut();
        let mut total = k.bytes.get() + value.bytes();
        while total > KEPT_BYTES && !refs.is_empty() {
            let oldest = *refs.iter().min_by_key(|(_, (_, used))| *used).map(|(key, _)| key).expect("not empty");
            total -= refs.remove(&oldest).map_or(0, |(v, _)| v.bytes());
        }
        k.bytes.set(total);
        let tick = k.tick.get() + 1;
        k.tick.set(tick);
        refs.insert(key.bits(), (value.clone(), tick));
    });
    kept_count(|c| {
        c.0 += 1;
        c.3 += spent as u64;
    });
    Some(value)
}

/// Where the bases of two radii differ, row by row.
fn kept_pair(lo: &KeptKey, hi: &KeptKey, a: &KeptRef, b: &KeptRef, wd: usize, cut: usize) -> Spans {
    KEPT.with(|k| {
        let mut pairs = k.pairs.borrow_mut();
        if let Some((_, v)) = pairs.iter().find(|(kk, _)| *kk == (*lo, *hi)) {
            return v.clone();
        }
        let v = Rc::new(row_spans(&a.alpha, &b.alpha, wd, cut));
        if pairs.len() >= 64 {
            pairs.remove(0);
        }
        pairs.push(((*lo, *hi), v.clone()));
        v
    })
}

/// Ask for `keys` to be rendered after this frame, before the next one if there is time
/// (`clock`: the frame clock of what drew).
fn kept_queue(keys: Vec<KeptKey>, clock: Option<&gdk::FrameClock>) {
    KEPT.with(|k| {
        if let Some(clock) = clock {
            k.next_frame.set(crate::scaled_cache::next_frame_start(clock));
        }
        let mut waiting = k.waiting.borrow_mut();
        for key in keys {
            // (A base before the others of its radius.)
            for key in [key.base(), key] {
                if !waiting.contains(&key) {
                    waiting.push(key);
                }
            }
        }
        drop(waiting);
        if !k.scheduled.replace(true) {
            glib::idle_add_local_full(glib::Priority::DEFAULT_IDLE, || {
                kept_run();
                glib::ControlFlow::Break
            });
        }
    });
}

/// Render the references waiting, as many as there is time for before the next frame
/// (with [`crate::scaled_cache::SPARE_US`] to spare, each one's cost guessed from what
/// earlier ones cost); the rest wait for a frame that asks again. With no frame expected
/// (the flight is over), what fits in a few ms, then again when the main loop is idle.
fn kept_run() {
    KEPT.with(|k| {
        k.scheduled.set(false);
        let mut spent_free = 0;
        loop {
            let Some(key) = k.waiting.borrow().first().copied() else { return };
            if kept_get(&key).is_some() {
                k.waiting.borrow_mut().retain(|w| *w != key);
                continue;
            }
            let l = key.layout();
            let per = if k.per_pixel.get() > 0.0 { k.per_pixel.get() } else { KEPT_FIRST_GUESS_US };
            let guess = (per * (l.wd * l.hd) as f64 * 1.5) as i64;
            let now = glib::monotonic_time();
            let next = k.next_frame.get();
            // (No frame came after the one expected: nothing is drawing.)
            let idle = now > next + 50_000;
            if idle {
                if spent_free > 4_000 {
                    if !k.scheduled.replace(true) {
                        glib::idle_add_local_full(glib::Priority::LOW, || {
                            kept_run();
                            glib::ControlFlow::Break
                        });
                    }
                    return;
                }
            } else if now + guess + crate::scaled_cache::SPARE_US > next {
                return;
            }
            kept_render(&key);
            k.waiting.borrow_mut().retain(|w| *w != key && *w != key.base());
            if idle {
                spent_free += glib::monotonic_time() - now;
            }
        }
    });
}

/// Render every reference waiting now (tests).
#[cfg(test)]
fn kept_run_all() {
    KEPT.with(|k| {
        let waiting = k.waiting.take();
        for key in waiting {
            kept_render(&key);
        }
    });
}

/// Forget every reference (tests).
#[cfg(test)]
fn kept_forget() {
    KEPT.with(|k| {
        k.refs.borrow_mut().clear();
        k.bytes.set(0);
        k.pairs.borrow_mut().clear();
        k.painted.borrow_mut().clear();
        k.waiting.borrow_mut().clear();
    });
}

/// The references a piece is mixed from, each with how much it counts (of 65,536): the
/// two points of each edge's bracket by the two radii, at most.
#[derive(Clone, Copy)]
struct Want {
    keys: [(KeptKey, u32); 8],
    n: usize,
}

impl Want {
    fn as_slice(&self) -> &[(KeptKey, u32)] {
        &self.keys[..self.n]
    }
}

/// One piece's references and how much each counts (of 65,536; see [`Want`]).
#[derive(Clone, Copy)]
struct Taps<'a> {
    refs: [(&'a KeptRef, u32); 8],
    n: usize,
}

impl<'a> Taps<'a> {
    fn iter(&self) -> impl Iterator<Item = &(&'a KeptRef, u32)> {
        self.refs[..self.n].iter()
    }
}
/// A row drawn as cairo does under a rectilinear clip: its index, how much of it is
/// kept, the references at its edge's first point, and for each column whether it is
/// outside the box across (0), straddles its edge (1) or is inside (2).
type Seam<'a> = (usize, f64, &'a Taps<'a>, &'a dyn Fn(usize) -> u8);
/// A corner: its index, its seam row (and how much of it is kept), how its columns lie
/// (see [`Seam`]), its piece of the references and where that goes (the device pixel
/// its references start at, and the box of those it covers).
type CornerPlan<'a> = (usize, Option<(usize, f64)>, &'a dyn Fn(usize) -> u8, [usize; 4], (f64, f64, [usize; 4]));

/// The full look's shadow (the pixels of [`shadow_node`], within a few levels of 255, see
/// above) put together from references kept from frame to frame. `None` where it can't
/// be (as [`shadow_node`], or a box too small for the references, or an offset that isn't
/// whole units) or a reference isn't kept yet: those are asked for, to render after the
/// frame (`clock`: the frame clock of what draws), and the shadow is drawn the per-frame
/// way meanwhile. Off with the shadows from images (`SMTH_SCALED_SHADOWS=0`).
pub(crate) fn kept_shadow_node(outline: &gsk::RoundedRect, color: &gdk::RGBA, dy: f32, blur: f32, scale: f64, clock: Option<&gdk::FrameClock>) -> Option<gsk::RenderNode> {
    if !crate::scaled_cache::shadows_on() || !KEPT_ON.load(Ordering::Relaxed) {
        return None;
    }
    let corners = outline.corner();
    let r = corners[0].width() as f64;
    if !exact(scale) || corners.iter().any(|c| c.width() as f64 != r || c.height() as f64 != r) || r < 0.0 || blur / 2.0 <= 1.0 || color.alpha() <= 0.0 || dy.fract() != 0.0 {
        return None;
    }
    let s = scale;
    let (dy, blur) = (dy as f64, blur as f64);
    let r_lo = (r / RADIUS_STEP).floor() * RADIUS_STEP;
    let r_hi = r_lo + RADIUS_STEP;
    let tr = ((r - r_lo) / RADIUS_STEP).clamp(0.0, 1.0);
    // (Neighbouring radii share a layout, four units of radius at a time.)
    let rc = ((r_lo + RADIUS_STEP) / 4.0).ceil() * 4.0;
    let l = kept_layout_kept(rc, dy, blur, s);
    let b = outline.bounds();
    let (x, y, xr, yb) = (b.x() as f64, b.y() as f64, (b.x() + b.width()) as f64, (b.y() + b.height()) as f64);
    let (bl, br, bt, bb) = (kept_bracket(x, s, false), kept_bracket(xr, s, true), kept_bracket(y, s, false), kept_bracket(yb, s, true));
    // How many units each corner's references are moved by.
    let (ml, mr, mt, mb) = (bl.0 - l.left, br.0 - (l.left + l.w), bt.0 - l.top, bb.0 - (l.top + l.h));
    // (At least a unit between the corners' cuts.)
    if mr < ml + 1.0 || mb < mt + 1.0 {
        return None;
    }
    let key = |r: f64, i: usize, j: usize| KeptKey { rc, r, i, j, dy, blur, s };
    // The references a piece is mixed from: the brackets of its edges across and down
    // (`None`: any, the first point between units), and of the radius.
    let fraction = |t: f64| (t * 65536.0).round() as u32;
    let none = Want { keys: [(key(r_lo, 1, 1), 0); 8], n: 0 };
    let wanted = |h: Option<(usize, f64)>, v: Option<(usize, f64)>| -> Want {
        let two = |b: Option<(usize, f64)>| -> ([(usize, u32); 2], usize) {
            match b {
                Some((k, t)) if t > 0.0 => ([(k, 65536 - fraction(t)), (k + 1, fraction(t))], 2),
                Some((k, _)) => ([(k, 65536), (0, 0)], 1),
                None => ([(1, 65536), (0, 0)], 1),
            }
        };
        let (radii, nr) = if tr > 0.0 { ([(r_lo, 65536 - fraction(tr)), (r_hi, fraction(tr))], 2) } else { ([(r_lo, 65536), (0.0, 0)], 1) };
        let ((hs, nh), (vs, nv)) = (two(h), two(v));
        let mut out = none;
        for &(i, wi) in &hs[..nh] {
            for &(j, wj) in &vs[..nv] {
                for &(rr, wr) in &radii[..nr] {
                    let w = ((((wi as u64 * wj as u64) >> 16) * wr as u64) >> 16) as u32;
                    if w > 0 {
                        out.keys[out.n] = (key(rr, i, j), w);
                        out.n += 1;
                    }
                }
            }
        }
        // (The weights sum to 65,536 exactly.)
        let sum: u32 = out.as_slice().iter().map(|(_, w)| w).sum();
        if out.n > 0 {
            let last = &mut out.keys[out.n - 1];
            last.1 = (last.1 + 65536).saturating_sub(sum);
        }
        out
    };
    let br_ = |b: (f64, usize, f64)| Some((b.1, b.2));
    let plan: [Want; 8] = [
        wanted(br_(bl), br_(bt)),
        wanted(br_(br), br_(bt)),
        wanted(br_(bl), br_(bb)),
        wanted(br_(br), br_(bb)),
        wanted(None, br_(bt)),
        wanted(None, br_(bb)),
        wanted(br_(bl), None),
        wanted(br_(br), None),
    ];
    // The seams of a box without corner radius (see above): the references at the top
    // and the bottom edge's first point too.
    let rectilinear = r == 0.0;
    let seams = if rectilinear { [wanted(br_(bl), Some((bt.1, 0.0))), wanted(br_(br), Some((bt.1, 0.0))), wanted(br_(bl), Some((bb.1, 0.0))), wanted(br_(br), Some((bb.1, 0.0)))] } else { [none; 4] };
    // The references wanted (and the bases of the radii), each looked up once and now the
    // latest used.
    let bases = [key(r_lo, 1, 1), key(r_hi, 1, 1)];
    let mut found: Vec<(KeptKey, Rc<KeptRef>)> = Vec::with_capacity(32);
    let mut missing: Vec<KeptKey> = Vec::new();
    KEPT.with(|k| {
        let mut refs = k.refs.borrow_mut();
        let all = plan.iter().chain(seams.iter()).flat_map(|w| w.as_slice().iter().map(|(key, _)| *key));
        for key in all.chain(bases.into_iter().take(if tr > 0.0 { 2 } else { 1 })) {
            if found.iter().any(|(f, _)| *f == key) || missing.contains(&key) {
                continue;
            }
            let tick = k.tick.get() + 1;
            k.tick.set(tick);
            match refs.get_mut(&key.bits()) {
                Some(entry) => {
                    entry.1 = tick;
                    found.push((key, entry.0.clone()));
                }
                None => missing.push(key),
            }
        }
    });
    if !missing.is_empty() {
        kept_queue(missing, clock);
        kept_count(|c| c.2 += 1);
        return None;
    }
    let get = |key: &KeptKey| -> &KeptRef { &found.iter().find(|(f, _)| f == key).expect("kept").1 };
    let base_lo = get(&bases[0]);
    let taps = |want: &Want| -> Taps {
        let mut t = Taps { refs: [(base_lo, 0); 8], n: want.n };
        for (n, (k, w)) in want.as_slice().iter().enumerate() {
            t.refs[n] = (get(k), *w);
        }
        t
    };
    // Where the two radii's bases differ (mixed there whatever the edges).
    let pair = (tr > 0.0).then(|| kept_pair(&bases[0], &bases[1], base_lo, get(&bases[1]), l.wd, l.a));
    // The colour of each level of the references' alpha: as cairo paints a colour
    // through a mask (its alpha to 16 bits, then the top 8; pixman's rounded multiply).
    let alpha8 = ((color.alpha().clamp(0.0, 1.0) as f64 * 65535.0 + 0.5) as u32) >> 8;
    let channel = |v: f32| ((v.clamp(0.0, 1.0) as f64 * 65535.0 + 0.5) as u32) >> 8;
    let mul = |a: u32, b: u32| {
        let t = a * b + 0x80;
        ((t >> 8) + t) >> 8
    };
    let (cr8, cg8, cb8) = (channel(color.red()), channel(color.green()), channel(color.blue()));
    let mut lut = [[0u8; 4]; 256];
    for (m, out) in lut.iter_mut().enumerate() {
        let a = mul(m as u32, alpha8);
        *out = [mul(cb8, a) as u8, mul(cg8, a) as u8, mul(cr8, a) as u8, a as u8];
    }
    let (a, bcut, wd, hd) = (l.a, l.b, l.wd, l.hd);
    let painted = KEPT.with(|k| {
        let key = (bases[0].bits(), [alpha8, cr8, cg8, cb8]);
        let mut painted = k.painted.borrow_mut();
        if let Some((_, v)) = painted.iter().find(|(kk, _)| *kk == key) {
            return v.clone();
        }
        let v: Rc<Vec<u8>> = Rc::new(base_lo.alpha.iter().flat_map(|&m| lut[m as usize]).collect());
        if painted.len() >= 8 {
            painted.remove(0);
        }
        painted.push((key, v.clone()));
        v
    });
    let mix = |taps: &Taps, i: usize| -> u32 { (taps.iter().map(|(r, w)| r.alpha[i] as u32 * w).sum::<u32>() + 32768) >> 16 };
    // The side profiles: the middle column's rows and the middle row's columns.
    let profiles: [Taps; 4] = std::array::from_fn(|n| taps(&plan[4 + n]));
    let column = |t: &Taps, row: usize| mix(t, row * wd + a);
    let row_of = |t: &Taps, col: usize| mix(t, bcut * wd + col);
    let ty0 = clear_run(hd, bcut, |row| column(&profiles[0], row) == 0).0;
    let ty1 = clear_run(hd, bcut, |row| column(&profiles[1], row) == 0).1;
    let tx0 = clear_run(wd, a, |col| row_of(&profiles[2], col) == 0).0;
    let tx1 = clear_run(wd, a, |col| row_of(&profiles[3], col) == 0).1;
    // How far out the shadow reaches (the references leave room around it, see-through):
    // the sides' outermost pixels that aren't, which a corner's are within. The pieces
    // are cut there, not to composite the room.
    let top0 = (0..hd).find(|&row| column(&profiles[0], row) != 0).unwrap_or(0);
    let bot1 = (0..hd).rev().find(|&row| column(&profiles[1], row) != 0).map_or(hd, |row| row + 1);
    let left0 = (0..wd).find(|&col| row_of(&profiles[2], col) != 0).unwrap_or(0);
    let right1 = (0..wd).rev().find(|&col| row_of(&profiles[3], col) != 0).map_or(wd, |col| col + 1);
    // A piece of the references (left, top, right, bottom in their device pixels) mixed
    // and coloured; `seam`: a row drawn as cairo does under a rectilinear clip (its
    // index, `1 - t`, the references of its edge's first point, and for each column
    // whether it is outside the box across, straddles its edge, or is inside).
    // (The mixed alpha of a row's part where the references differ, times 65,536; one
    // for all the pieces.)
    let mut acc: Vec<u32> = Vec::new();
    let mut piece = |taps: &Taps, seam: Option<Seam>, [l0, t0, r0, b0]: [usize; 4]| -> Option<gdk::Texture> {
        if r0 <= l0 || b0 <= t0 {
            return None;
        }
        let (pw, ph) = (r0 - l0, b0 - t0);
        let mut bytes = vec![0u8; pw * ph * 4];
        for (row, out) in (t0..b0).zip(bytes.chunks_exact_mut(pw * 4)) {
            // Where the references differ in this row.
            // (Which part of the row: a piece is either side of the middle column.)
            let part = 2 * row + usize::from(l0 >= a && r0 > a + 1);
            let (mut first, mut end) = (u32::MAX, 0u32);
            for (r, _) in taps.iter() {
                let (f, e) = r.spans[part];
                if e > f {
                    first = first.min(f);
                    end = end.max(e);
                }
            }
            if let Some(p) = &pair {
                let (f, e) = p[part];
                if e > f {
                    first = first.min(f);
                    end = end.max(e);
                }
            }
            let (first, end) = if end > first { ((first as usize).clamp(l0, r0), (end as usize).clamp(l0, r0)) } else { (r0, r0) };
            let at = row * wd;
            let same = &base_lo.alpha[at..at + wd];
            let same_painted = &painted[at * 4..(at + wd) * 4];
            let (head, rest) = out.split_at_mut((first - l0) * 4);
            head.copy_from_slice(&same_painted[l0 * 4..first * 4]);
            match &seam {
                Some((seam_row, keep, first_point, kind)) if *seam_row == row => {
                    for (px, col) in rest.chunks_exact_mut(4).zip(first..r0) {
                        let v = match kind(col) {
                            0 => mix(taps, at + col) as f64 * keep,
                            1 => mix(first_point, at + col) as f64 * keep,
                            _ => mix(taps, at + col) as f64,
                        };
                        px.copy_from_slice(&lut[(v + 0.5) as usize]);
                    }
                    // (The columns before `first` are the same in every reference; the
                    // seam is on them too.)
                    for (px, col) in head.chunks_exact_mut(4).zip(l0..first) {
                        if kind(col) != 2 {
                            let v = same[col] as f64 * keep;
                            px.copy_from_slice(&lut[(v + 0.5) as usize]);
                        }
                    }
                }
                _ => {
                    acc.clear();
                    acc.resize(end - first, 0);
                    for &(r, w) in taps.iter() {
                        for (sum, &v) in acc.iter_mut().zip(&r.alpha[at + first..at + end]) {
                            *sum += v as u32 * w;
                        }
                    }
                    let (mixed, tail) = rest.split_at_mut((end - first) * 4);
                    for (px, sum) in mixed.chunks_exact_mut(4).zip(&acc) {
                        px.copy_from_slice(&lut[((sum + 32768) >> 16) as usize]);
                    }
                    tail.copy_from_slice(&same_painted[end * 4..r0 * 4]);
                }
            }
        }
        Some(gdk::MemoryTexture::new(pw as i32, ph as i32, gdk::MemoryFormat::B8g8r8a8Premultiplied, &glib::Bytes::from_owned(bytes), pw * 4).upcast())
    };
    let (sw, sh) = (((mr - ml) * s) as usize, ((mb - mt) * s) as usize);
    // The device pixel each corner's references start at.
    let (oxl, oxr, oyt, oyb) = ((l.x0 + ml) * s, (l.x0 + mr) * s, (l.y0 + mt) * s, (l.y0 + mb) * s);
    let seam_taps: [Taps; 4] = std::array::from_fn(|n| taps(&seams[n]));
    // The seam row of a corner (in its references' rows) and how much of it is kept.
    let seam_row = |top: bool| -> Option<(usize, f64)> {
        let (e, oy) = if top { (y * s, oyt) } else { (yb * s, oyb) };
        let t = e - e.floor();
        (rectilinear && t > 1e-6 && e.floor() >= oy).then(|| ((e.floor() - oy) as usize, 1.0 - t))
    };
    // Whether a column of a corner's references is outside the box across (0), on its
    // edge (1) or inside (2).
    let kind_left = |col: usize| -> u8 {
        let c = oxl + col as f64;
        if c + 1.0 <= x * s {
            0
        } else if c < x * s {
            1
        } else {
            2
        }
    };
    let kind_right = |col: usize| -> u8 {
        let c = oxr + col as f64;
        if c >= xr * s {
            0
        } else if c + 1.0 > xr * s {
            1
        } else {
            2
        }
    };
    let corner_taps: [Taps; 4] = std::array::from_fn(|n| taps(&plan[n]));
    let corners: [CornerPlan; 4] = [
        (0, seam_row(true), &kind_left, [left0, top0, a + 1, bcut + 1], (oxl, oyt, [left0, top0, a + 1, bcut + 1])),
        (1, seam_row(true), &kind_right, [a, top0, right1, bcut + 1], (oxr, oyt, [a, top0, right1, bcut + 1])),
        (2, seam_row(false), &kind_left, [left0, bcut, a + 1, bot1], (oxl, oyb, [left0, bcut, a + 1, bot1])),
        (3, seam_row(false), &kind_right, [a, bcut, right1, bot1], (oxr, oyb, [a, bcut, right1, bot1])),
    ];
    let mut nodes: Vec<gsk::RenderNode> = Vec::with_capacity(8);
    let mut put = |texture: Option<gdk::Texture>, (ox, oy, [dl, dt, dr, db]): (f64, f64, [usize; 4])| {
        if let Some(texture) = texture.filter(|_| dr > dl && db > dt) {
            let rect = graphene::Rect::new(((ox + dl as f64) / s) as f32, ((oy + dt as f64) / s) as f32, ((dr - dl) as f64 / s) as f32, ((db - dt) as f64 / s) as f32);
            nodes.push(gsk::TextureNode::new(&texture, &rect).upcast());
        }
    };
    for (n, seam, kind, src, dst) in corners {
        let seam = seam.filter(|(row, _)| (src[1]..src[3]).contains(row)).map(|(row, keep)| (row, keep, &seam_taps[n], kind));
        put(piece(&corner_taps[n], seam, src), dst);
    }
    // The sides: each profile stretched along between its corners.
    if sw > 1 {
        put(piece(&profiles[0], None, [a, top0, a + 1, ty0]), (oxl, oyt, [a + 1, top0, a + sw, ty0]));
        put(piece(&profiles[1], None, [a, ty1, a + 1, bot1]), (oxl, oyb, [a + 1, ty1, a + sw, bot1]));
    }
    if sh > 1 {
        put(piece(&profiles[2], None, [left0, bcut, tx0, bcut + 1]), (oxl, oyt, [left0, bcut + 1, tx0, bcut + sh]));
        put(piece(&profiles[3], None, [tx1, bcut, right1, bcut + 1]), (oxr, oyt, [tx1, bcut + 1, right1, bcut + sh]));
    }
    kept_count(|c| c.1 += 1);
    Some(gsk::ContainerNode::new(&nodes).upcast())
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
        let _turn = GSK_SHADOWS.lock().unwrap_or_else(|e| e.into_inner());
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
        let _turn = GSK_SHADOWS.lock().unwrap_or_else(|e| e.into_inner());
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
        let _turn = GSK_SHADOWS.lock().unwrap_or_else(|e| e.into_inner());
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

    /// The full look from kept references: within a few levels of 255 of GSK's own drawing
    /// at the shadows' strengths (and of the per-frame way, which is GSK's bytes), at
    /// fractional places, sizes and radii, scale 1 and 2; nothing until the references
    /// are rendered, and once they are, no new ones for another size.
    #[test]
    fn kept_shadows_look_as_drawn_live() {
        let _turn = GSK_SHADOWS.lock().unwrap_or_else(|e| e.into_inner());
        kept_forget();
        let mut cases = 0;
        for scale in [1.0, 2.0] {
            let (mut worst, mut worst_mean) = (0u8, 0.0f64);
            for n in 0..12 {
                let t = n as f32 / 12.0;
                let f = |k: f32| (t * k * 7.919).fract();
                let (x, y, w, h) = (40.0 + 3.0 * t + f(1.0), 50.0 + f(2.3), 300.0 + 40.0 * t + f(3.7), 150.0 + 30.0 * t + f(5.1));
                for r in [0.0f32, 12.0, 12.0 * t, 7.3 + f(1.3)] {
                    for &(dy, blur, alpha) in &[(6.0, 24.0, 0.18), (1.0, 4.0, 0.14), (6.0, 24.0, 0.09)] {
                        let outline = gsk::RoundedRect::from_rect(graphene::Rect::new(x, y, w, h), r);
                        let color = gdk::RGBA::new(0.0, 0.0, 0.0, alpha);
                        if kept_shadow_node(&outline, &color, dy, blur, scale, None).is_none() {
                            kept_run_all();
                        }
                        let node = kept_shadow_node(&outline, &color, dy, blur, scale, None).expect("kept once rendered");
                        let size = (500, 300);
                        let live = pixels(&gsk::OutsetShadowNode::new(&outline, &color, 0.0, dy, 0.0, blur).upcast(), size, scale);
                        let ours = pixels(&node, size, scale);
                        let max = live.iter().zip(&ours).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
                        let mean = live.iter().zip(&ours).map(|(a, b)| a.abs_diff(*b) as f64).sum::<f64>() / live.len() as f64;
                        assert!(max <= 8 && mean < 0.02, "off by {max} (mean {mean:.4}) for {x} {y} {w} {h} r {r} dy {dy} blur {blur} alpha {alpha} at scale {scale}");
                        worst = worst.max(max);
                        worst_mean = worst_mean.max(mean);
                        cases += 1;
                    }
                }
            }
            println!("scale {scale}: worst {worst}, worst mean {worst_mean:.4}");
        }
        assert!(cases > 200);
        // On whole units with a radius on the grid: GSK's bytes, up to the rounding of the
        // colour (one level).
        for scale in [1.0, 2.0] {
            for r in [0.0f32, 12.0] {
                let outline = gsk::RoundedRect::from_rect(graphene::Rect::new(40.0, 50.0, 320.0, 170.0), r);
                let color = gdk::RGBA::new(0.0, 0.0, 0.0, 0.18);
                if kept_shadow_node(&outline, &color, 6.0, 24.0, scale, None).is_none() {
                    kept_run_all();
                }
                let node = kept_shadow_node(&outline, &color, 6.0, 24.0, scale, None).unwrap();
                let live = pixels(&gsk::OutsetShadowNode::new(&outline, &color, 0.0, 6.0, 0.0, 24.0).upcast(), (500, 300), scale);
                let max = live.iter().zip(&pixels(&node, (500, 300), scale)).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
                assert!(max <= 1, "off by {max} on whole units, r {r} at scale {scale}");
            }
        }
    }

    /// The references a frame lacks are asked for, not rendered in it; with the shadows
    /// from images off, none are used; a box too small for the references isn't drawn
    /// from them.
    #[test]
    fn kept_shadows_wait_and_turn_off() {
        let _turn = GSK_SHADOWS.lock().unwrap_or_else(|e| e.into_inner());
        kept_forget();
        let outline = gsk::RoundedRect::from_rect(graphene::Rect::new(40.4, 50.6, 300.3, 160.2), 5.0);
        let color = gdk::RGBA::new(0.0, 0.0, 0.0, 0.18);
        let rendered = kept_counts().0;
        assert!(kept_shadow_node(&outline, &color, 6.0, 24.0, 1.0, None).is_none());
        assert_eq!(kept_counts().0, rendered, "nothing rendered inside the frame");
        kept_run_all();
        assert!(kept_counts().0 > rendered);
        let after = kept_counts().0;
        assert!(kept_shadow_node(&outline, &color, 6.0, 24.0, 1.0, None).is_some());
        // Another place and size within the same fractions' brackets: the same references.
        let moved = gsk::RoundedRect::from_rect(graphene::Rect::new(80.45, 20.61, 500.3, 260.25), 5.0);
        assert!(kept_shadow_node(&moved, &color, 6.0, 24.0, 1.0, None).is_some());
        assert_eq!(kept_counts().0, after);
        crate::scaled_cache::set_shadows(false);
        let off = kept_shadow_node(&outline, &color, 6.0, 24.0, 1.0, None);
        crate::scaled_cache::set_shadows(true);
        assert!(off.is_none(), "off with the shadows from images");
        let small = gsk::RoundedRect::from_rect(graphene::Rect::new(40.4, 50.6, 60.0, 50.0), 5.0);
        assert!(kept_shadow_node(&small, &color, 6.0, 24.0, 1.0, None).is_none());
        kept_run_all();
        assert!(kept_shadow_node(&small, &color, 6.0, 24.0, 1.0, None).is_none(), "too small for the references");
    }

    /// What a frame costs (`cargo test --release -- --ignored kept_cost --nocapture`).
    #[test]
    #[ignore]
    fn kept_cost() {
        let _turn = GSK_SHADOWS.lock().unwrap_or_else(|e| e.into_inner());
        const SHADOWS: [(f32, f32, f32); 2] = [(6.0, 24.0, 0.18), (1.0, 4.0, 0.14)];
        for scale in [1.0, 2.0] {
            let n = 300;
            let geom = |i: usize, r: f32| {
                let t = i as f32 / n as f32;
                gsk::RoundedRect::from_rect(graphene::Rect::new(100.0 + 37.31 * t, 120.0 - 50.17 * t, 600.0 + 300.7 * t, 130.0 + 450.3 * t), r)
            };
            for morph in [false, true] {
                let r = |i: usize| if morph { 12.0 * (1.0 - i as f32 / n as f32) } else { 0.0 };
                for i in 0..n {
                    for &(dy, blur, a) in &SHADOWS {
                        if kept_shadow_node(&geom(i, r(i)), &gdk::RGBA::new(0.0, 0.0, 0.0, a), dy, blur, scale, None).is_none() {
                            kept_run_all();
                        }
                    }
                }
                let t0 = std::time::Instant::now();
                for i in 0..n {
                    for &(dy, blur, a) in &SHADOWS {
                        kept_shadow_node(&geom(i, r(i)), &gdk::RGBA::new(0.0, 0.0, 0.0, a), dy, blur, scale, None).unwrap();
                    }
                }
                let t1 = std::time::Instant::now();
                for i in 0..n {
                    for &(dy, blur, a) in &SHADOWS {
                        shadow_node(&geom(i, r(i)), &gdk::RGBA::new(0.0, 0.0, 0.0, a), dy, blur, scale);
                    }
                }
                let t2 = std::time::Instant::now();
                let surface = cairo::ImageSurface::create(cairo::Format::ARgb32, (1280.0 * scale) as i32, (800.0 * scale) as i32).unwrap();
                surface.set_device_scale(scale, scale);
                let (mut ours, mut theirs) = (0.0, 0.0);
                for i in 0..n {
                    let cr = cairo::Context::new(&surface).unwrap();
                    for &(dy, blur, a) in &SHADOWS {
                        let c = gdk::RGBA::new(0.0, 0.0, 0.0, a);
                        let k = kept_shadow_node(&geom(i, r(i)), &c, dy, blur, scale, None).unwrap();
                        let p = shadow_node(&geom(i, r(i)), &c, dy, blur, scale).unwrap();
                        let a0 = std::time::Instant::now();
                        k.draw(&cr);
                        let a1 = std::time::Instant::now();
                        p.draw(&cr);
                        let a2 = std::time::Instant::now();
                        ours += (a1 - a0).as_secs_f64();
                        theirs += (a2 - a1).as_secs_f64();
                    }
                }
                let ms = |d: f64| d * 1e3 / n as f64;
                println!("scale {scale} {}: kept {:.3} ms a frame (+ drawing {:.3}), per-frame reference {:.3} ms (+ drawing {:.3}); references {} ({} kB)", if morph { "radius 12 -> 0" } else { "radius 0" }, ms((t1 - t0).as_secs_f64()), ms(ours), ms((t2 - t1).as_secs_f64()), ms(theirs), KEPT.with(|k| k.refs.borrow().len()), KEPT.with(|k| k.bytes.get()) / 1024);
            }
        }
    }
}
