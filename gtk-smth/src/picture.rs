//! A picture of a widget as it is drawn in this frame, for moving it as a picture
//! (`move-as-picture`, a shared element drawn from a picture).
//!
//! A picture is a texture the window's renderer made. With the Cairo renderer it keeps
//! smaller copies of itself as well, for drawing it scaled down (see [`Raster`]).

use std::cell::RefCell;
use std::rc::Rc;

use gtk::{cairo, gdk, glib, graphene, gsk, prelude::*};

/// A picture of a widget's drawing.
#[derive(Clone)]
pub(crate) struct Picture {
    /// It, drawn where the widget's drawing is (the widget's coordinates).
    node: gsk::RenderNode,
    /// The allocation it was taken at.
    pub(crate) size: (f64, f64),
    /// How much memory its pixels take.
    pub(crate) bytes: usize,
    /// Its pixels, with the Cairo renderer: for drawing it at another size cheaply.
    pub(crate) raster: Option<Rc<Raster>>,
    /// Where its pixels are opaque (the widget's coordinates), as far as GSK can tell
    /// from the drawing it was rendered from (see [`crate::occlusion`]).
    pub(crate) opaque: Option<graphene::Rect>,
}

impl Picture {
    /// A drawing of a widget of `size` (its coordinates) used as it is, not rendered: for
    /// drawing it once, into another picture.
    pub(crate) fn of_drawing(node: &gsk::RenderNode, size: (f64, f64)) -> Picture {
        Picture { node: node.clone(), size, bytes: 0, raster: None, opaque: crate::occlusion::opaque_rect(node) }
    }

    /// Draw it where the widget's drawing would be (the snapshot is in the widget's
    /// coordinates).
    pub(crate) fn snapshot(&self, snapshot: &gtk::Snapshot) {
        snapshot.append_node(&self.node);
    }
}

/// A texture of `child` (a child of `parent`) as it is laid out now: its drawing at its
/// allocation, from this frame (not `GtkWidgetPaintable`'s, which is a frame behind, and
/// empty for a widget at opacity 0), rendered with the window's renderer.
///
/// `transform` is the child's allocation transform in `parent` (`None` for none); the
/// picture is rendered at the surface scale times the largest scale in it or `max_scale`,
/// so it stays sharp at the largest size it is drawn at. `seen` (the child's coordinates)
/// limits it to the part that can be seen (a long document scrolled partly out of view
/// isn't rendered whole). `None` when it can't be rendered: no renderer yet, nothing
/// drawn, nothing in `seen`.
pub(crate) fn take(
    parent: &gtk::Widget,
    child: &gtk::Widget,
    transform: Option<&gsk::Transform>,
    max_scale: f64,
    seen: Option<graphene::Rect>,
) -> Option<Picture> {
    let native = parent.native()?;
    let renderer = native.renderer()?;
    let identity = gsk::Transform::new();
    let transform = transform.unwrap_or(&identity);
    let inverse = transform.clone().invert().ok()?;
    let (sx, sy) = {
        let r = transform.transform_bounds(&graphene::Rect::new(0.0, 0.0, 1.0, 1.0));
        (r.width() as f64, r.height() as f64)
    };
    let zoom = (native.surface().map_or(1.0, |s| s.scale()) * sx.max(sy).max(max_scale).max(1.0)) as f32;
    let tmp = gtk::Snapshot::new();
    tmp.scale(zoom, zoom);
    tmp.transform(Some(&inverse));
    parent.snapshot_child(child, &tmp);
    render(&renderer, tmp.to_node()?, zoom, seen, (child.width() as f64, child.height() as f64))
}

/// A texture of `node` (a recording of a widget of `size`, in its coordinates), rendered
/// with `widget`'s window's renderer at its surface's scale: for a drawing whose widget
/// isn't shown any more. `seen` as in [`take`].
pub(crate) fn of_node(widget: &gtk::Widget, node: &gsk::RenderNode, size: (f64, f64), seen: Option<graphene::Rect>) -> Option<Picture> {
    of_node_at(widget, node, size, 1.0, seen)
}

/// [`of_node`], sharp when drawn `max_scale` times as large (at least 1).
pub(crate) fn of_node_at(widget: &gtk::Widget, node: &gsk::RenderNode, size: (f64, f64), max_scale: f64, seen: Option<graphene::Rect>) -> Option<Picture> {
    let native = widget.native()?;
    let renderer = native.renderer()?;
    let zoom = (native.surface().map_or(1.0, |s| s.scale()) * max_scale.max(1.0)) as f32;
    let tmp = gtk::Snapshot::new();
    tmp.scale(zoom, zoom);
    tmp.append_node(node);
    render(&renderer, tmp.to_node()?, zoom, seen, size)
}

