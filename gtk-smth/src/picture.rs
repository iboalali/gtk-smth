//! A texture of a widget as it is drawn in this frame, for moving it as a picture
//! (`move-as-picture`, a shared element drawn `as-picture`).

use gtk::{gdk, graphene, gsk, prelude::*};

/// A texture of a widget's drawing.
pub(crate) struct Picture {
    pub(crate) texture: gdk::Texture,
    /// What it covers, in the widget's coordinates (its drawing, shadow included).
    pub(crate) bounds: graphene::Rect,
    /// The allocation it was taken at.
    pub(crate) size: (f64, f64),
}

impl Picture {
    /// Draw it where the widget's drawing would be (the snapshot is in the widget's
    /// coordinates).
    pub(crate) fn snapshot(&self, snapshot: &gtk::Snapshot) {
        snapshot.save();
        snapshot.translate(&graphene::Point::new(self.bounds.x(), self.bounds.y()));
        self.texture.snapshot(snapshot, self.bounds.width() as f64, self.bounds.height() as f64);
        snapshot.restore();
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
    let (texture, bounds) = render(&renderer, tmp.to_node()?, zoom, seen)?;
    Some(Picture { texture, bounds, size: (child.width() as f64, child.height() as f64) })
}

/// A texture of `node` (a recording of a widget of `size`, in its coordinates), rendered
/// with `widget`'s window's renderer at its surface's scale: for a drawing whose widget
/// isn't shown any more. `seen` as in [`take`].
pub(crate) fn of_node(widget: &gtk::Widget, node: &gsk::RenderNode, size: (f64, f64), seen: Option<graphene::Rect>) -> Option<Picture> {
    let native = widget.native()?;
    let renderer = native.renderer()?;
    let zoom = native.surface().map_or(1.0, |s| s.scale()) as f32;
    let tmp = gtk::Snapshot::new();
    tmp.scale(zoom, zoom);
    tmp.append_node(node);
    let (texture, bounds) = render(&renderer, tmp.to_node()?, zoom, seen)?;
    Some(Picture { texture, bounds, size })
}

/// Render `node` (drawn `zoom` times as large as the widget it shows) into a texture:
/// the texture and what it covers in the widget's coordinates.
fn render(renderer: &gsk::Renderer, node: gsk::RenderNode, zoom: f32, seen: Option<graphene::Rect>) -> Option<(gdk::Texture, graphene::Rect)> {
    let b = match seen {
        Some(seen) => node.bounds().intersection(&seen.scale(zoom, zoom))?,
        None => node.bounds(),
    };
    if b.width() < 1.0 || b.height() < 1.0 {
        return None;
    }
    let b = graphene::Rect::new(b.x().floor(), b.y().floor(), (b.x() + b.width()).ceil() - b.x().floor(), (b.y() + b.height()).ceil() - b.y().floor());
    let texture = renderer.render_texture(node, Some(&b));
    Some((texture, graphene::Rect::new(b.x() / zoom, b.y() / zoom, b.width() / zoom, b.height() / zoom)))
}
