//! Where does Pango's ~100 µs re-layout at a new width go? Times each stage on its own.
//! Run: cargo run --release --example pango_breakdown

use std::time::Instant;

use gtk::{pango, prelude::*};

const TEXT: &str = "A longer text. It wraps over several lines, so a taller tile shows more of it and a \
                    short tile cuts it off with an ellipsis at the end of the last line that fits.";

fn time(name: &str, n: u32, mut f: impl FnMut(u32)) {
    let t = Instant::now();
    for i in 0..n {
        f(i);
    }
    println!("{name:<44} {:6.1} µs", t.elapsed().as_secs_f64() * 1e6 / n as f64);
}

fn main() {
    gtk::init().expect("gtk");
    println!("Pango {}", pango::version_string());
    let label = gtk::Label::new(None);
    let context = label.pango_context();
    let n = 4000;
    let attrs = pango::AttrList::new();

    // Whole re-layout at a new width, as GtkLabel triggers it.
    let layout = pango::Layout::new(&context);
    layout.set_text(TEXT);
    layout.set_wrap(pango::WrapMode::WordChar);
    time("layout: set_width + relayout", n, |i| {
        layout.set_width((180 + (i % 200) as i32) * pango::SCALE);
        let _ = layout.line_count();
    });

    // Like the tiles: ellipsized after two lines.
    let ellipsized = pango::Layout::new(&context);
    ellipsized.set_text(TEXT);
    ellipsized.set_wrap(pango::WrapMode::WordChar);
    ellipsized.set_ellipsize(pango::EllipsizeMode::End);
    ellipsized.set_height(-2);
    time("layout: relayout, ellipsize after 2 lines", n, |i| {
        ellipsized.set_width((180 + (i % 200) as i32) * pango::SCALE);
        let _ = ellipsized.line_count();
    });

    // One unwrapped line (itemize + shape + one line, no breaking).
    let single = pango::Layout::new(&context);
    single.set_text(TEXT);
    time("layout: no width (one line)", n, |_| {
        single.context_changed();
        let _ = single.line_count();
    });

    // GtkLabel at a new width. GTK's size request cache keeps the measured height for a
    // range of widths, so during an animation `measure` mostly finds it there ("seen");
    // a width it hasn't seen yet is measured on a copy of the label's layout ("new":
    // the first sweep of a fresh label, its width-for-height already measured). Either
    // way the label's own layout is then laid out at the new width, as its snapshot asks.
    let label_for = |ellipsize: bool| {
        let label = gtk::Label::builder()
            .label(TEXT)
            .wrap(true)
            .wrap_mode(pango::WrapMode::WordChar)
            .max_width_chars(10)
            .build();
        if ellipsize {
            label.set_ellipsize(pango::EllipsizeMode::End);
            label.set_lines(2);
        }
        label
    };
    let step = |label: &gtk::Label, i: u32| {
        let w = 180 + (i % 200) as i32;
        let (_, nat, _, _) = label.measure(gtk::Orientation::Vertical, w);
        label.allocate(w, nat, -1, None);
        let _ = label.layout().pixel_extents();
    };
    for (name, ellipsize) in [("wrapped", false), ("ellipsized", true)] {
        let label = label_for(ellipsize);
        for i in 0..400 {
            step(&label, i);
        }
        time(&format!("GtkLabel {name}: width seen before"), n, |i| step(&label, i));
        let mut spent = std::time::Duration::ZERO;
        for _ in 0..n / 200 {
            let label = label_for(ellipsize);
            let _ = label.measure(gtk::Orientation::Horizontal, -1);
            label.allocate(400, 100, -1, None);
            let t = Instant::now();
            for i in 0..200 {
                step(&label, i);
            }
            spent += t.elapsed();
        }
        println!("{:<44} {:6.1} µs", format!("GtkLabel {name}: new width"), spent.as_secs_f64() * 1e6 / (n / 200 * 200) as f64);
    }

    // The stages, by hand.
    let items = pango::itemize(&context, TEXT, 0, TEXT.len() as i32, &attrs, None);
    println!("({} items)", items.len());
    time("itemize", n, |_| {
        let _ = pango::itemize(&context, TEXT, 0, TEXT.len() as i32, &attrs, None);
    });
    time("shape all items (HarfBuzz)", n, |_| {
        for item in &items {
            let mut glyphs = pango::GlyphString::new();
            let (o, l) = (item.offset() as usize, item.length() as usize);
            pango::shape_full(&TEXT[o..o + l], Some(TEXT), item.analysis(), &mut glyphs);
        }
    });
}
