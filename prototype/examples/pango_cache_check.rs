//! Correctness check for a Pango shaping cache across width changes.
//!
//! For many texts, one `PangoLayout` is re-used across a sweep of widths (and wrap,
//! ellipsize and height changes), the way a label is during an animation. At every step
//! its full output (lines, runs, glyphs, positions) is compared with a fresh layout that
//! has the same settings. Any difference means the cache returned stale shaping.
//! Run against a Pango build: `LD_LIBRARY_PATH=…/pango/build/pango cargo run --release --example pango_cache_check`

use gtk::{pango, prelude::*};

const TEXTS: &[(&str, bool)] = &[
    ("A longer text. It wraps over several lines, so a taller tile shows more of it and a short tile cuts it off with an ellipsis at the end of the last line that fits.", false),
    ("Supercalifragilisticexpialidocious antidisestablishmentarianism pneumonoultramicroscopicsilicovolcanoconiosis floccinaucinihilipilification", false),
    ("office affluent ﬁnal waffle shuffle difficult ffi ffl — ligatures across breaks", false),
    ("مرحبا بالعالم، هذا نص عربي طويل يلتف على عدة أسطر لاختبار التشكيل والانكسار", false),
    ("שלום עולם, זה טקסט עברי ארוך mixed with English words and 123 numbers שעובר כמה שורות", false),
    ("हिन्दी पाठ जो कई पंक्तियों में लपेटता है और संयुक्ताक्षर क्षत्रिय श्रृंखला रखता है", false),
    ("日本語のテキストは単語の間に空白がありませんが、行は文字の間で折り返されます。中文也是这样。", false),
    ("Emoji 👩‍👩‍👧‍👦 family 🏳️‍🌈 flag 👍🏽 skin tone and text that keeps going on and on", false),
    ("Tabs\tbetween\twords\tand\tmore tabs\there\tto\twrap", false),
    ("First paragraph that wraps a little.\nSecond paragraph, also long enough to wrap twice or more.\n\nFourth after an empty one.", false),
    ("<b>Bold</b> and <i>italic</i> and <span letter_spacing=\"2048\">spaced out</span> and <span font_family=\"monospace\">mono text</span> with <span size=\"x-large\">big</span> words wrapping", true),
    ("<span insert_hyphens=\"true\">Hyphenation\u{AD}candidates with soft\u{AD}hyphens in\u{AD}side long\u{AD}er words</span> wrapping text", true),
];

/// Everything the layout produced: lines, runs (with font and position) and glyphs.
fn output(layout: &pango::Layout) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    let _ = write!(out, "{} lines {:?}|", layout.line_count(), layout.pixel_size());
    for line in layout.lines_readonly() {
        let _ = write!(out, "L{}+{} ", line.start_index(), line.length());
    }
    let mut iter = layout.iter();
    loop {
        let ext = iter.run_extents().1;
        if let Some(run) = iter.run_readonly() {
            let item = run.item();
            let font = item.analysis().font().describe().to_string();
            let _ = write!(out, "R{}+{} {font} x{} y{}:", item.offset(), item.length(), ext.x(), ext.y());
            let glyphs = run.glyph_string();
            for (g, c) in glyphs.glyph_info().iter().zip(glyphs.log_clusters()) {
                let geo = g.geometry();
                let _ = write!(out, "{}/{}/{}/{}/{} ", g.glyph(), geo.width(), geo.x_offset(), geo.y_offset(), c);
            }
        } else {
            out.push_str("EOL ");
        }
        if !iter.next_run() {
            break;
        }
    }
    out
}

fn main() {
    gtk::init().expect("gtk");
    println!("Pango {}", pango::version_string());
    let label = gtk::Label::new(None);
    let context = label.pango_context();

    let configs: &[(pango::WrapMode, pango::EllipsizeMode, i32)] = &[
        (pango::WrapMode::Word, pango::EllipsizeMode::None, -1),
        (pango::WrapMode::WordChar, pango::EllipsizeMode::None, -1),
        (pango::WrapMode::Char, pango::EllipsizeMode::None, -1),
        (pango::WrapMode::WordChar, pango::EllipsizeMode::End, -2),
        (pango::WrapMode::WordChar, pango::EllipsizeMode::End, -1),
        (pango::WrapMode::Word, pango::EllipsizeMode::Middle, -3),
        (pango::WrapMode::Word, pango::EllipsizeMode::Start, -2),
    ];

    let (mut checked, mut failed) = (0, 0);
    for (text, markup) in TEXTS {
        let alt = TEXTS[(TEXTS.iter().position(|t| t.0 == *text).unwrap() + 3) % TEXTS.len()];
        // Every few steps the text or the font changes too: the cache must be dropped then.
        let set_step = |l: &pango::Layout, k: usize| {
            let (t, m) = if k % 9 == 4 { alt } else { (*text, *markup) };
            // set_text keeps the attributes set_markup left behind, so clear them first.
            l.set_attributes(None);
            if m { l.set_markup(t) } else { l.set_text(t) }
            let font = (k % 6 == 3).then(|| pango::FontDescription::from_string("Serif Bold 13"));
            l.set_font_description(font.as_ref());
        };
        let set = |l: &pango::Layout| set_step(l, 0);
        let reused = pango::Layout::new(&context);
        set(&reused);
        // Sweep up and down, switching settings in between, so the cache sees every kind
        // of change it is kept across.
        let widths: Vec<i32> = (15..420).step_by(7).chain((15..420).rev().step_by(11)).collect();
        for (k, &w) in widths.iter().enumerate() {
            let (wrap, ellipsize, height) = configs[k % configs.len()];
            if std::env::var_os("CHECK_TRACE").is_some() {
                eprintln!("{:?} width {w} {wrap:?} {ellipsize:?} height {height}", &text[..text.char_indices().nth(20).map_or(text.len(), |c| c.0)]);
            }
            let l = &reused;
            // Only touch text and font when they change, like a label does.
            if k % 9 == 4 || k % 9 == 5 || k % 6 == 3 || k % 6 == 4 {
                set_step(l, k);
            }
            l.set_wrap(wrap);
            l.set_ellipsize(ellipsize);
            l.set_height(height);
            l.set_width(w * pango::SCALE);
            l.set_indent(if k % 5 == 0 { 10 * pango::SCALE } else { 0 });
            l.set_justify(k % 4 == 0);
            let fresh = pango::Layout::new(&context);
            set_step(&fresh, k);
            fresh.set_wrap(wrap);
            fresh.set_ellipsize(ellipsize);
            fresh.set_height(height);
            fresh.set_width(w * pango::SCALE);
            fresh.set_indent(if k % 5 == 0 { 10 * pango::SCALE } else { 0 });
            fresh.set_justify(k % 4 == 0);

            checked += 1;
            if output(&reused) != output(&fresh) {
                failed += 1;
                if failed <= 5 {
                    eprintln!("MISMATCH: {:?} width {w} {wrap:?} {ellipsize:?} height {height}", &text[..text.char_indices().nth(20).map_or(text.len(), |c| c.0)]);
                }
            }
        }
    }
    println!("{checked} layouts checked, {failed} differ");
    std::process::exit(if failed == 0 { 0 } else { 1 });
}
