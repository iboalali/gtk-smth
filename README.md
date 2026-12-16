# gtk-smth

Smooth GTK: animation and performance for the GTK4 / libadwaita / relm4 stack. Animated
layout changes that can be retargeted mid-flight, and the work underneath that keeps them
smooth on low-end hardware, down to a [Pango shaping cache](shaping-cache.md) published
as a fork, [iboalali/pango](https://github.com/iboalali/pango).

What's left: [TODO.md](TODO.md). Changes per version: [CHANGELOG.md](CHANGELOG.md). How it
came about, with the measurements: [research.md](research.md).

License: LGPL-2.1-or-later (see [COPYING](COPYING)).

## What's here

A Cargo workspace:

| Path | What |
|---|---|
| [gtk-smth/](gtk-smth/) | The library, crate `gtk-smth` (`gtk_smth`): `AnimatedContainer` (children animate to wherever its layout puts them, with `GtkFlowBox`'s stock behaviour) and its layouts (grid, flow, list, masonry, featured, panes, tab strip); children flying between containers; shared element transitions and container transforms; `ListAnimator` for stock list and grid views; springs, timed curves and motion settings; relm4 support behind the `relm4` feature |
| [demos/](demos/) | Crate `gtk-smth-demos`: a demo for each feature, the benchmarks and the scripted tours. How to run them: [demos/README.md](demos/README.md) |
| [shaping-cache.md](shaping-cache.md), [pango-patches/](pango-patches/) | The Pango shaping cache, published as the [fork](https://github.com/iboalali/pango) |
| [docs/](docs/) | Guides: [using it in an app](docs/guide.md) (start here), [the container, layouts and `ListAnimator`](docs/animated-container.md), [shared element transitions](docs/shared-elements.md), [drag and drop](docs/drag-and-drop.md) |
| [research.md](research.md), [shared-elements-research.md](shared-elements-research.md), [shared-element-design.md](shared-element-design.md) | The research and design logs, with what was built and measured |

## Using it in an app

The integration guide, [docs/guide.md](docs/guide.md), walks through each part with Rust and
relm4 examples, and how to ship the Pango fork with an app.

Add the library as a git dependency pinned to a tag, with the GTK, libadwaita and relm4
feature levels your app uses (the library itself asks only for GTK 4.14):

```toml
[dependencies]
gtk-smth = { git = "https://github.com/iboalali/gtk-smth", tag = "v0.5.10" }
# with relm4: features = ["relm4"]
gtk = { package = "gtk4", version = "0.11", features = ["gnome_50"] }
adw = { package = "libadwaita", version = "0.9", features = ["v1_9"] }
relm4 = { version = "0.11", features = ["gnome_50", "libadwaita", "macros"] }
```

The [Pango fork](https://github.com/iboalali/pango) is not part of this dependency: GTK
loads Pango from the system, and everything here works with the system's Pango. The fork
only makes text that re-wraps during an animation cheaper (`SizeMode::Scale` and
move-as-picture avoid that cost without it). To use it, start the app with
`LD_LIBRARY_PATH` set to the fork's build, or build it as a module of the app's Flatpak;
see [shaping-cache.md](shaping-cache.md).

```rust
use gtk::prelude::*;
use gtk_smth::prelude::*;
use gtk_smth::{AnimatedContainer, AnimatedLayoutManager, ChildLayout, MasonryLayout};

let container = AnimatedContainer::new();
let masonry = MasonryLayout::new();
masonry.set_columns(3);
container.set_layout(masonry.upcast_ref::<AnimatedLayoutManager>());
container.set_reorderable(true);
container.append(&gtk::Label::new(Some("One")), ChildLayout::default());
container.append(&gtk::Label::new(Some("Wide")), ChildLayout { columns: 2, ..Default::default() });
scrolled_window.set_child(Some(&container));
```

With relm4, `AnimatedContainer` is a factory view: `FactoryVecDeque::builder().launch(AnimatedContainer::new())`,
and each component's `Position` is its `ChildLayout`. A spring on its own, for a custom-drawn
canvas:

```rust
let zoom = gtk_smth::spring::SpringAnimation::new(&drawing_area, 1.0_f64);
zoom.set_precision(0.0005);
zoom.connect_value_changed(glib::clone!(#[weak] drawing_area, move |_| drawing_area.queue_draw()));
zoom.animate_to(2.0); // again mid-flight: it turns around, keeping its speed
```

A timed curve works the same way, for transitions a design specifies by duration and easing
(Material 3's tokens are in `gtk_smth::motion`). The container and `ListAnimator` can run
on one too, instead of their springs:

```rust
use gtk_smth::motion::DurationToken;
use gtk_smth::timed::{Easing, TimedAnimation, TimedParams};

let emphasized = TimedParams::new(DurationToken::Long2.seconds(), Easing::EMPHASIZED);
let offset = TimedAnimation::new(&drawing_area, 0.0_f64);
offset.set_params(emphasized);
offset.animate_to(240.0); // a new target mid-flight adds a curve on top: no jump, no jolt
container.set_timed(Some(emphasized)); // or `timed-duration` / `timed-easing` in a .ui file
```

Drag to reorder keeps the reorder spring even with a timed curve set, so the children
follow the pointer. A layout can bring its own timing: `TabStripLayout` times everything
like libadwaita's tab bar. Setting a spring or a timed curve on the container overrides it.

Everything follows the desktop's motion settings: with reduced motion the container and
`ListAnimator` crossfade instead of moving (a re-layout caused by a resize alone, such
as a grid getting another column count, changes at once), with animations off they change
at once. Time starts with the first frame that shows a change, so a slow first frame (building many
widgets, decoding a picture) doesn't make an animation skip its start.

A child that moves to another container flies there from where it was, drawn above both
(put a `TransitionLayer` around the window's content, so scrolled windows and pages on
the way don't cut it off), and keeps its speed if it is sent on mid-flight. Between two
`AnimatedContainer`s it needs nothing more than the move; with bound models, moving the
same item object from one model to the other does it:

```rust
let layer = gtk_smth::TransitionLayer::new();
layer.set_child(Some(&content)); // the columns, in their scrolled windows
window.set_content(Some(&layer));

todo.move_child_to(&card, &done, 0); // or todo.remove(&card); done.append(&card, ...)
gtk_smth::Departure::remember(&widget); // leaving a plain GtkBox: remember where it was
sidebar.remove(&widget);
done.append(&widget, ChildLayout::default()); // flies from the sidebar
```

Flying is the default; the receiving container can turn it off (`accept-arrivals`: what
comes in grows in like a new child while the old place fades out), and one move can opt
out with `Departure::forget(&card)` between the removal and the insertion.

Every layout can also hand a dragged child over to a drag and drop (`can-drag-out`,
`drag-out`), make room for a drop from another container or window (`begin_drop`,
`finish_drop`), and fly a cancelled drag back into its place (`DragReturn`). How, with the
Wayland and X11 details and the content type to use, is in
[docs/drag-and-drop.md](docs/drag-and-drop.md).

A child whose layout is expensive (a long document, markdown rendered into many labels)
can move laid out once at its final size and scaled into its moving box, like Compose's
`ScaleToBounds`, instead of being laid out at every in-between size;
`move-as-picture` draws it as a texture while it moves:

```rust
let item = container.append(&document, ChildLayout::default()).unwrap();
item.set_size_mode(gtk_smth::SizeMode::Scale); // just this child; or the container's size-mode
item.set_scale_fit(gtk_smth::ScaleFit::FillWidth);
item.set_move_as_picture(true);
```

When a child's content changes as it moves (a card with a fuller look at a bigger span,
new content while it moves as a picture), `content-fade` crossfades its old look into the
new one over the move, with the container transform's fade modes, instead of jumping;
`crossfade_content` asks for one at any other moment.

A long list stays a stock `GtkListView` (or `GtkGridView`), so GTK keeps creating widgets
only for the visible rows, scrolling, selecting and reporting it to screen readers;
`ListAnimator` makes its model changes glide:

```rust
let selection = gtk::MultiSelection::new(Some(filter_model));
let list = gtk::ListView::new(Some(selection), Some(signal_factory)); // a GtkSignalListItemFactory
let scrolled = gtk::ScrolledWindow::builder().child(&list).build();
let animator = gtk_smth::ListAnimator::new();
animator.set_child(Some(&scrolled));
animator.set_list(Some(&list)); // wraps the list's model in a pass-through ListAnimatorModel
// put `animator` where the scrolled window would go
```

With relm4, pass a `TypedListView`'s or `TypedGridView`'s `view` to `set_list`. What it
can't do (and why a virtualized `AnimatedContainer` may still be needed for some apps) is
in [findings.md](findings.md#findings-from-animating-a-stock-list-view-listanimator).

The API docs: `cargo doc -p gtk-smth --features relm4 --open`. They start with an overview
and both examples in full. In `.ui` files the types are `SmthAnimatedContainer`,
`SmthAnimatedContainerItem`, `SmthGridLayout`, ... (call `gtk_smth::init()` before building).

Requirements: GTK ≥ 4.14 and gtk4-rs 0.11 (any feature level up to `v4_22` / `gnome_50`);
libadwaita isn't needed by the library; relm4 0.11 with the `relm4` feature. Rust ≥ 1.92
(gtk4-rs 0.11's minimum), ≥ 1.93 with the `relm4` feature (relm4 0.11's).
One behaviour needs a newer GTK: a screen reader is told that focus moved to a canvas
box (`SharedBounds`) only with GTK ≥ 4.18; with 4.14–4.16 the box is still reachable
but the move isn't announced (the function is looked up at run time).

**Versions.** Releases are git tags (`v0.1.0`, ...), listed in [CHANGELOG.md](CHANGELOG.md).
While the version is 0.x, a breaking change bumps the minor version (0.1 → 0.2) and
everything else the patch version (0.1.0 → 0.1.1), as Cargo reads 0.x versions: pin a tag
and read the changelog before moving to a new minor version. Items marked `#[doc(hidden)]`
and `gtk_smth::__private` are for this repository's demos and tests, not part of the API.

### Shared element transitions

An element (a photo, a title, a row) that is on two screens moves from its place on one
to its place on the other instead of the old view cutting to the new one. Wrap each end
in a `SharedElement` with the same key, under one `TransitionLayer`. With libadwaita's
`AdwNavigationView`, tell the layer which view to follow and push:

```rust
use gtk_smth::{ScaleFit, SharedElement, TransitionLayer};

let layer = TransitionLayer::new();
layer.set_child(Some(&nav_view));            // both pages are under it
layer.set_navigation_view(Some(&nav_view));

let tile = SharedElement::new("photo-42");   // in the grid, on the root page
tile.set_child(Some(&thumbnail));
let hero = SharedElement::new("photo-42");   // on the detail page: the same key
hero.set_child(Some(&picture));
hero.set_scale_fit(ScaleFit::Cover);

nav_view.push(&detail_page);                 // the photo flies with the page
```

The elements move on the view's own progress: in step with the page, under the fingers
of a swipe back, back to the page if the swipe is let go early. Anywhere else (a
`GtkStack`, a revealer, a panel), `layer.begin_transition_for(["photo-42"])`, then change
what is shown. Also: container transforms (a row or a button that opens into a page,
`SharedMode::Bounds`, with Material's fades, scrim and shadow), rows of list, grid and
column views (back to a row that was scrolled away, over the list's edge or scrolled to
it), boxes a canvas draws itself (`register_bounds`), libadwaita's dialogs
(`SmthApplicationWindow`), `.ui` files and relm4, reduced motion (crossfades) and
interruptions with speed.

**[The user guide](docs/shared-elements.md)** has the concepts, a how-to for each case
with Rust and relm4 examples, the motion levels, software rendering, the performance
budget with the numbers on real hardware, and the known limits. The `gallery`, `mail`,
`long-list`, `columns`, `springs` and `declarative` demos show all of it, and
`demos/scripts/bench-all.py` measures it. The design, and what was built and measured
phase by phase, is in [shared-element-design.md](shared-element-design.md).

