//! Micro-benchmark: what does re-wrapping a label's text at a new width cost in Pango?
//! Run: cargo run --release --example pango_cost

use std::time::Instant;

use gtk::{pango, prelude::*};

const TEXT: &str = "A longer text. It wraps over several lines, so a taller tile shows more of it and a \
                    short tile cuts it off with an ellipsis at the end of the last line that fits.";

fn main() {
    gtk::init().expect("gtk");
    let label = gtk::Label::new(None);
    let context = label.pango_context();
    let n = 2000;

    // 1. New width on the same layout: Pango re-itemizes and re-shapes.
    let layout = pango::Layout::new(&context);
    layout.set_text(TEXT);
    layout.set_wrap(pango::WrapMode::WordChar);
    let t = Instant::now();
    for i in 0..n {
        layout.set_width((180 + (i % 200)) * pango::SCALE);
        let _ = layout.line_count();
    }
    println!("set_width + relayout:        {:6.1} µs", t.elapsed().as_micros() as f64 / n as f64);

    // 2. Same width again: cached.
    let t = Instant::now();
    for _ in 0..n {
        layout.set_width(250 * pango::SCALE);
        let _ = layout.line_count();
    }
    println!("same width (cached):         {:6.1} µs", t.elapsed().as_micros() as f64 / n as f64);

    // 3. With ellipsize + 2 lines, like the tiles.
    layout.set_ellipsize(pango::EllipsizeMode::End);
    layout.set_height(-2);
    let t = Instant::now();
    for i in 0..n {
        layout.set_width((180 + (i % 200)) * pango::SCALE);
        let _ = layout.line_count();
    }
    println!("relayout, ellipsize 2 lines: {:6.1} µs", t.elapsed().as_micros() as f64 / n as f64);

    // 4. Drawing the layout into a snapshot (no re-layout).
    layout.set_width(250 * pango::SCALE);
    let _ = layout.line_count();
    let t = Instant::now();
    for _ in 0..n {
        let snapshot = gtk::Snapshot::new();
        snapshot.append_layout(&layout, &gtk::gdk::RGBA::BLACK);
        let _ = snapshot.to_node();
    }
    println!("snapshot append_layout:      {:6.1} µs", t.elapsed().as_micros() as f64 / n as f64);

    // 5. A full label at a new width: measure, allocate. Mostly the first of the ten
    // sweeps: after it GTK's size request cache answers `measure` and nothing asks for
    // the layout (pango_breakdown times the warm and cold cases).
    let label = gtk::Label::builder().label(TEXT).wrap(true).wrap_mode(pango::WrapMode::WordChar).max_width_chars(10).build();
    let t = Instant::now();
    for i in 0..n {
        let w = 180 + (i % 200);
        let (_, nat, _, _) = label.measure(gtk::Orientation::Vertical, w);
        label.allocate(w, nat, -1, None);
    }
    println!("label measure+allocate:      {:6.1} µs", t.elapsed().as_micros() as f64 / n as f64);
}
