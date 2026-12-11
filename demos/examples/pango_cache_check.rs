//! Correctness check for a Pango shaping cache across width changes.
//!
//! For many texts, one `PangoLayout` is re-used across a sweep of widths (and wrap,
//! ellipsize, height, indent and justify changes), the way a label is during an animation.
//! At every step its full output (lines, runs, fonts, positions, glyphs, and the ink and
//! logical extents of the layout and each line, run and cluster) is compared with a
//! fresh layout that has the same settings. Any difference means the cache returned stale
//! shaping. Scenarios on top of the sweep:
//!
//! - `layout`: text, markup, font, tabs, auto-dir and single-paragraph changes on the layout
//! - `vertical`: the same with vertical text (context gravity east)
//! - `context`: font, language, matrix, base direction and glyph rounding changed on the
//!   *context*, without telling the layout (it has to notice through the context serial)
//! - `copy`: `pango_layout_copy` of the re-used layout, and sweeping on the copy
//! - `fontmap`: `pango_font_map_changed` in between (as when fonts are installed)
//! - `copy+`: the `layout` and `context` changes together, with a copy of the re-used
//!   layout checked at every step (`GtkLabel` measures new widths on a copy)
//!
//! Run against a Pango build:
//! `LD_LIBRARY_PATH=…/pango/build/pango cargo run --release --example pango_cache_check`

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

fn rect(r: pango::Rectangle) -> (i32, i32, i32, i32) {
    (r.x(), r.y(), r.width(), r.height())
}