/// Render `node` (drawn `zoom` times as large as a widget of `size`) into a picture.
fn render(renderer: &gsk::Renderer, node: gsk::RenderNode, zoom: f32, seen: Option<graphene::Rect>, size: (f64, f64)) -> Option<Picture> {
    let b = match seen {
        Some(seen) => node.bounds().intersection(&seen.scale(zoom, zoom))?,
        None => node.bounds(),
    };
    if b.width() < 1.0 || b.height() < 1.0 {
        return None;
    }
    let b = graphene::Rect::new(b.x().floor(), b.y().floor(), (b.x() + b.width()).ceil() - b.x().floor(), (b.y() + b.height()).ceil() - b.y().floor());
    let bounds = graphene::Rect::new(b.x() / zoom, b.y() / zoom, b.width() / zoom, b.height() / zoom);
    let bytes = b.width() as usize * b.height() as usize * 4;
    // (Where the drawing is opaque, on whole pixels of the texture and a pixel in from
    // its edge, so no sample between pixels reaches past it.)
    let opaque = crate::occlusion::opaque_rect(&node).and_then(|o| o.intersection(&b)).and_then(|o| {
        let (x0, y0) = (o.x().ceil() + 1.0, o.y().ceil() + 1.0);
        let (x1, y1) = ((o.x() + o.width()).floor() - 1.0, (o.y() + o.height()).floor() - 1.0);
        (x1 > x0 && y1 > y0).then(|| graphene::Rect::new(x0 / zoom, y0 / zoom, (x1 - x0) / zoom, (y1 - y0) / zoom))
    });
    let texture = renderer.render_texture(node, Some(&b));
    let node = gsk::TextureNode::new(&texture, &bounds).upcast();
    let raster = renderer.is::<gsk::CairoRenderer>().then(|| Rc::new(Raster { levels: RefCell::new(vec![texture]), bounds }));
    Some(Picture { node, size, bytes, raster, opaque })
}

/// How much smaller each copy of a [`Raster`] is than the one before.
const LEVEL: f64 = 0.75;

/// A picture with the Cairo renderer, and smaller copies of it made as they are needed.
///
/// The Cairo renderer draws a texture at less than three quarters of its size with a
/// convolution (Cairo's `GOOD` filter) that costs 4–15 ms a frame for a page; from
/// three quarters up it interpolates between neighbouring pixels, which costs less
/// than a millisecond. So a picture drawn smaller than that is drawn from a copy at
/// three quarters its size, or three quarters of that, and so on: the copy that is
/// drawn at between three quarters and the whole of its size, the way GTK's GPU
/// renderers draw a texture scaled down from a smaller copy (a mipmap). Each copy is
/// made once, from the one before, and kept with the picture.
pub(crate) struct Raster {
    /// The picture, then each smaller copy made so far.
    levels: RefCell<Vec<gdk::Texture>>,
    /// What they cover, in the widget's coordinates.
    bounds: graphene::Rect,
}

impl Raster {
    /// A texture node that draws it in its place, for a snapshot that is scaled by
    /// `(sx, sy)` device pixels per unit: from the copy that is drawn at between three
    /// quarters and the whole of its size there (the picture itself when it is drawn
    /// at three quarters of its size or larger, as before).
    pub(crate) fn scaled_node(&self, sx: f64, sy: f64) -> Option<gsk::RenderNode> {
        let (w, h) = {
            let levels = self.levels.borrow();
            (levels[0].width() as f64, levels[0].height() as f64)
        };
        // Device pixels per pixel of the picture, on the axis that shrinks most.
        let t = (sx * self.bounds.width() as f64 / w).min(sy * self.bounds.height() as f64 / h);
        let mut level = 0;
        let mut size = 1.0;
        while t < LEVEL * size * 0.999 && level < 24 && self.make(level + 1) {
            size *= LEVEL;
            level += 1;
        }
        let texture = self.levels.borrow()[level].clone();
        Some(gsk::TextureNode::new(&texture, &self.bounds).upcast())
    }

    /// Make the copy `level` (and the ones before it) if it isn't there yet; `false`
    /// if it can't be made (it would have no pixels).
    fn make(&self, level: usize) -> bool {
        let mut levels = self.levels.borrow_mut();
        while levels.len() <= level {
            let Some(next) = shrunk(levels.last().expect("the picture")) else { return false };
            levels.push(next);
        }
        true
    }

    /// How much memory its pixels take, the copies included.
    pub(crate) fn bytes(&self) -> usize {
        self.levels.borrow().iter().map(|t| t.width() as usize * t.height() as usize * 4).sum()
    }
}

/// `texture` at three quarters of its size, interpolated between neighbouring pixels.
fn shrunk(texture: &gdk::Texture) -> Option<gdk::Texture> {
    let (w, h) = (texture.width(), texture.height());
    let (nw, nh) = ((w as f64 * LEVEL).round() as i32, (h as f64 * LEVEL).round() as i32);
    if nw < 1 || nh < 1 {
        return None;
    }
    let mut source = cairo::ImageSurface::create(cairo::Format::ARgb32, w, h).ok()?;
    {
        let stride = source.stride() as usize;
        let mut data = source.data().ok()?;
        texture.download(&mut data, stride);
    }
    source.mark_dirty();
    let target = cairo::ImageSurface::create(cairo::Format::ARgb32, nw, nh).ok()?;
    {
        let cr = cairo::Context::new(&target).ok()?;
        cr.scale(nw as f64 / w as f64, nh as f64 / h as f64);
        let pattern = cairo::SurfacePattern::create(&source);
        pattern.set_extend(cairo::Extend::Pad);
        pattern.set_filter(cairo::Filter::Bilinear);
        cr.set_source(&pattern).ok()?;
        cr.set_operator(cairo::Operator::Source);
        cr.paint().ok()?;
    }
    target.flush();
    let stride = target.stride() as usize;
    let bytes = glib::Bytes::from_owned(target.take_data().ok()?);
    Some(gdk::MemoryTexture::new(nw, nh, gdk::MemoryFormat::B8g8r8a8Premultiplied, &bytes, stride).upcast())
}
