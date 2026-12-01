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