/// Everything the layout produced: lines, runs (with font and position), glyphs, and the
/// ink and logical extents of the layout, each line, run and cluster.
fn output(layout: &pango::Layout) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    let (ink, logical) = layout.extents();
    let _ = write!(
        out,
        "{} lines {:?} {:?} {:?} b{}|",
        layout.line_count(),
        layout.pixel_size(),
        rect(ink),
        rect(logical),
        layout.baseline()
    );
    for line in layout.lines_readonly() {
        let (ink, logical) = line.extents();
        let _ = write!(out, "L{}+{} {:?} {:?} ", line.start_index(), line.length(), rect(ink), rect(logical));
    }
    let mut iter = layout.iter();
    loop {
        let (ink, ext) = iter.run_extents();
        if let Some(run) = iter.run_readonly() {
            let item = run.item();
            let font = item.analysis().font().describe().to_string();
            let _ = write!(out, "R{}+{} {font} {:?} {:?}:", item.offset(), item.length(), rect(ink), rect(ext));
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
    let mut iter = layout.iter();
    loop {
        let (ink, logical) = iter.cluster_extents();
        let _ = write!(out, "C{} {:?} {:?} ", iter.index(), rect(ink), rect(logical));
        if !iter.next_cluster() {
            break;
        }
    }
    out
}

/// Layout-level state at step `k` of a sweep: text, font, tabs, direction, paragraphs.
#[derive(Clone, PartialEq)]
struct LayoutState {
    text: (&'static str, bool),
    font: Option<&'static str>,
    tabs: bool,
    auto_dir: bool,
    single_paragraph: bool,
}

impl LayoutState {
    fn at(text: usize, k: usize, changes: bool) -> Self {
        let own = TEXTS[text];
        if !changes {
            return Self { text: own, font: None, tabs: false, auto_dir: true, single_paragraph: false };
        }
        Self {
            text: if k % 9 == 4 { TEXTS[(text + 3) % TEXTS.len()] } else { own },
            font: (k % 6 == 3).then_some("Serif Bold 13"),
            tabs: k % 10 >= 7,
            auto_dir: k % 14 < 11,
            single_paragraph: k % 16 == 9,
        }
    }

    /// Set everything (on a fresh layout).
    fn apply(&self, l: &pango::Layout) {
        self.apply_changes(l, None);
    }

    /// Call only the setters whose value differs from `previous`, so each setter is tested
    /// on its own (`set_text` alone would already drop the cache).
    fn apply_changes(&self, l: &pango::Layout, previous: Option<&Self>) {
        let changed = |f: fn(&Self) -> bool| previous.is_none_or(|p| f(p) != f(self));
        if previous.is_none_or(|p| p.text != self.text) {
            // set_text keeps the attributes set_markup left behind, so clear them first.
            l.set_attributes(None);
            if self.text.1 { l.set_markup(self.text.0) } else { l.set_text(self.text.0) }
        }
        if previous.is_none_or(|p| p.font != self.font) {
            l.set_font_description(self.font.map(pango::FontDescription::from_string).as_ref());
        }
        if changed(|s| s.tabs) {
            let tabs = self.tabs.then(|| {
                let mut t = pango::TabArray::new(2, true);
                t.set_tab(0, pango::TabAlign::Left, 30);
                t.set_tab(1, pango::TabAlign::Left, 75);
                t
            });
            l.set_tabs(tabs.as_ref());
        }
        if changed(|s| s.auto_dir) {
            l.set_auto_dir(self.auto_dir);
        }
        if changed(|s| s.single_paragraph) {
            l.set_single_paragraph_mode(self.single_paragraph);
        }
    }
}

const CONFIGS: &[(pango::WrapMode, pango::EllipsizeMode, i32)] = &[
    (pango::WrapMode::Word, pango::EllipsizeMode::None, -1),
    (pango::WrapMode::WordChar, pango::EllipsizeMode::None, -1),
    (pango::WrapMode::Char, pango::EllipsizeMode::None, -1),
    (pango::WrapMode::WordChar, pango::EllipsizeMode::End, -2),
    (pango::WrapMode::WordChar, pango::EllipsizeMode::End, -1),
    (pango::WrapMode::Word, pango::EllipsizeMode::Middle, -3),
    (pango::WrapMode::Word, pango::EllipsizeMode::Start, -2),
];

/// The line-breaking settings at step `k` (what the cache is kept across).
fn apply_settings(l: &pango::Layout, k: usize, width: i32) {
    let (wrap, ellipsize, height) = CONFIGS[k % CONFIGS.len()];
    l.set_wrap(wrap);
    l.set_ellipsize(ellipsize);
    l.set_height(height);
    l.set_width(width * pango::SCALE);
    l.set_indent(if k.is_multiple_of(5) { 10 * pango::SCALE } else { 0 });
    l.set_justify(k.is_multiple_of(4));
}

/// Context-level state at step `k`, for the `context` scenario.
fn apply_context(c: &pango::Context, k: usize) {
    let font = if k % 7 == 2 { "Serif 14" } else { "Sans 11" };
    c.set_font_description(&pango::FontDescription::from_string(font));
    c.set_language(Some(&pango::Language::from_string(if k % 11 == 5 { "ja" } else { "en" })));
    c.set_round_glyph_positions(k % 8 < 5);
    let scale = if k % 9 == 6 { 1.5 } else { 1.0 };
    c.set_matrix(Some(&pango::Matrix::new(scale, 0.0, 0.0, scale, 0.0, 0.0)));
    c.set_base_dir(if k % 13 == 7 { pango::Direction::Rtl } else { pango::Direction::Ltr });
}

#[derive(Clone, Copy, PartialEq)]
enum Scenario {
    Layout,
    Vertical,
    Context,
    Copy,
    FontMap,
    CopyChanges,
}

/// One sweep per text; returns (checked, differing).
fn run(label: &gtk::Label, scenario: Scenario) -> (usize, usize) {
    let (mut checked, mut failed) = (0, 0);
    let layout_changes = matches!(scenario, Scenario::Layout | Scenario::Vertical | Scenario::CopyChanges);
    let context_changes = matches!(scenario, Scenario::Context | Scenario::CopyChanges);
    for text in 0..TEXTS.len() {
        let context = label.create_pango_context();
        if scenario == Scenario::Vertical {
            context.set_base_gravity(pango::Gravity::East);
            context.set_gravity_hint(pango::GravityHint::Natural);
        }
        if context_changes {
            apply_context(&context, 0);
        }
        let mut reused = pango::Layout::new(&context);
        LayoutState::at(text, 0, layout_changes).apply(&reused);
        let mut previous = LayoutState::at(text, 0, layout_changes);

        // Sweep up and down.
        let widths: Vec<i32> = (15..420).step_by(7).chain((15..420).rev().step_by(11)).collect();
        for (k, &w) in widths.iter().enumerate() {
            match scenario {
                Scenario::Context | Scenario::CopyChanges => apply_context(&context, k),
                Scenario::FontMap if k % 5 == 3 => context.font_map().expect("font map").changed(),
                Scenario::Copy if k % 7 == 3 => {
                    let _ = reused.line_count();
                    reused = reused.copy();
                }
                _ => {}
            }
            // Only touch text, font and the rest when they change, like a label does.
            let state = LayoutState::at(text, k, layout_changes);
            if state != previous {
                state.apply_changes(&reused, Some(&previous));
                previous = state.clone();
            }
            apply_settings(&reused, k, w);

            let fresh = pango::Layout::new(&context);
            state.apply(&fresh);
            apply_settings(&fresh, k, w);

            let mut layouts = vec![reused.clone()];
            if matches!(scenario, Scenario::Copy | Scenario::CopyChanges) {
                layouts.push(reused.copy());
            }
            for l in layouts {
                checked += 1;
                if output(&l) != output(&fresh) {
                    failed += 1;
                    if failed <= 3 {
                        let t = state.text.0;
                        let short = &t[..t.char_indices().nth(20).map_or(t.len(), |c| c.0)];
                        eprintln!("  MISMATCH: {short:?} step {k} width {w}");
                    }
                }
            }
        }
    }
    (checked, failed)
}

fn main() {
    gtk::init().expect("gtk");
    println!("Pango {}", pango::version_string());
    let label = gtk::Label::new(None);

    // Sanity: the vertical context really lays text out differently.
    let cjk = TEXTS[6].0;
    let horizontal = pango::Layout::new(&label.create_pango_context());
    let vertical_ctx = label.create_pango_context();
    vertical_ctx.set_base_gravity(pango::Gravity::East);
    let vertical = pango::Layout::new(&vertical_ctx);
    for l in [&horizontal, &vertical] {
        l.set_text(cjk);
        l.set_width(200 * pango::SCALE);
    }
    assert_ne!(output(&horizontal), output(&vertical), "gravity east made no difference");

    let mut total_failed = 0;
    for (name, scenario) in [
        ("layout", Scenario::Layout),
        ("vertical", Scenario::Vertical),
        ("context", Scenario::Context),
        ("copy", Scenario::Copy),
        ("fontmap", Scenario::FontMap),
        ("copy+", Scenario::CopyChanges),
    ] {
        let (checked, failed) = run(&label, scenario);
        println!("{name:<9} {checked} layouts checked, {failed} differ");
        total_failed += failed;
    }
    std::process::exit(if total_failed == 0 { 0 } else { 1 });
}
