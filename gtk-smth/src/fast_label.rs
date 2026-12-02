//! `FastLabel`: a wrapping label whose re-wrap at a new width costs a few microseconds.
//!
//! **Measuring stick only, not for real use.** It lacks most of `GtkLabel` (see Limits),
//! and the project rule is that building blocks match stock widgets in functionality. It
//! shows what a shaping cache in GTK/Pango would buy every `GtkLabel`.
//!
//! `gtk::Label` hands every new width to Pango, which re-itemizes and re-shapes the whole
//! text (~100 µs for a 150-character paragraph) before breaking lines. During a layout
//! animation that happens every frame for every resizing label, and it dominated the
//! prototype's frame time.
//!
//! This widget does what Android's `PrecomputedText` (and Compose text) does: shape once,
//! keep the result, and only re-run line breaking on a width change. The text is shaped as
//! one unwrapped Pango line. From it we keep, for each break opportunity, the x position
//! where the segment starts, where its visible part ends (without trailing spaces) and
//! where the next one starts. Greedy line breaking is then arithmetic over that list, and
//! each wrapped line is drawn as a clipped, shifted slice of the one shaped line. The
//! shaped line's render node is built once (per color) and reused by every line and
//! every frame, so a re-wrap never touches glyphs again.
//!
//! Limits (fine for this demo, not for a general label): left-to-right text only, lines
//! break after whitespace only (not full Unicode line breaking; Pango's break table isn't
//! in the Rust bindings), shaping across a line break is kept from the unwrapped line, no
//! selection or markup, and words longer than a line are cut instead of broken.

use std::cell::{Cell, RefCell};

use gtk::{glib, graphene, pango, prelude::*, subclass::prelude::*};

#[derive(Clone, Copy, Debug)]
struct Segment {
    start: f64,
    /// End of the visible part (trailing spaces excluded).
    end: f64,
}

/// (width, line limit) the cached lines were broken for.
type LinesKey = (i32, usize);

#[derive(Clone, Copy, Debug)]
struct Line {
    start: f64,
    /// Visible width of the line.
    width: f64,
    /// Draw "…" after this line.
    ellipsis: bool,
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct FastLabel {
        pub(super) text: RefCell<String>,
        pub(super) max_lines: Cell<u32>,
        pub(super) layout: RefCell<Option<pango::Layout>>,
        pub(super) ellipsis: RefCell<Option<pango::Layout>>,
        pub(super) segments: RefCell<Vec<Segment>>,
        pub(super) line_height: Cell<f64>,
        pub(super) ellipsis_width: Cell<f64>,
        pub(super) total_width: Cell<f64>,
        /// Lines for the last (width, line limit) asked for.
        pub(super) lines: RefCell<Option<(LinesKey, Vec<Line>)>>,
        /// Render nodes of the whole shaped line and of "…", for one color.
        pub(super) nodes: RefCell<Option<(gtk::gdk::RGBA, gtk::gsk::RenderNode, gtk::gsk::RenderNode)>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for FastLabel {
        const NAME: &'static str = "SmthFastLabel";
        type Type = super::FastLabel;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.set_accessible_role(gtk::AccessibleRole::Label);
        }
    }

    impl ObjectImpl for FastLabel {}

    impl WidgetImpl for FastLabel {
        fn request_mode(&self) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::HeightForWidth
        }

        fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            self.ensure_shaped();
            match orientation {
                gtk::Orientation::Horizontal => {
                    // Like a wrapping GtkLabel with a small max-width-chars: the parent decides.
                    let nat = self.total_width.get().min(100.0).ceil() as i32;
                    (self.ellipsis_width.get().ceil() as i32, nat, -1, -1)
                }
                _ => {
                    let width = if for_size < 0 { self.total_width.get().min(100.0) as i32 } else { for_size };
                    let lines = self.lines_for(width, self.max_lines.get() as usize).len().max(1);
                    let h = (lines as f64 * self.line_height.get()).ceil() as i32;
                    (self.line_height.get().ceil() as i32, h, -1, -1)
                }
            }
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            self.ensure_shaped();
            let obj = self.obj();
            let Some((layout, ellipsis)) = self.cached_nodes(&obj.color()) else { return };
            let line_h = self.line_height.get();
            // Only as many lines as the allocation has room for; the last one gets "…".
            let fits = (obj.height() as f64 / line_h).floor().max(1.0) as usize;
            let max = self.max_lines.get() as usize;
            let limit = if max == 0 { fits } else { fits.min(max) };
            let lines = self.lines_for(obj.width(), limit);
            for (k, line) in lines.iter().enumerate() {
                let y = k as f64 * line_h;
                snapshot.push_clip(&graphene::Rect::new(0.0, y as f32, line.width as f32, line_h as f32));
                snapshot.save();
                snapshot.translate(&graphene::Point::new(-line.start as f32, y as f32));
                snapshot.append_node(&layout);
                snapshot.restore();
                snapshot.pop();
                if line.ellipsis {
                    snapshot.save();
                    snapshot.translate(&graphene::Point::new(line.width as f32, y as f32));
                    snapshot.append_node(&ellipsis);
                    snapshot.restore();
                }
            }
        }

        fn root(&self) {
            self.parent_root();
            // Now in a window with its final style: shape (again) with that font.
            self.layout.replace(None);
            self.lines.replace(None);
            self.obj().queue_resize();
        }
    }

    impl FastLabel {
        /// Render nodes for the shaped line and "…" in `color`, built once.
        fn cached_nodes(&self, color: &gtk::gdk::RGBA) -> Option<(gtk::gsk::RenderNode, gtk::gsk::RenderNode)> {
            if let Some((c, line, ellipsis)) = self.nodes.borrow().as_ref()
                && c == color {
                    return Some((line.clone(), ellipsis.clone()));
                }
            let build = |layout: &pango::Layout| {
                let s = gtk::Snapshot::new();
                s.append_layout(layout, color);
                s.to_node()
            };
            let line = build(self.layout.borrow().as_ref()?)?;
            let ellipsis = build(self.ellipsis.borrow().as_ref()?)?;
            self.nodes.replace(Some((*color, line.clone(), ellipsis.clone())));
            Some((line, ellipsis))
        }

        /// Shape the text once, as a single unwrapped line, and record its segments.
        pub(super) fn ensure_shaped(&self) {
            if self.layout.borrow().is_some() {
                return;
            }
            let obj = self.obj();
            let text = self.text.borrow().clone();
            let layout = obj.create_pango_layout(Some(&text));
            let ellipsis = obj.create_pango_layout(Some("…"));
            let (total_w, line_h) = layout.pixel_size();
            let x_at = |index: usize| -> f64 {
                if index >= text.len() { total_w as f64 } else { layout.index_to_pos(index as i32).x() as f64 / pango::SCALE as f64 }
            };

            // Break opportunities: before every character that follows whitespace.
            let mut breaks = vec![0];
            let mut prev_space = false;
            for (i, c) in text.char_indices() {
                if prev_space && !c.is_whitespace() {
                    breaks.push(i);
                }
                prev_space = c.is_whitespace();
            }
            breaks.push(text.len());

            let segments = breaks
                .windows(2)
                .map(|w| {
                    let visible_end = w[0] + text[w[0]..w[1]].trim_end().len();
                    Segment { start: x_at(w[0]), end: x_at(visible_end) }
                })
                .collect();

            self.ellipsis_width.set(ellipsis.pixel_size().0 as f64);
            self.total_width.set(total_w as f64);
            self.line_height.set(line_h as f64);
            self.segments.replace(segments);
            self.layout.replace(Some(layout));
            self.ellipsis.replace(Some(ellipsis));
            self.lines.replace(None);
            self.nodes.replace(None);
        }

        /// Greedy line breaking at `width`; cached for the last width.
        pub(super) fn lines_for(&self, width: i32, max_lines: usize) -> Vec<Line> {
            if let Some((w, lines)) = self.lines.borrow().as_ref()
                && *w == (width, max_lines) {
                    return lines.clone();
                }
            let width_f = width as f64;
            let segments = self.segments.borrow();
            let mut lines = Vec::new();
            let mut i = 0;
            while i < segments.len() {
                let start = segments[i].start;
                let mut j = i;
                while j + 1 < segments.len() && segments[j + 1].end - start <= width_f {
                    j += 1;
                }
                lines.push(Line { start, width: (segments[j].end - start).min(width_f), ellipsis: false });
                i = j + 1;
                if max_lines > 0 && lines.len() == max_lines && i < segments.len() {
                    // Last allowed line: shorten it so "…" fits after it.
                    let available = width_f - self.ellipsis_width.get();
                    let last = lines.last_mut().expect("just pushed");
                    let mut end = segments[i - 1].end;
                    let mut k = i - 1;
                    while end - start > available && k > 0 && segments[k - 1].end > start {
                        k -= 1;
                        end = segments[k].end;
                    }
                    last.width = (end - start).min(available).max(0.0);
                    last.ellipsis = true;
                    break;
                }
            }
            self.lines.replace(Some(((width, max_lines), lines.clone())));
            lines
        }
    }
}

glib::wrapper! {
    /// A wrapping label whose re-wrap at a new width costs a few microseconds: it shapes
    /// its text once as one line and re-breaks it with arithmetic, like Android's
    /// `PrecomputedText`.
    ///
    /// **A measuring stick, not a label to ship.** It shows the lower bound for text cost
    /// during layout animations, and lacks most of `GtkLabel`: left-to-right text only,
    /// breaks after whitespace only, no selection or markup, long words are cut. Use
    /// `GtkLabel` in apps; the real fix for its re-wrap cost belongs in Pango (see the
    /// repository's Pango fork).
    pub struct FastLabel(ObjectSubclass<imp::FastLabel>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl FastLabel {
    /// A label showing `text`, wrapped at its width.
    pub fn new(text: &str) -> Self {
        let obj: Self = glib::Object::new();
        obj.imp().text.replace(text.to_owned());
        obj.update_property(&[gtk::accessible::Property::Label(text)]);
        obj
    }

    /// Maximum number of lines (0 = unlimited); the last one ends in "…" if text is left.
    pub fn set_lines(&self, lines: u32) {
        let imp = self.imp();
        if imp.max_lines.replace(lines) != lines {
            imp.lines.replace(None);
            self.queue_resize();
        }
    }
}
