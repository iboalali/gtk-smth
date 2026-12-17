# Using gtk-smth in an app

This guide is for app developers. You have a GTK 4 / libadwaita app in Rust, written with
plain gtk-rs or with relm4, and you have never used gtk-smth. It covers how to add the
library, which part solves which UI problem, how to wire each part in correctly, and how
to ship the faster [Pango fork](https://github.com/iboalali/pango) with your app if you
want it.

Each section is short and links to the detailed guide for its topic. The API docs list
every type, method and property:

```bash
cargo doc -p gtk-smth --features relm4 --open
```

Examples use plain Rust first and relm4 second. [`.ui` files](#ui-files) get a short
section of their own. Every Rust example here compiles against v0.5.11.

- [What gtk-smth is](#what-gtk-smth-is)
- [Setup](#setup)
- Integration: [the container](#animatedcontainer-layouts-and-models) ·
  [springs and timed curves](#springs-and-timed-curves) ·
  [motion settings](#motion-reduced-motion-and-the-frame-pacing) ·
  [moving children](#moving-children-between-containers) ·
  [drag and drop](#drag-out-drop-in-and-dragreturn) · [long lists](#listanimator) ·
  [tab strip](#tab-strip) · [shared elements](#shared-elements) ·
  [software rendering](#software-rendering) · [`.ui` files](#ui-files)
- [The Pango fork](#the-pango-fork)
- [Upgrading between versions](#upgrading-between-versions)
- [Troubleshooting](#troubleshooting)

## What gtk-smth is

gtk-smth is a library of animated layout for GTK 4. When a container's children move,
resize, appear or go away, they animate there on springs or timed curves. A new change in
the middle of an animation turns the children towards the new target and keeps their
speed. It works with plain GTK and with relm4, and libadwaita is optional. Everything
follows the desktop's animation and reduced-motion settings.

| The problem | Use | Details |
|---|---|---|
| A container's children should animate when the layout changes: insert, remove, filter, sort, resize, drag to reorder, switching layouts | `AnimatedContainer` with a layout (`GridLayout`, `FlowLayout`, `ListLayout`, `MasonryLayout`, `FeaturedLayout`, `PaneLayout`, or your own `AnimatedLayoutManager` subclass) | [The container](#animatedcontainer-layouts-and-models), [animated-container.md](animated-container.md) |
| A long list (thousands of rows) should animate model changes | `ListAnimator` around a stock `GtkListView` or `GtkGridView` | [ListAnimator](#listanimator) |
| A child moves to another container and should fly there, not jump | `move_child_to`, `Departure`, under a `TransitionLayer` | [Moving children](#moving-children-between-containers) |
| Drag and drop between containers or windows | the container's `can-drag-out` and `drag-out`, `begin_drop` / `finish_drop` (on a container or a `ListAnimator`), `DragReturn` | [Drag and drop](#drag-out-drop-in-and-dragreturn), [drag-and-drop.md](drag-and-drop.md) |
| A browser-like tab strip | `TabStripLayout`, `TabGroup`, `TabStripShortcuts` | [Tab strip](#tab-strip) |
| A photo, title or row should fly from one screen to the next, or a row should open into a page | `SharedElement`, `TransitionLayer`, `SharedMode::Bounds` (container transform) | [Shared elements](#shared-elements), [shared-elements.md](shared-elements.md) |
| Springs or timed curves on a canvas you draw yourself | `spring::SpringAnimation`, `timed::TimedAnimation`, or `SpringValue` / `TimedValue` with `motion::AnimationClock` | [Springs and timed curves](#springs-and-timed-curves) |
| Following reduced motion and "animations off" in your own drawing | `motion::level`, `motion::connect_level_changed` | [Motion](#motion-reduced-motion-and-the-frame-pacing) |

## Setup

### The dependency

gtk-smth isn't on crates.io. Add it as a git dependency pinned to a release tag. Add GTK,
libadwaita and relm4 at the feature levels your app targets. The library itself only asks
for GTK 4.14:

```toml
[dependencies]
gtk-smth = { git = "https://github.com/iboalali/gtk-smth", tag = "v0.5.11" }
gtk = { package = "gtk4", version = "0.11", features = ["gnome_50"] }
adw = { package = "libadwaita", version = "0.9", features = ["v1_9"] }
```

With relm4, turn on the library's `relm4` feature as well:

```toml
[dependencies]
gtk-smth = { git = "https://github.com/iboalali/gtk-smth", tag = "v0.5.11", features = ["relm4"] }
gtk = { package = "gtk4", version = "0.11", features = ["gnome_50"] }
adw = { package = "libadwaita", version = "0.9", features = ["v1_9"] }
relm4 = { version = "0.11", features = ["gnome_50", "libadwaita", "macros"] }
```

The `relm4` feature makes `AnimatedContainer` a relm4 factory view. It also lets a widget
nested in `view!` become the child of a `SharedElement`, `TransitionLayer` or
`ListAnimator`, or the content of a `SmthWindow` or `SmthApplicationWindow`.

### Imports and `init()`

```rust
use gtk::prelude::*;
use gtk_smth::prelude::*; // AnimatedLayoutManagerExt, TileLayoutExt, Animatable, the window traits

pub fn startup(app: &adw::Application) {
    app.connect_startup(|_| {
        // Registers the `Smth*` GObject types. Only needed before a GtkBuilder
        // (a `.ui` file or a composite template) names them. Calling it again is harmless.
        gtk_smth::init();
    });
}
```

Types live at the crate root (`gtk_smth::AnimatedContainer`, `gtk_smth::GridLayout`, ...).
The modules `gtk_smth::spring`, `gtk_smth::timed` and `gtk_smth::motion` hold the
animation types. To write your own layout, use `gtk_smth::subclass::prelude::*`.

### Requirements

- GTK ≥ 4.14 and gtk4-rs 0.11. Any feature level up to `v4_22` / `gnome_50` works.
- libadwaita isn't needed. With it, `TransitionLayer` follows `AdwNavigationView` and
  libadwaita's dialogs, found at run time. The library was tested against libadwaita 1.9.
- relm4 0.11, with the `relm4` feature.
- Rust ≥ 1.92, or ≥ 1.93 with the `relm4` feature. These are the minimum versions of
  gtk4-rs 0.11 and relm4 0.11.

Two behaviours need a newer GTK. Both are looked up at run time, so the app still
builds and runs on 4.14:

- GTK ≥ 4.18: a screen reader is told when focus moves to a box on a canvas
  (`SharedBounds`). On 4.14–4.16 the box can still be reached, but the move isn't
  announced.
- GTK ≥ 4.20: the reduced-motion setting (`gtk-interface-reduced-motion`). Older GTK has
  no such setting, so the motion level there is only "full" or "off".

## Integration

### AnimatedContainer, layouts and models

`AnimatedContainer` behaves like `GtkFlowBox`: selection, rubber band, keyboard, list
models, filter and sort functions, accessibility. The difference is that its children
animate to wherever its layout puts them. The layout is a separate object. Swapping it
animates every child to its new place.

A child that is removed or hidden (`set_visible(false)`) leaves at once for focus,
keyboard and screen readers, while a picture of it fades and shrinks out and the others
close the gap. Shown again, it grows back in. Set `animate-hiding` to false if hidden
children should go at once.

```rust
use gtk::prelude::*;
use gtk_smth::prelude::*;
use gtk_smth::{AnimatedContainer, AnimatedLayoutManager, ChildLayout, MasonryLayout};

pub fn cards() -> gtk::ScrolledWindow {
    let container = AnimatedContainer::new();
    let masonry = MasonryLayout::new();
    masonry.set_columns(3);
    // `set_layout` is the property setter: it takes the base class.
    container.set_layout(masonry.upcast_ref::<AnimatedLayoutManager>());
    container.set_selection_mode(gtk::SelectionMode::Multiple);
    container.set_reorderable(true); // drag to reorder, off by default

    container.append(&gtk::Label::new(Some("One")), ChildLayout::default());
    let wide = gtk::Label::new(Some("Two cells wide"));
    container.append(&wide, ChildLayout { columns: 2, ..Default::default() });

    container.connect_child_activated(|_, item| println!("activated {}", item.index()));
    gtk::ScrolledWindow::builder().child(&container).build()
}
```

**With a list model**, `bind_model` works like `GtkFlowBox::bind_model`. New items grow
in and removed items fade out. An item removed and added again in the same main loop
turn keeps its widget and moves, because `GListStore` has no move of its own. Return an
`AnimatedContainerItem` from the function to set a span:

```rust
use gtk::{gio, prelude::*};
use gtk_smth::{AnimatedContainer, AnimatedContainerItem};

pub fn bound(container: &AnimatedContainer) -> gio::ListStore {
    let store = gio::ListStore::new::<gtk::StringObject>();
    container.bind_model(Some(&store), |item| {
        let text = item.downcast_ref::<gtk::StringObject>().unwrap().string();
        let item = AnimatedContainerItem::new(Some(&gtk::Label::new(Some(&text))));
        item.set_column_span(if text.len() > 12 { 2 } else { 1 });
        item.upcast()
    });
    store.append(&gtk::StringObject::new("One"));
    store.append(&gtk::StringObject::new("A longer one, two wide"));
    store
}
```

**With relm4**, `AnimatedContainer` is a factory view. The factory's order is the layout
order. Each component's `Position` is its `ChildLayout`, and the returned widget is its
`AnimatedContainerItem`. Every factory edit animates.

```rust
use gtk::prelude::*;
use gtk_smth::prelude::*;
use gtk_smth::{AnimatedContainer, AnimatedLayoutManager, ChildLayout, GridLayout};
use relm4::factory::{DynamicIndex, FactoryComponent, FactorySender, FactoryVecDeque, Position};
use relm4::prelude::*;

#[derive(Debug)]
pub struct Card(String);

#[relm4::factory(pub)]
impl FactoryComponent for Card {
    type Init = String;
    type Input = ();
    type Output = DynamicIndex; // "remove me"
    type CommandOutput = ();
    type ParentWidget = AnimatedContainer;
    type Index = DynamicIndex;

    view! {
        gtk::Box {
            set_spacing: 6,
            gtk::Label { set_label: &self.0 },
            gtk::Button {
                set_icon_name: "window-close-symbolic",
                connect_clicked[sender, index] => move |_| {
                    let _ = sender.output(index.clone());
                },
            },
        }
    }

    fn init_model(title: String, _: &DynamicIndex, _: FactorySender<Self>) -> Self {
        Card(title)
    }
}

// The factory "position" is the child's span, like `GridPosition` for `gtk::Grid`.
impl Position<ChildLayout, DynamicIndex> for Card {
    fn position(&self, _: &DynamicIndex) -> ChildLayout {
        ChildLayout::default()
    }
}

pub struct Board {
    cards: FactoryVecDeque<Card>,
    added: u32,
}

#[derive(Debug)]
pub enum Msg {
    Add,
    Remove(DynamicIndex),
    Move(usize, usize),
}

#[relm4::component(pub)]
impl SimpleComponent for Board {
    type Init = ();
    type Input = Msg;
    type Output = ();

    view! {
        gtk::Window {
            gtk::Box {
                set_orientation: gtk::Orientation::Vertical,
                gtk::Button { set_label: "Add", connect_clicked => Msg::Add },
                gtk::ScrolledWindow {
                    set_vexpand: true,
                    #[local_ref]
                    cards_widget -> AnimatedContainer {
                        set_reorderable: true,
                    },
                },
            },
        }
    }

    fn init(_: (), root: Self::Root, sender: ComponentSender<Self>) -> ComponentParts<Self> {
        let container = AnimatedContainer::new();
        let grid = GridLayout::new();
        grid.set_columns(3);
        container.set_layout(grid.upcast_ref::<AnimatedLayoutManager>());
        // Dragging and Alt+Shift+arrows ask through `reorder`. The factory owns the
        // order, so move the card there and return true.
        let input = sender.input_sender().clone();
        container.connect_reorder(move |container, item, to| {
            let children = container.layout_children();
            // `Iterator::position` by name: relm4's `Position` trait shadows `.position()`.
            if let Some(from) = Iterator::position(&mut children.iter(), |w| Some(w) == item.child().as_ref()) {
                let _ = input.send(Msg::Move(from, to as usize));
            }
            true
        });
        let cards = FactoryVecDeque::builder().launch(container).forward(sender.input_sender(), Msg::Remove);
        let model = Board { cards, added: 0 };
        let cards_widget = model.cards.widget();
        let widgets = view_output!();
        ComponentParts { model, widgets }
    }

    fn update(&mut self, msg: Msg, _: ComponentSender<Self>) {
        let mut cards = self.cards.guard();
        match msg {
            Msg::Add => {
                self.added += 1;
                cards.push_back(format!("Card {}", self.added)); // grows in
            }
            Msg::Remove(index) => {
                cards.remove(index.current_index()); // fades out, the others close the gap
            }
            Msg::Move(from, to) => cards.move_to(from, to), // glides
        }
    }
}
```

Gotchas:

- `reorderable` is off by default. A `reorder` handler returns true when it moved the
  child in the app's own model (a factory, a store). If it returns false, the container
  moves the child itself. With a bound `GListStore` and no handler, the container moves
  the item in the store.
- While a model is bound, `append`, `insert`, `remove`, `move_to` and the other mutators
  refuse. Filter and sort functions are ignored with a warning, as in `GtkFlowBox`. Use
  `GtkFilterListModel` and `GtkSortListModel` instead.
- While a sort function is set, `move_to`, `move_after`, `set_order` and unhandled
  `reorder`s are refused.
- A layout object serves one container at a time. A layout's own settings (`columns`,
  spacing, ...) are properties of the layout object, not of the container.
- relm4 only sends positions again when the order changes. A component that changes its
  own span sets it on its item (the root's parent) from `update_with_view`. The
  `tiles-relm4` demo does this.
- In handlers that can fire while relm4 tears a component down (for example
  `selected-children-changed`), use `input_sender().send(...)` and ignore the result.
  `sender.input(...)` panics after the component has shut down.
- A child whose layout is expensive (long text, many labels) can move laid out once and
  scaled: `item.set_size_mode(SizeMode::Scale)`. It can also move as a texture:
  `set_move_as_picture(true)`. Both work per item or for the whole container.
- A child whose content changes as it moves (a card with a fuller look at a bigger span,
  new content while it moves as a picture) can crossfade from its old look to the new
  one instead of jumping: `content-fade`, per item or for the whole container, with the
  container transform's fade modes. For a change the container can't see, ask for one:

  ```rust
  use gtk::prelude::*;
  use gtk_smth::{AnimatedContainer, ContentFade, SizeMode};

  pub fn crossfading_cards(container: &AnimatedContainer) {
      // Laid out once at the final size; the old look fades out as the new one comes.
      container.set_size_mode(SizeMode::Scale);
      container.set_content_fade(ContentFade::Cross);
  }

  pub fn show_details(container: &AnimatedContainer, card: &gtk::Box, details: &gtk::Label) {
      // At rest or at any moment: crossfade from how the card was last drawn.
      details.set_visible(true);
      container.crossfade_content(card);
  }
  ```

More, including the full layout interface and how to write your own layout:
[animated-container.md](animated-container.md).

### Springs and timed curves

The container runs on springs by default: damping ratio 0.75, stiffness 300, mass 1.
Drags use a separate reorder spring. You can set other springs, or a timed curve with a
duration and an easing:

```rust
use gtk_smth::motion::{DurationToken, Preset};
use gtk_smth::timed::{Easing, TimedParams};
use gtk_smth::{AnimatedContainer, ListAnimator};

pub fn timing(container: &AnimatedContainer, animator: &ListAnimator) {
    container.set_spring(Preset::StandardSpatialDefault.params()); // Material 3's spring
    // Or a timed curve instead of the spring (`None` goes back to the spring):
    let emphasized = TimedParams::new(DurationToken::Long2.seconds(), Easing::EMPHASIZED);
    container.set_timed(Some(emphasized));
    animator.set_timed(Some(emphasized));
}
```

Drag to reorder keeps the reorder spring even when a timed curve is set, so the children
still follow the pointer. A layout can bring its own timing: `TabStripLayout` uses
libadwaita's. Setting a spring or a timed curve on the container overrides the layout's
timing.

For a canvas you draw yourself, `SpringAnimation` and `TimedAnimation` run one value on a
widget's frame clock. The value can be a number, a point, a size, a rect, a colour or a
`ChildTransform`. Calling `animate_to` again mid-flight retargets the animation and keeps
its speed:

```rust
use gtk::{glib, prelude::*};
use gtk_smth::motion::DurationToken;
use gtk_smth::spring::SpringAnimation;
use gtk_smth::timed::{Easing, TimedAnimation, TimedParams};

pub fn canvas(area: &gtk::DrawingArea) -> (SpringAnimation<f64>, TimedAnimation<f64>) {
    let zoom = SpringAnimation::new(area, 1.0_f64);
    zoom.set_precision(0.0005); // a zoom factor, not pixels: settle more finely
    zoom.connect_value_changed(glib::clone!(#[weak] area, move |_| area.queue_draw()));
    zoom.animate_to(2.0);

    let offset = TimedAnimation::new(area, 0.0_f64);
    offset.set_params(TimedParams::new(DurationToken::Medium2.seconds(), Easing::EMPHASIZED));
    offset.connect_value_changed(glib::clone!(#[weak] area, move |_| area.queue_draw()));
    offset.animate_to(240.0); // a new target mid-flight adds a curve on top: no jump

    // In the draw function, read `zoom.value()` and `offset.value()`.
    (zoom, offset)
}
```

To drive many values from one tick callback, step `SpringValue`s (or `TimedValue`s) by
hand on an `AnimationClock`:

```rust
use std::cell::RefCell;
use std::rc::Rc;

use gtk::{glib, prelude::*};
use gtk_smth::motion::{AnimationClock, Preset};
use gtk_smth::spring::SpringValue;

pub struct Dots {
    clock: AnimationClock,
    xs: Vec<SpringValue<f64>>,
    ticking: bool,
}

pub fn move_dots(area: &gtk::DrawingArea, dots: &Rc<RefCell<Dots>>, targets: &[f64]) {
    let mut d = dots.borrow_mut();
    d.clock.started(); // a slow first frame won't make the dots skip their start
    let now = d.clock.now();
    for (x, &target) in d.xs.iter_mut().zip(targets) {
        x.set_params(Preset::ExpressiveSpatialDefault.params());
        x.animate_to(now, target);
    }
    if !d.ticking {
        d.ticking = true;
        let dots = dots.clone();
        area.add_tick_callback(move |area, frame_clock| {
            let mut d = dots.borrow_mut();
            let now = d.clock.tick(frame_clock);
            area.queue_draw(); // the draw function reads `x.value(d.clock.now())`
            if d.xs.iter().all(|x| x.is_settled(now)) {
                d.clock.stopped();
                d.ticking = false;
                glib::ControlFlow::Break
            } else {
                glib::ControlFlow::Continue
            }
        });
    }
}
```

Gotchas:

- `SpringAnimation` and `TimedAnimation` are cheap handles: the animation stops when the
  last handle is dropped. Keep one in your widget or model.
- Callbacks must not hold the widget or the animation strongly if that keeps it alive
  forever. Use `glib::clone!` with `#[weak]`.
- They jump to the target when the motion level isn't full, and also while the widget
  isn't mapped. Both callbacks still run. The next section has the details.
- The default precision suits pixels. For values that live on a small scale (a zoom
  factor, an opacity), lower it with `set_precision`.

### Motion, reduced motion and the frame pacing

Everything in the library follows two GTK settings through `motion::level`:

| Level | GTK setting | Container and `ListAnimator` | `SpringAnimation` / `TimedAnimation` |
|---|---|---|---|
| `Full` | default | move | run |
| `Reduced` | `gtk-interface-reduced-motion` = `reduce` (GTK ≥ 4.20) | crossfade in place. A re-layout caused only by a resize (a grid getting another column count) changes at once | jump, unless the kind is `MotionKind::Effect` (a fade or a colour), which still runs |
| `Off` | `gtk-enable-animations` = false | change at once | jump |

The app doesn't need to do anything for the library's own widgets. For your own drawing,
read the level and listen for changes. `connect_level_changed` returns a
`LevelChangedHandler`. It stays connected until you call `disconnect()`, and dropping the
handle does **not** disconnect it. The settings object belongs to the display and lives
longer than any window, so disconnect when the page or window goes away:

```rust
use gtk::prelude::*;
use gtk_smth::motion::{self, MotionKind, MotionLevel};
use gtk_smth::spring::SpringAnimation;

pub fn follow_motion(window: &gtk::Window, area: &gtk::DrawingArea, fade: &SpringAnimation<f64>, progress: &SpringAnimation<f64>) {
    fade.set_kind(MotionKind::Effect); // a fade: still runs at reduced motion
    progress.set_follow_motion(false); // a progress value, not motion: always runs

    let slide = motion::level(area) == MotionLevel::Full;
    println!("slide pages in: {slide}");
    let handler = motion::connect_level_changed(area, |level| println!("motion level now {level:?}"));
    let handler = std::cell::Cell::new(Some(handler));
    window.connect_destroy(move |_| {
        if let Some(handler) = handler.take() {
            handler.disconnect();
        }
    });
}
```

In relm4, keep the handler in the model and disconnect it in `shutdown`:

```rust
use gtk::prelude::*;
use gtk_smth::motion::{self, LevelChangedHandler, MotionLevel};
use relm4::prelude::*;

pub struct Page {
    level: MotionLevel,
    motion: Option<LevelChangedHandler>,
}

#[derive(Debug)]
pub enum PageMsg {
    Level(MotionLevel),
}

#[relm4::component(pub)]
impl SimpleComponent for Page {
    type Init = ();
    type Input = PageMsg;
    type Output = ();

    view! {
        gtk::Label {
            #[watch]
            set_label: &format!("{:?}", model.level),
        }
    }

    fn init(_: (), root: Self::Root, sender: ComponentSender<Self>) -> ComponentParts<Self> {
        let input = sender.input_sender().clone();
        let handler = motion::connect_level_changed(&root, move |level| {
            let _ = input.send(PageMsg::Level(level));
        });
        let model = Page { level: motion::level(&root), motion: Some(handler) };
        let widgets = view_output!();
        ComponentParts { model, widgets }
    }

    fn update(&mut self, PageMsg::Level(level): PageMsg, _: ComponentSender<Self>) {
        self.level = level;
    }

    fn shutdown(&mut self, _: &mut Self::Widgets, _: relm4::Sender<()>) {
        if let Some(handler) = self.motion.take() {
            handler.disconnect();
        }
    }
}
```

**Frame pacing.** The first frame that shows a change is often slow: the app builds
widgets, decodes a picture or lays out a long text. With plain frame time, the next frame
would jump ahead by that much and the animation would skip its start. Every animation in
the library therefore starts its time with the first frame that shows the change. That
is `motion::AnimationClock`. Use it as in the `Dots` example above when you step values
yourself: `started()` when something starts or retargets, `tick(frame_clock)` in the tick
callback, `stopped()` when the callback ends.

To try reduced motion without changing your desktop, set the property on the app's own
`gtk::Settings` object in a test build. That affects only your process:
`gtk::Settings::default().unwrap().set_gtk_enable_animations(false)` for "off".

### Moving children between containers

A child that moves from one `AnimatedContainer` to another flies from where it was,
drawn above both containers. Its speed carries over if it is sent on again mid-flight.
For this to work, put a `TransitionLayer` around the window's content, so scrolled
windows and pages on the way don't clip the flight:

```rust
use gtk::prelude::*;
use gtk_smth::{AnimatedContainer, ChildLayout, Departure, TransitionLayer};

pub fn wrap(window: &gtk::Window, content: &gtk::Widget) -> TransitionLayer {
    let layer = TransitionLayer::new();
    layer.set_child(Some(content)); // the columns, in their scrolled windows
    window.set_child(Some(&layer));
    layer
}

pub fn moves(todo: &AnimatedContainer, done: &AnimatedContainer, card: &gtk::Widget, sidebar: &gtk::Box, widget: &gtk::Widget) {
    // Between two AnimatedContainers: just move it.
    todo.move_child_to(card, done, 0); // or todo.remove(card) and done.append(card, ...)

    // From a plain container: remember where it was before removing it.
    Departure::remember(widget);
    sidebar.remove(widget);
    done.append(widget, ChildLayout::default()); // flies from the sidebar
}
```

- **Bound models.** Remove the item object from one bound model and insert the *same*
  object into the other in the same main loop turn. It flies.
- **relm4 factories** make a new widget in the new place. Capture the old widget's
  departure first, and let the receiving container start the new widget there:

  ```rust
  use gtk_smth::{AnimatedContainer, ChildLayout, Departure};
  use relm4::factory::{DynamicIndex, FactoryComponent, FactoryVecDeque, Position};

  pub fn move_between<C>(from: &mut FactoryVecDeque<C>, to: &mut FactoryVecDeque<C>, to_widget: &AnimatedContainer, index: usize, old: &gtk::Widget, init: C::Init)
  where
      C: FactoryComponent<ParentWidget = AnimatedContainer, Index = DynamicIndex> + Position<ChildLayout, DynamicIndex>,
  {
      let Some(departure) = Departure::capture(old) else { return };
      from.guard().remove(index);
      to_widget.arrive_with(departure, || {
          to.guard().push_front(init); // the factory's new widget takes the departure
      });
  }
  ```

Gotchas:

- The removal and the insertion must happen in the same main loop turn.
- The `TransitionLayer` must be an ancestor of both containers. One per window, around
  its content, is usual. Without it the child still arrives, but scrolled windows clip
  it on the way.
- The receiving container can turn flying off with `set_accept_arrivals(false)`: what
  comes in grows in like a new child. To opt out a single move, call
  `Departure::forget(&widget)` between the removal and the insertion.
- Reduced motion crossfades. With animations off the child jumps. Into another window,
  or into a container that is shown only later, the child fades in.

#### Into and out of a list view

A `GtkListView` or `GtkGridView` run by a `ListAnimator` takes part too. Move the same
item object from its model to a bound `AnimatedContainer`'s model, to another animated
list, or back, in one main loop turn: it flies from its row, or to it. Remove it first,
then insert it.

```rust
use gtk::{gio, prelude::*};
use gtk_smth::{AnimatedContainer, ChildLayout, Departure, ListAnimator};

pub fn list_moves(backlog: &ListAnimator, items: &gio::ListStore, cards: &gio::ListStore, column: &AnimatedContainer, card: &gtk::Widget) {
    // The same object out of one model, into the other: it flies, both ways.
    let item = items.item(3).unwrap();
    items.remove(3);
    cards.insert(0, &item); // `cards` is bound to `column`

    // A new widget for the item (a container the app fills, a relm4 factory): the list
    // gives the departure, the row widget being the list view's own.
    let item = items.item(0).unwrap();
    let departure = backlog.departure(&item);
    items.remove(0);
    let new = gtk::Label::new(Some("card"));
    match departure {
        Some(d) => column.insert_from(&new, 0, ChildLayout::default(), d),
        None => column.insert(&new, 0, ChildLayout::default()),
    };

    // Into the list from a widget of the app's own: a departure for the item it gets.
    let item = gtk::StringObject::new("from a card");
    if let Some(d) = Departure::capture(card) {
        backlog.arrive_with(d, || items.insert(0, &item)); // or d.expect(&item) and insert
    }
}
```

- relm4's `TypedListView` and `TypedGridView` wrap each value in a new object, so a move
  between two of them, or to a factory, hands the departure over explicitly: take
  `animator.departure(&animator.animator_model().unwrap().item(n).unwrap())`, remove the
  row, then `arrive_with` on the receiving animator or container.
- When the new row isn't laid out (far down the list) or scrolls away mid-flight, the
  item flies over the list's edge to where its row is. Without a `TransitionLayer` the
  flight is drawn on top of the list and cut off by what clips the animator.
- `set_accept_arrivals(false)` on the animator, or `Departure::forget(&item)` for one move,
  turns flying in off (the row grows in).
- A card that is wide in a column and narrow in the list (or the other way round): by
  default the row flies at its own size, cut to the box shrinking from the card's
  (`SizeMode::Clip`). The animator has the container's choices for it, the default for
  all its rows:

  ```rust
  use gtk_smth::{ContentFade, ListAnimator, ScaleFit, SizeMode};

  pub fn size_rows_flying_in(backlog: &ListAnimator) {
      // Laid out once at the row's size and scaled from the card's width...
      backlog.set_size_mode(SizeMode::Scale);
      backlog.set_scale_fit(ScaleFit::FillWidth);
      // ...from one texture of the row, new content shown when it lands.
      backlog.set_move_as_picture(true);
      // The card's look fades into the row's on the way.
      backlog.set_content_fade(ContentFade::Cross);
      // Or: laid out at the box's size in every frame, text re-wrapping.
      backlog.set_size_mode(SizeMode::ReflowAll);
  }
  ```

  The same as properties in a `.ui` file (`size-mode`, `scale-fit`, `scale-xalign`,
  `scale-yalign`, `move-as-picture`, `content-fade`). Out of the list, the receiving
  container's own size mode applies, and its `content-fade` fades the row's look into
  the card.

  One item can fly its own way, as a container's item can (`ArrivalOptions`: each
  option it sets overrides the animator's). Ask for it per item, however the item
  comes in (a container, another list, a drop):

  ```rust
  use gtk::prelude::*;
  use gtk_smth::{ArrivalOptions, ContentFade, ListAnimator, SizeMode};

  pub fn photos_scale_in(backlog: &ListAnimator) {
      backlog.set_arrival_options_func(|_, item| {
          match item.downcast_ref::<gtk::StringObject>() {
              Some(s) if s.string().starts_with("photo:") => ArrivalOptions::new()
                  .with_size_mode(SizeMode::Scale)
                  .with_move_as_picture(true),
              _ => ArrivalOptions::new(), // the animator's options
          }
      });
  }
  ```

  Or for one move, on its departure, before `arrive_with` or `expect`:

  ```rust
  let options = ArrivalOptions::new().with_content_fade(ContentFade::Cross);
  backlog.arrive_with(departure.with_arrival_options(options), || items.insert(0, &item));
  ```

  The function's options come first, then the departure's, then the animator's. An item
  keeps its options until it lands; sent on mid-flight (or mid-crossfade) into this or
  another list, it takes them along.

### Drag out, drop in and DragReturn

Any layout can hand a dragged child over to drag and drop:

- **Drag out.** Turn on the container's `can-drag-out`. A drag well past the container
  then ends in its `drag-out` signal. There the app starts a `gdk::Drag` and takes the
  child away.
- **Drop in.** On the receiving container's `GtkDropTarget`, call `begin_drop`. It makes
  room where the child would land. Then call `drop_motion`, and finally `finish_drop` or
  `cancel_drop`. With a bound model or a relm4 factory, use `finish_drop_with` and insert
  the item yourself.
- **Drag back.** On a cancelled drag, `DragReturn` flies the child back into its place
  from where the pointer let go.

Give the drag **a content type of your own**. A boxed type has no serializer, so other
apps never see an offer they could accept. A drop in your own process, in any of its
windows, gets the value directly. If you use a plain string instead, any text editor can
"take" the card and it is gone.

The example uses unbound containers, and the card widget itself is the child that makes
room for the drop:

```rust
use std::cell::RefCell;

use gtk::{gdk, glib, graphene, prelude::*};
use gtk_smth::{AnimatedContainer, ChildLayout, DragReturn};

/// What the drag carries: a type only this app knows.
#[derive(Clone, Debug, glib::Boxed)]
#[boxed_type(name = "MyAppCardDrag")]
pub struct CardDrag(pub gtk::Widget);

struct Dragging {
    card: gtk::Widget,
    hotspot: (f64, f64),
    from: AnimatedContainer,
    index: i32,
    back: DragReturn,
}

thread_local! {
    static DRAGGING: RefCell<Option<Dragging>> = const { RefCell::new(None) };
}

/// Back into its old place. With `fly`, it flies there from where the pointer let go.
fn put_back(fly: bool) {
    let Some(d) = DRAGGING.take() else { return }; // dropped somewhere: nothing to do
    match d.back.departure().filter(|_| fly) {
        Some(departure) => d.from.insert_from(&d.card, d.index, ChildLayout::default(), departure),
        None => d.from.insert(&d.card, d.index, ChildLayout::default()),
    };
}

pub fn drag_out(column: &AnimatedContainer) {
    column.set_reorderable(true);
    column.set_can_drag_out(true);
    column.connect_drag_out(|column, item, x, y| {
        let Some(card) = item.child() else { return };
        let Some(window) = column.root().and_downcast::<gtk::Window>() else { return };
        let index = Iterator::position(&mut column.layout_children().iter(), |w| w == &card).unwrap_or(0) as i32;
        let rect = column.drawn_placement(&card).map(|p| p.rect).unwrap_or_default();
        let hotspot = column.drag_out_hotspot().unwrap_or((x - rect.x, y - rect.y));
        let device = column.drag_out_device().or_else(|| column.display().default_seat().and_then(|s| s.pointer()));
        let image = gtk::WidgetPaintable::new(Some(&card)).current_image(); // before it goes
        let back = DragReturn::new(column, x, y, hotspot, (rect.w, rect.h));
        column.remove(&card); // its place closes; the drag icon carries it on
        DRAGGING.set(Some(Dragging { card: card.clone(), hotspot, from: column.clone(), index, back: back.clone() }));

        let at = column.compute_point(&window, &graphene::Point::new(x as f32, y as f32));
        let (Some(surface), Some(device), Some(at)) = (window.surface(), device, at) else { return put_back(false) };
        let (sx, sy) = window.surface_transform();
        let content = gdk::ContentProvider::for_value(&CardDrag(card).to_value());
        let action = gdk::DragAction::MOVE;
        let Some(drag) = gdk::Drag::begin(&surface, &device, &content, action, at.x() as f64 + sx, at.y() as f64 + sy) else {
            return put_back(false);
        };
        gtk::DragIcon::for_drag(&drag).set_child(Some(&gtk::Picture::for_paintable(&image)));
        drag.set_hotspot(hotspot.0 as i32, hotspot.1 as i32);
        back.track(&drag); // before the app's own `cancel` handler
        drag.connect_cancel(|_, _| put_back(true));
        // Clear the state here, not on `drop-performed`: GTK emits that before a drop
        // target in this app gets its `drop`.
        drag.connect_dnd_finished(|_| put_back(false));
    });
}

pub fn drop_in(column: &AnimatedContainer, scrolled: &gtk::ScrolledWindow) {
    let target = gtk::DropTarget::new(CardDrag::static_type(), gdk::DragAction::MOVE);
    // The target sits on the scrolled window: map its points into the container.
    let to_column = glib::clone!(#[weak] column, #[weak] scrolled, #[upgrade_or] (0.0, 0.0), move |x: f64, y: f64| {
        scrolled.compute_point(&column, &graphene::Point::new(x as f32, y as f32)).map_or((x, y), |p| (p.x() as f64, p.y() as f64))
    });
    let to = to_column.clone();
    target.connect_enter(glib::clone!(#[weak] column, #[upgrade_or] gdk::DragAction::empty(), move |_, x, y| {
        let Some((card, hotspot)) = DRAGGING.with_borrow(|d| d.as_ref().map(|d| (d.card.clone(), d.hotspot))) else {
            return gdk::DragAction::empty();
        };
        let (x, y) = to(x, y);
        match column.begin_drop(&card, x, y, hotspot) {
            Some(_) => gdk::DragAction::MOVE,
            None => gdk::DragAction::empty(),
        }
    }));
    target.connect_motion(glib::clone!(#[weak] column, #[upgrade_or] gdk::DragAction::empty(), move |_, x, y| {
        let (x, y) = to_column(x, y);
        column.drop_motion(x, y);
        gdk::DragAction::MOVE
    }));
    target.connect_leave(glib::clone!(#[weak] column, move |_| column.cancel_drop()));
    target.connect_drop(glib::clone!(#[weak] column, #[upgrade_or] false, move |_, value, _, _| {
        if value.get::<CardDrag>().is_err() || DRAGGING.take().is_none() {
            column.cancel_drop();
            return false;
        }
        column.finish_drop().is_some() // the card settles from where it was let go
    }));
    scrolled.add_controller(target);
}
```

Gotchas:

- Call `DragReturn::track` before connecting your own `cancel` handler.
- `drag_out_hotspot()` and `drag_out_device()` only answer inside the `drag-out`
  handler. Use the device they give: on Wayland a drag has to start from the press or
  touch that holds it.
- `finish_drop` on a bound container is refused with a critical. Use
  `finish_drop_with(|position| store.insert(position, &item))`.
- A tab dragged onto the desktop to become a window of its own: see
  `DragReturn::with_drop_on_nothing` and the Wayland and X11 details in
  [drag-and-drop.md](drag-and-drop.md). On GNOME Wayland a desktop drawn by an
  extension's window (Ubuntu's Desktop Icons NG) counts as another app's window: the
  tab flies back there, as `GtkNotebook`'s does.

The `board` demo does all of this with bound models too, across windows, and with every
way a drag can end.

A stock `GtkListView` or `GtkGridView` run by a [`ListAnimator`](#listanimator) takes
drops the same way: `begin_drop` with a stand-in **item** (a list view shows only its
model's items) that its factory can bind, `drop_motion`, `cancel_drop`, and
`finish_drop_with`. The stand-in goes into the animator's pass-through model only; its
row is laid out by the list view and kept empty, and the rows around glide apart:

```rust
use gtk::{gdk, gio, glib, prelude::*};
use gtk_smth::ListAnimator;

/// What the drag carries: a type only this app knows.
#[derive(Clone, Debug, glib::Boxed)]
#[boxed_type(name = "MyAppItemDrag")]
pub struct ItemDrag(pub glib::Object);

/// Drops on the list view `animator` runs, over `store` (of `gtk::StringObject`s): its
/// rows part where the item would land, and the item flies into the gap. `hotspot` is
/// where the pointer holds the dragged row (from the drag source).
pub fn list_drops(animator: &ListAnimator, store: &gio::ListStore, hotspot: (f64, f64)) {
    let target = gtk::DropTarget::new(ItemDrag::static_type(), gdk::DragAction::MOVE);
    let a = animator.clone();
    target.connect_enter(move |_, x, y| {
        // A stand-in the list's factory can bind; its row is kept empty while it holds
        // the gap. (With a drag icon that isn't the row, a card, say: set_drop_icon.)
        let stand_in = gtk::StringObject::new("");
        if a.begin_drop(&stand_in, x, y, hotspot) { gdk::DragAction::MOVE } else { gdk::DragAction::empty() }
    });
    let a = animator.clone();
    target.connect_motion(move |_, x, y| {
        a.drop_motion(x, y);
        gdk::DragAction::MOVE
    });
    let a = animator.clone();
    target.connect_leave(move |_| a.cancel_drop());
    let (a, store) = (animator.clone(), store.clone());
    target.connect_drop(move |_, value, _, _| {
        let Ok(ItemDrag(item)) = value.get::<ItemDrag>() else { return false };
        // Into the store where the gap is: it flies from where it was let go.
        a.finish_drop_with(|position| store.insert(position, &item)).is_some()
    });
    // On the animator: x and y are in its coordinates, as begin_drop takes them.
    animator.add_controller(target);
}
```

- The stand-in must be a new object: one already in the model is refused (`begin_drop`
  returns false, with a critical).
- With a drag icon that isn't the list's row (the `board` demo drags cards onto its
  backlog list), call `set_drop_icon(&picture, width, height)` after `begin_drop`.
- Over a sorted model the gap opens where the sorter puts the item; it doesn't follow
  the pointer. A filter that refuses the stand-in means no gap.
- Several items: `begin_drop_many(&items, lead, x, y, hotspot)` and
  `finish_drop_many_with`.
- A factory that can't bind a stand-in (relm4's typed views, a `bind` with side
  effects): `set_stand_in_factory(Some(&factory))` gives the gap's row a factory of the
  animator's own, and the stand-in can be any object the list's sorters and filters can
  judge. `set_stand_in_header_factory` does the same for a section's header.

### ListAnimator

For long lists, keep a stock `GtkListView` or `GtkGridView`. GTK keeps creating widgets
only for the visible rows, scrolling, selecting and reporting the list to screen
readers. `ListAnimator` sits around the scrolled window and makes model changes glide:
rows move to their new places, new rows fade in, removed rows fade out.

```rust
use gtk::{gio, prelude::*};
use gtk_smth::ListAnimator;

pub fn long_list(model: &gio::ListStore) -> ListAnimator {
    let factory = gtk::SignalListItemFactory::new(); // must be a signal factory
    factory.connect_setup(|_, item| {
        let item = item.downcast_ref::<gtk::ListItem>().unwrap();
        item.set_child(Some(&gtk::Label::new(None)));
    });
    factory.connect_bind(|_, item| {
        let item = item.downcast_ref::<gtk::ListItem>().unwrap();
        let text = item.item().and_downcast::<gtk::StringObject>().unwrap().string();
        item.child().and_downcast::<gtk::Label>().unwrap().set_label(&text);
    });
    let selection = gtk::SingleSelection::new(Some(model.clone()));
    let list = gtk::ListView::new(Some(selection), Some(factory));
    let scrolled = gtk::ScrolledWindow::builder().child(&list).vexpand(true).build();

    let animator = ListAnimator::new();
    animator.set_child(Some(&scrolled));
    animator.set_list(Some(&list)); // wraps the list's model in a pass-through ListAnimatorModel
    animator // put it where the scrolled window would go
}
```

With relm4, pass a `TypedListView`'s or `TypedGridView`'s `view`. relm4's own inserts,
removals and filters animate:

```rust
use gtk::prelude::*;
use gtk_smth::ListAnimator;
use relm4::typed_view::list::{RelmListItem, TypedListView};

pub struct Row(pub String);

impl RelmListItem for Row {
    type Root = gtk::Label;
    type Widgets = gtk::Label;

    fn setup(_: &gtk::ListItem) -> (gtk::Label, gtk::Label) {
        let label = gtk::Label::new(None);
        (label.clone(), label)
    }

    fn bind(&mut self, label: &mut gtk::Label, _: &mut gtk::Label) {
        label.set_label(&self.0);
    }
}

pub fn typed_list() -> (TypedListView<Row, gtk::SingleSelection>, ListAnimator) {
    let mut rows: TypedListView<Row, gtk::SingleSelection> = TypedListView::new();
    rows.extend_from_iter((0..5000).map(|n| Row(format!("Row {n}"))));
    let scrolled = gtk::ScrolledWindow::builder().child(&rows.view).build();
    let animator = ListAnimator::new();
    animator.set_child(Some(&scrolled));
    animator.set_list(Some(&rows.view));
    (rows, animator) // keep `rows` in the model; `rows.remove(2)` now animates
}
```

Gotchas:

- The factories must be `GtkSignalListItemFactory`s. Their `bind` and `unbind` signals
  tell the animator which row shows which item.
- `set_list` wraps the list view's model in a `ListAnimatorModel` (`animator_model()`),
  and a model set later is wrapped too. Code that reads `list.model()` afterwards gets
  the wrapper; `set_list(None)` gives the list view its model back.
- `set_spring`, `set_timed`, `time-scale`, `is_animating()` and `finish()` work as on the
  container. Reduced motion only fades; with animations off nothing animates.
- What it can't do compared with `AnimatedContainer` is in the "Findings from animating
  a stock list view" section of `findings.md` at the repository root.

### Tab strip

`TabStripLayout` turns an `AnimatedContainer` into a row of tabs like libadwaita's tab
bar. It has pinned tabs, groups (`TabGroup`), closing with the pointer held over the
strip, edge fades, needs-attention marks, libadwaita's timing and keyboard shortcuts, and
tab roles for screen readers. Tabs are any widgets. Showing the page of the selected tab
is up to the app:

```rust
use gtk::{gdk, glib, prelude::*};
use gtk_smth::{AnimatedContainer, AnimatedLayoutManager, ChildLayout, TabGroup, TabStripLayout, TabStripShortcuts};

pub fn tab_strip(pages: &gtk::Stack) -> (AnimatedContainer, TabStripLayout, gtk::ScrolledWindow) {
    let tabs = TabStripLayout::new();
    let strip = AnimatedContainer::new();
    strip.set_layout(tabs.upcast_ref::<AnimatedLayoutManager>());
    strip.set_selection_mode(gtk::SelectionMode::Browse);
    strip.set_reorderable(true);
    strip.set_can_drag_out(true); // tear-off: handle `drag-out` as in the drag section
    let scrolled = gtk::ScrolledWindow::builder()
        .child(&strip)
        .hscrollbar_policy(gtk::PolicyType::External) // scrolls sideways, no scrollbar
        .vscrollbar_policy(gtk::PolicyType::Never)
        .build();

    let home = gtk::Label::new(Some("Home"));
    strip.append(&home, ChildLayout::default());
    tabs.set_tab_pinned(&home, true); // narrow, at the start, stays while the rest scrolls

    let group = TabGroup::new("Work", &gdk::RGBA::new(0.2, 0.5, 0.9, 1.0));
    let header = gtk::Button::with_label("Work");
    header.connect_clicked(glib::clone!(#[weak] group, move |_| group.set_collapsed(!group.collapsed())));
    strip.append(&header, ChildLayout::default());
    tabs.set_group_header(&header, Some(&group));
    for title in ["Mail", "Calendar"] {
        let tab = gtk::Label::new(Some(title));
        strip.append(&tab, ChildLayout::default());
        tabs.set_tab_group(&tab, Some(&group));
    }

    // Middle click and the like ask to close; the app decides.
    tabs.connect_close_request(glib::clone!(#[weak] strip, move |_, item| {
        if let Some(tab) = item.child() {
            strip.remove(&tab);
        }
    }));
    strip.connect_selected_children_changed(glib::clone!(#[weak] pages, move |strip| {
        let title = strip.selected_children().first().and_then(|i| i.child()).and_downcast::<gtk::Label>().map(|l| l.label());
        if let Some(title) = title {
            pages.set_visible_child_name(&title);
        }
    }));
    // An editor wants Ctrl+Home/End for its text: let those keys through.
    tabs.remove_shortcuts(TabStripShortcuts::CONTROL_HOME | TabStripShortcuts::CONTROL_END);
    (strip, tabs, scrolled)
}
```

Gotchas:

- Use `browse` selection mode (the selection is the open tab), or `multiple` for a
  browser's multiple selection; then the open tab is `active-tab`.
- Put the container in a scrolled window that scrolls sideways. When the tabs don't fit
  at `min-tab-width`, the strip gets wider than the view.
- The shortcuts are window-wide and are caught before the focused widget sees them, as
  in `AdwTabView`. Ctrl+Home/End in a text entry is included. Turn single ones off with
  `remove_shortcuts`, or set `enabled-shortcuts`. `set_shortcuts(false)` turns them all
  off.
- `can-drag-out` is a property of the container, not of the layout (it moved in 0.2).
  A pinned tab is never dragged out alone (a selection with other tabs takes it along).
- A tab dropped in from another strip: `TabStripLayout::begin_drop`, `finish_drop`, or
  `finish_drop_with` for a bound model or a relm4 factory; several (joined or selected
  tabs): the `_many` variants.
- To size the attention mark like `AdwTab`, name each tab's middle with
  `set_tab_content`.
- Groups follow Chrome's strip when tabs are dragged. A tab dropped between two tabs of a
  group joins it, and one dragged past the group's edge leaves it (at the edge it takes
  leaning in by a quarter of a tab). A pinned tab never joins a group. A collapsed group
  is passed whole. `tab-group-changed` says which tab changed group. Dragging a header
  drags the whole group: the group collapses while dragged and opens again where it is
  dropped. A drag out from a header lists the header and its tabs in
  `drag_out_children`; an app that doesn't move whole groups between windows can ignore
  that `drag-out` (the group stays where the drag left it, open).
- A drag changes the strip again only once the pointer moved 16 px since the last
  change (less for narrow tabs), as in Chrome. A dragged selection with pinned and other
  tabs shows a gap among the pinned tabs and one among the others while it is held.
- Keyboard moves follow Chrome as well. Ctrl+Shift+Page Up/Down move only the active tab
  (Shift+arrows in the strip: the focused one), even with several selected. At a group's
  edge the first press joins or leaves the group where the tab is, and the next press
  moves it on. Shift+arrows on a header move the whole group.
- The strip doesn't tell screen readers which group a tab is in; the tab's name and
  description are the app's. Chrome's tab names end in "Part of group Work". To do the
  same, set it in `tab-group-changed` (as in the example below).

#### Joined tabs and multiple selection

A `TabLink` joins tabs into one unit, drawn as one (1px apart, a shared tint and
underline) and moved as one: a drag, a keyboard move, pinning, a group and a drag out all
take the whole unit. Each tab keeps its own close button, selection and accessible name.
With `multiple` selection the strip follows a browser: a click selects only that tab,
Ctrl+click adds or takes one out, Shift+click selects a range from the anchor. The page
to show is the `active-tab`'s, and a drag of a selected tab takes all selected tabs, as
Chrome's strip does: pinned or not, from any group (a group whose tabs are all selected
goes whole, with its header). Dropped, the pinned ones go back to the end of the pinned
tabs and the others land where they were dropped, joining the group they were dropped
into or leaving theirs; `tab-group-changed` says which tabs changed group:

```rust
use gtk::{glib, prelude::*};
use gtk_smth::{AnimatedContainer, AnimatedContainerItem, TabStripLayout};

pub fn joined_and_selected(strip: &AnimatedContainer, tabs: &TabStripLayout, pages: &gtk::Stack) {
    strip.set_selection_mode(gtk::SelectionMode::Multiple);
    // The page is the active tab's, not the first selected one's.
    tabs.connect_active_tab_notify(glib::clone!(#[weak] pages, move |tabs| {
        let title = tabs.active_tab().and_then(|i| i.child()).and_downcast::<gtk::Label>().map(|l| l.label());
        if let Some(title) = title {
            pages.set_visible_child_name(&title);
        }
    }));
    // "Join selected tabs": the strip has no limit, the app keeps its own.
    let selected = tabs.selected_tabs();
    if (2..=4).contains(&selected.len()) {
        tabs.link_tabs(&selected);
    }
    // What screen readers hear besides a tab's name: joined, and its group (Chrome's
    // tab names end in "Part of group Work"). A unit left with one tab (the others
    // closed) comes apart by itself; a drag or the keyboard moves tabs into groups.
    fn describe(tabs: &TabStripLayout, item: &AnimatedContainerItem) {
        let mut parts = Vec::new();
        if tabs.tab_link(item).is_some() {
            parts.push("Joined".to_string());
        }
        if let Some(group) = tabs.tab_group(item) {
            parts.push(format!("Part of group {}", group.title()));
        }
        item.update_property(&[gtk::accessible::Property::Description(&parts.join(", "))]);
    }
    tabs.connect_tab_link_changed(describe);
    tabs.connect_tab_group_changed(describe);
}
```

The strip has no menu of its own for joined tabs (a browser has one on its tabs): the
app adds it, with its own wording and other items. Here a right click, a long press on a
touchscreen, or Shift+F10 / the Menu key on the focused tab opens a menu whose "Unjoin
Tabs" takes the tab's unit apart:

```rust
use std::cell::RefCell;
use std::rc::Rc;

use gtk::{gdk, gio, glib, prelude::*};
use gtk_smth::{AnimatedContainer, AnimatedContainerItem, TabStripLayout};

/// A menu on the tabs with "Unjoin Tabs" for joined ones: a right click, a long press
/// on a touchscreen, or Shift+F10 / the Menu key on the focused tab.
pub fn tab_menu(strip: &AnimatedContainer, tabs: &TabStripLayout) {
    let menu = gio::Menu::new();
    menu.append(Some("Unjoin Tabs"), Some("tab.unjoin"));
    let popover = gtk::PopoverMenu::from_model(Some(&menu));
    popover.set_parent(strip);
    popover.set_has_arrow(false);
    // (The strip doesn't take away children it didn't add.)
    strip.connect_destroy(glib::clone!(#[weak] popover, move |_| popover.unparent()));
    // The tab the menu is open for.
    let target: Rc<RefCell<Option<AnimatedContainerItem>>> = Rc::default();

    let unjoin = gio::SimpleAction::new("unjoin", None);
    unjoin.connect_activate(glib::clone!(#[weak] tabs, #[strong] target, move |_, _| {
        if let Some(link) = target.borrow().as_ref().and_then(|item| tabs.tab_link(item)) {
            tabs.unlink_tabs(&link);
        }
    }));
    let actions = gio::SimpleActionGroup::new();
    actions.add_action(&unjoin);
    strip.insert_action_group("tab", Some(&actions));

    // Open it for a tab, at a point (container coordinates) or under the whole tab.
    let open = Rc::new(glib::clone!(#[weak] strip, #[weak] tabs, #[weak] popover, #[upgrade_or] false, move |item: AnimatedContainerItem, at: Option<(f64, f64)>| {
        if tabs.group_header_of(&item).is_some() {
            return false;
        }
        unjoin.set_enabled(tabs.tab_link(&item).is_some());
        let rect = match (at, strip.position_of(&item)) {
            (Some((x, y)), _) => gdk::Rectangle::new(x as i32, y as i32, 1, 1),
            (None, Some((x, y))) => gdk::Rectangle::new(x as i32, y as i32, item.width(), item.height()),
            (None, None) => return false,
        };
        target.replace(Some(item));
        popover.set_pointing_to(Some(&rect));
        popover.popup();
        true
    }));
    let click = gtk::GestureClick::builder().button(gdk::BUTTON_SECONDARY).build();
    click.connect_pressed(glib::clone!(#[weak] strip, #[strong] open, move |g, _, x, y| {
        if let Some(item) = strip.child_at_pos(x, y)
            && open(item, Some((x, y)))
        {
            g.set_state(gtk::EventSequenceState::Claimed);
        }
    }));
    strip.add_controller(click);
    let press = gtk::GestureLongPress::builder().touch_only(true).build();
    press.connect_pressed(glib::clone!(#[weak] strip, #[strong] open, move |g, x, y| {
        if let Some(item) = strip.child_at_pos(x, y)
            && open(item, Some((x, y)))
        {
            g.set_state(gtk::EventSequenceState::Claimed);
        }
    }));
    strip.add_controller(press);
    let keys = gtk::ShortcutController::new();
    keys.add_shortcut(gtk::Shortcut::new(
        gtk::ShortcutTrigger::parse_string("<Shift>F10|Menu"),
        Some(gtk::CallbackAction::new(move |strip, _| {
            match strip.focus_child().and_downcast::<AnimatedContainerItem>() {
                Some(item) if open(item.clone(), None) => glib::Propagation::Stop,
                _ => glib::Propagation::Proceed,
            }
        })),
    ));
    strip.add_controller(keys);
}
```

In a `drag-out` handler, `AnimatedContainer::drag_out_children` lists every tab that left
(the dragged tab's unit, or all selected tabs), in order. The receiving strip makes room
for all of them with `TabStripLayout::begin_drop_many` and takes them with
`finish_drop_many`, or `finish_drop_many_with` (one `splice` into a bound model); join them
again there with `link_tabs`. A cancelled drag flies each tab back from its part of the
drag's picture with `DragReturn::departure_part` (at reduced motion each crossfades from
that part). Parts are measured from the run's left edge, in a right-to-left strip too.

The `tabs` demo is a full browser-like strip with tabs moving between windows. The
layout's module docs (`gtk_smth::TabStripLayout` in the API docs) list every behaviour.

### Shared elements

An element that appears on two screens (a photo, a title, a list row) can fly from its
place on one screen to its place on the other. Going back plays it in reverse. Wrap each
end in a `SharedElement` with the same key, and put both screens under one
`TransitionLayer`.

**With `AdwNavigationView`**, tell the layer which view to follow. Pushes, pops and the
swipe back then carry the elements in step with the page:

```rust
use gtk::prelude::*;
use gtk_smth::prelude::*;
use gtk_smth::{ScaleFit, SharedElement, SmthApplicationWindow, TransitionLayer};

pub fn navigation(app: &adw::Application, nav: &adw::NavigationView, detail: &adw::NavigationPage, thumbnail: &gtk::Picture, picture: &gtk::Picture) {
    let window = SmthApplicationWindow::new(app); // needed only for dialogs; see below
    let layer = TransitionLayer::new();
    layer.set_child(Some(nav)); // both pages are under the layer
    layer.set_navigation_view(Some(nav));
    window.set_content(Some(&layer));

    let tile = SharedElement::new("photo-42"); // in the grid, on the root page
    tile.set_child(Some(thumbnail.upcast_ref::<gtk::Widget>()));
    let hero = SharedElement::new("photo-42"); // on the detail page: the same key
    hero.set_child(Some(picture.upcast_ref::<gtk::Widget>()));
    hero.set_scale_fit(ScaleFit::Cover);

    nav.push(detail); // the photo flies with the page
}
```

**Anywhere else** (a `GtkStack`, a revealer, a panel), begin a transition, then change
what is shown. Beginning a transition remembers where the elements are. In the next frame
they fly to where they are now:

```rust
use gtk_smth::TransitionLayer;

pub fn open(layer: &TransitionLayer, stack: &gtk::Stack) {
    let transition = layer.begin_transition_for(["photo-42"]);
    stack.set_visible_child_name("detail");
    transition.connect_finished(|_, committed| println!("landed: {committed}"));
    // For a gesture of your own: transition.seek(progress), then
    // transition.finish(commit, velocity). `skip()` lands at once.
}
```

**Container transform.** When the two ends look nothing alike (a list row and the page it
opens, a button and the editor), use `SharedMode::Bounds` on both ends. One rounded box
grows from one end to the other, with the contents crossfading inside it, a scrim behind
and a shadow:

```rust
use gtk_smth::{ContainerTransform, FadeMode, SharedElement, SharedMode};

pub fn row_into_page(row_card: &gtk::Widget, page_content: &gtk::Widget) -> (SharedElement, SharedElement) {
    let row = SharedElement::new("message-42");
    row.set_child(Some(row_card));
    row.set_mode(SharedMode::Bounds);
    row.set_radius(12.0); // its corners, as its CSS draws them

    let page = SharedElement::new("message-42"); // around the whole page it opens into
    page.set_child(Some(page_content));
    page.set_mode(SharedMode::Bounds);
    page.set_container(ContainerTransform::default().with_fade(FadeMode::Through));
    (row, page)
}
```

**Lists.** List views give a row's widget to another item as soon as it scrolls away.
So key a row by its *item*, and let the key follow the binding:

```rust
use gtk::prelude::*;
use gtk_smth::{Resolve, SharedElement, TransitionLayer};

pub fn keyed_rows(factory: &gtk::SignalListItemFactory, layer: &TransitionLayer) {
    factory.connect_setup(|_, item| {
        let item = item.downcast_ref::<gtk::ListItem>().unwrap();
        let element = SharedElement::unkeyed();
        element.set_child(Some(gtk::Picture::new().upcast_ref::<gtk::Widget>()));
        element.bind_list_item(item); // key-item = the row's item, always
        item.set_child(Some(&element));
    });
    // On the detail page: hero.set_key_item(Some(&photo)) for the item it shows.

    // Optional: when the row has no widget (scrolled away), scroll the list to it.
    // By default the element flies over the list's edge towards the row.
    layer.connect_resolve(|_, _key| Resolve::Reveal);
}
```

With relm4, a factory component keys its root from its model. A `TypedListView` or
`TypedGridView` row calls `bind_list_item` in `RelmListItem::setup`:

```rust
use gtk::prelude::*;
use gtk_smth::{AnimatedContainer, ChildLayout, SharedElement, SharedMode};
use relm4::factory::{DynamicIndex, FactoryComponent, FactorySender, Position};
use relm4::prelude::*;

#[derive(Debug)]
pub struct Album {
    id: u32,
    title: String,
}

#[relm4::factory(pub)]
impl FactoryComponent for Album {
    type Init = (u32, String);
    type Input = ();
    type Output = ();
    type CommandOutput = ();
    type ParentWidget = AnimatedContainer;
    type Index = DynamicIndex;

    view! {
        #[root]
        SharedElement {
            #[watch]
            set_shared_key: Some(format!("album-{}", self.id)),
            set_mode: SharedMode::Bounds,
            set_radius: 12.0,
            gtk::Button { set_label: &self.title }, // nested: the element's child
        }
    }

    fn init_model((id, title): (u32, String), _: &DynamicIndex, _: FactorySender<Self>) -> Self {
        Album { id, title }
    }
}

impl Position<ChildLayout, DynamicIndex> for Album {
    fn position(&self, _: &DynamicIndex) -> ChildLayout {
        ChildLayout::default()
    }
}
```

**Dialogs.** libadwaita draws its dialogs above the window's content, so a layer around
the content would draw flights under them. An element in an `AdwDialog` with the key of
one on the page flies between them only if the window draws the flight. Use
`SmthApplicationWindow` or `SmthWindow` (libadwaita's windows with that hook, or GTK's
without libadwaita). You can also subclass them, for example as a composite template's
parent. In a window class of your own, call `TransitionLayer::snapshot_window(window,
snapshot)` after the parent's snapshot. Nothing else is needed.

By default such a flight moves with the dialog's own spring, which is made for a sheet that grows in place. For a flight that travels across the window, such as a container transform out of a small block into the dialog, set a curve with `layer.set_dialog_curve(Preset::ExpressiveSpatialDefault)`. See [Into and out of dialogs](shared-elements.md#on-a-curve-of-the-apps-own) for how the sheet is hidden under the box, and what the flown content needs.

**Canvases.** An item a widget draws itself (a shape, a bar of a chart) can be an end
too. Register its box, keep the handle while the item exists, and skip drawing the item
while the layer draws it:

```rust
use gtk::prelude::*;
use gtk_smth::{Rect, SharedBounds, SharedMode, TransitionLayer};

pub fn shape_on_canvas(layer: &TransitionLayer, canvas: &gtk::DrawingArea) -> SharedBounds {
    // The box in the canvas's coordinates, and optionally a render node of the item.
    let shape = layer.register_bounds("shape-7", canvas, Rect::new(40.0, 60.0, 64.0, 64.0), None);
    shape.element().set_mode(SharedMode::Bounds); // it opens into a page
    let c = canvas.clone();
    layer.connect_element_hidden(move |_, _key, _hidden| c.queue_draw());
    // In the draw function: skip the item while `shape.is_hidden()`.
    // When it moves: `shape.update(new_rect, drawing)`. Dropping the handle unregisters it.
    shape
}
```

Gotchas:

- **The layer.** Both ends must be under the same `TransitionLayer`. Nothing flies
  between top-level windows.
- **Keys.** Keys pair elements: a string (`key`), a model item (`key-item`), or both.
  They have to be equal on both ends at the moment of the change. Key a list row by its
  item, not by a widget.
- **Explicit transitions.** The screen that comes has to be drawn under the layer in the
  frame after the change. A container transform has to open *above* the screen it opens
  from (an overlay, not a stack page that replaces it) for the scrim to show anything
  under it.
- **Slow targets.** Set `postponed` on an element whose picture is still loading. The
  layer waits up to `postpone-timeout` (300 ms) for it.
- **Text.** Live text scaled in flight is drawn again at every size. The element's
  `picture` property (`SharedPicture::Auto` by default) uses a picture of it when one is
  up to date.
- **relm4 transitions.** Don't send a `SharedTransition` in a message: it lives on the
  main thread. Begin the transition in `update_with_view`, where the widgets are, and
  keep it in the model.

Everything else is in [shared-elements.md](shared-elements.md): each case in detail,
relm4 navigation views, the motion levels, the performance budget and the known limits.

### Software rendering

Without a GPU (`GSK_RENDERER=cairo`, or a machine without a GPU driver), the library
already takes cheaper paths by itself. Moving children of an `AnimatedContainer` are drawn
from an image while their drawing stays the same, and shared element flights are drawn
the cheaper way, with the same pixels. One setting is left to the app:

```rust
use gtk_smth::{SharedEffects, TransitionLayer};

pub fn light_shadows(layer: &TransitionLayer) {
    // The container transform's shadow is kept from frame to frame instead of blurred
    // again in every frame. A few pixels differ by a few steps of 255. With a GPU
    // renderer it changes nothing, so it can be set once without checking the renderer.
    layer.set_software_effects(SharedEffects::Light);
}
```

On a slow machine you can also lower the cost of what moves:

- `SizeMode::Scale` lays a child out once and scales it.
- `move-as-picture` draws a child as a texture while it moves.
- `SizeMode::Clip` doesn't re-wrap text until the child settles.
- The [Pango fork](#the-pango-fork) makes the default mode's re-wrapping cheaper.

### `.ui` files

Every type is a GObject with a `Smth` prefix: `SmthAnimatedContainer`,
`SmthAnimatedContainerItem`, `SmthGridLayout`, `SmthTransitionLayer`,
`SmthSharedElement`, `SmthListAnimator`, `SmthApplicationWindow`, and so on. Every
setting is a property. Call `gtk_smth::init()` before building the file. A plain `<child>`
of the container is wrapped in an item. Use a `SmthAnimatedContainerItem` child to set a
span:

```xml
<object class="SmthAnimatedContainer">
  <property name="reorderable">true</property>
  <property name="layout">
    <object class="SmthMasonryLayout">
      <property name="columns">3</property>
    </object>
  </property>
  <child><object class="GtkLabel"><property name="label">One cell</property></object></child>
  <child>
    <object class="SmthAnimatedContainerItem">
      <property name="column-span">2</property>
      <child><object class="GtkLabel"><property name="label">Two cells</property></object></child>
    </object>
  </child>
</object>
```

- `<template class="MyWindow" parent="SmthApplicationWindow">` gives a template window
  the dialog hook.
- A list item template keys its rows with
  `<binding name="key-item"><lookup name="item">GtkListItem</lookup></binding>`.
- A timed curve for the container is `timed-duration` (ms) and `timed-easing`.
- `.ui` examples for shared elements:
  [shared-elements.md](shared-elements.md#ui-files-and-blueprint). The `declarative` demo
  builds one app three ways: a `.ui` template, relm4 and plain Rust.

## The Pango fork

[iboalali/pango](https://github.com/iboalali/pango) (branch `shape-cache`, tag
`shape-cache-3`) is upstream Pango with one change: a `PangoLayout` keeps its shaped text
when only its width changes.

**What it speeds up.** Text that re-wraps while its width animates: labels in a card that
resizes in the default `ReflowAll` size mode, a pane that grows. Re-laying out a
150-character paragraph at a new width goes from 114–126 µs (Pango 1.57) to 17–21 µs.
Ellipsized text reuses its glyphs as well. Since `shape-cache-2` it also keeps line
breaking work across widths and in the copy `GtkLabel` measures on: a `GtkLabel` at a
new width costs 25 µs instead of 104 with `shape-cache-1` (149 upstream), on a 2017
laptop. Since `shape-cache-3` it also keeps the glyph extents it needs at the end of
each re-layout (about 1 µs less per re-layout). In the tile demo a frame takes
4.3–4.9 ms instead of 6.5–7.6 ms. The fork's README has the full numbers.

**What it doesn't speed up.** Text whose content, attributes or font change (that drops
the cache, as before). Text that doesn't re-layout at all: `SizeMode::Scale`, `Clip`
and `move-as-picture` already avoid the cost without the fork. Shared element flights
don't lay out their content either. Drawing the glyphs costs the same.

**It isn't pulled in by Cargo.** GTK loads Pango from the system (or the Flatpak runtime)
as a shared library, so no crate can swap it. It has no public API or ABI change, and a
GTK built against stock Pango runs against it unchanged. **Your app has to work
identically without it.** The fork only makes some frames cheaper. The switches
`PANGO_SHAPE_CACHE=0` and `PANGO_ELLIPSIZE_REUSE=0` turn its two parts off, to compare.

### In development

The fork needs GLib ≥ 2.88, HarfBuzz ≥ 11, fontconfig ≥ 2.17, cairo ≥ 1.18 and
FriBidi ≥ 1.0.6:

```bash
git clone --branch shape-cache-3 https://github.com/iboalali/pango.git
cd pango
meson setup build --buildtype=release
ninja -C build
# Run your app against it, without installing anything:
LD_LIBRARY_PATH=$PWD/build/pango cargo run --release
```

`build/pango` holds `libpango`, `libpangocairo` and `libpangoft2`, so GTK picks up all
three. To check that the fork was loaded, print Pango's version. The fork reports
1.59.0, and stock Pango in current distributions reports a lower version:

```rust
pub fn log_pango_version() {
    // gtk-rs re-exports the pango crate as `gtk::pango`.
    eprintln!("Pango {}", gtk::pango::version_string());
}
```

### Shipping it in a Flatpak

Build the fork as a module before your app's module. Flatpak's dynamic linker searches
`/app/lib` before the runtime's `/usr/lib`, so GTK from the runtime loads the fork's
`libpango-1.0.so.0` instead of its own.

```yaml
modules:
  - name: pango
    buildsystem: meson
    config-opts:
      - -Dintrospection=disabled  # Rust apps don't need the typelib
      - -Ddocumentation=false
      - -Dman-pages=false
      - -Dbuild-testsuite=false
      - -Dbuild-examples=false
    sources:
      - type: git
        url: https://github.com/iboalali/pango.git
        branch: shape-cache
        commit: bb1ac70ce101ea6a2740e8b3769989ed91094840
    cleanup:
      - /bin
      - /include
      - /lib/pkgconfig

  - name: my-app
    # your app's module, as before
```

**This module hasn't been build-tested** (there was no flatpak-builder or GNOME runtime
at hand when it was written). The options match the fork's `meson.options`. Before you
rely on it, check:

- the runtime provides the versions above. GLib 2.88 is the hard one: it needs a
  runtime with GLib ≥ 2.88 (GNOME 50 or newer is expected to have it). Meson can't fall
  back to the fork's `subprojects/` wraps, because flatpak-builder builds without network
  access
- the build type flatpak-builder passes to meson. Add `--buildtype=release` to
  `config-opts` if your flatpak-builder doesn't already pass a release build type
- in the built app, `pango_version_string()` reports 1.59.0 (the snippet above), and
  `flatpak run --command=sh <app-id> -c 'ldd /app/bin/<binary> | grep pango'` shows
  `/app/lib`
- text still renders correctly. `pango_cache_check` in the gtk-smth repository's
  `demos/examples` compares the fork's layouts with fresh layouts

### Shipping it in an AppImage

For an AppImage made with linuxdeploy's GTK plugin: install the fork over the build
system's Pango (`meson setup build --prefix=/usr`, then `ninja -C build install`) before
running linuxdeploy, so that the plugin bundles the fork's libraries. This is untested
here as well. Check the version in the finished AppImage.

### License

The fork is LGPL-2.1-or-later, like upstream Pango. If you ship it, point to its source:
the `shape-cache` branch or the tag you built, at https://github.com/iboalali/pango. It
stays a separate shared library that users can replace, so your app's own license isn't
affected by it.

gtk-smth itself is LGPL-2.1-or-later as well, and Cargo links it into your binary
statically. If your app isn't under a compatible license, read the LGPL's terms for
combined works.

## Upgrading between versions

Releases are git tags. While the version is 0.x, a breaking change bumps the minor
version (0.2 → 0.3), and anything else bumps the patch version. Read
[CHANGELOG.md](../CHANGELOG.md) before moving to a new minor version. Items hidden from
the API docs, and anything under `gtk_smth::__private`, are for the repository's demos and
tests and can change at any time.

**0.2 → 0.3** (one break):

- `motion::connect_level_changed` returns a `LevelChangedHandler` instead of `()`. Code
  that listens for the app's whole life compiles unchanged. A page or window that
  listens should keep the handle and call `disconnect()` when it goes away (see
  [Motion](#motion-reduced-motion-and-the-frame-pacing)).

**0.1 → 0.2** (three breaks):

- `TabStripLayout`'s `can-drag-out` moved to the container:
  `strip.set_can_drag_out(true)` becomes `container.set_can_drag_out(true)`, also in
  `.ui` files.
- `ChildPlacement` has a new public field, `sticky`. A struct literal needs `sticky: None`.
  `ChildPlacement::new(rect).with_…` is unaffected. Code that builds a `ReorderContext`
  (a test) needs its new fields `scroll_area` and `can_drag_out`.
- `SizeMode` has a new variant, `Scale`. An exhaustive `match` needs an arm for it.

Code written against the pre-library prototype (`AnimatedLayout`, `Proto*` types):
[migrating-from-the-prototype.md](migrating-from-the-prototype.md).

## Troubleshooting

**A moved child or a shared element doesn't fly: it fades or appears in place.**

- There is no `TransitionLayer` above both ends, or the layer isn't an ancestor of one of
  them (a dialog's content isn't under the window's layer: use `SmthApplicationWindow`).
- The keys don't match at the moment of the change. Remember that a list row's key is
  its item, and that `begin_transition_for` only takes the keys you name.
- The move wasn't in one main loop turn, or `accept-arrivals` is off on the receiving
  container.
- The other end is in another top-level window. Nothing flies between windows.
- The motion level isn't full (next item).

**Nothing animates, or everything crossfades.** The library follows the desktop: with
animations off (`gtk-enable-animations`) changes are instant, and with reduced motion
(GTK ≥ 4.20) the container, `ListAnimator` and shared elements crossfade. Check
`gtk_smth::motion::level(&widget)`. This is intended. Don't override it for users who
asked for it.

**A `.ui` file fails with an unknown type `SmthAnimatedContainer` (or another `Smth*`
type).** Call `gtk_smth::init()` before building the file or the template.

**A drag out never starts.** `can-drag-out` is off, the layout refuses (a pinned tab), or
the drag wasn't taken far enough past the container. A drag dropped in another app
"succeeds" and the child disappears: give the drag a content type of your own (see
[Drag and drop](#drag-out-drop-in-and-dragreturn)).

**`ListAnimator` doesn't animate.** The list's factory isn't a
`GtkSignalListItemFactory`, `set_list` wasn't called, or the list view isn't inside the
animator's child.

**`.position()` doesn't compile in relm4 code.** relm4's `Position` trait shadows
`Iterator::position`. Call `Iterator::position(&mut iter, ...)`.

**It is slow with software rendering (Cairo).**

- Text re-wrapping every frame is usually the cost. Use `SizeMode::Scale` for
  text-heavy children (drawn from a texture while scaled, rendered between frames when
  they leave time for it), or ship the Pango fork.
- Whole-page container transforms cost about 1 ms a frame more with Cairo, because the
  scrim and shadow make the renderer draw the whole window. `SharedEffects::Light` helps
  a little. The [performance section](shared-elements.md#performance) has the measured
  numbers.

**The first frame of an animation is slow.** This is expected when the change builds
widgets or decodes pictures. The animation's time starts with the first frame that shows
the change, so it doesn't skip its start. Your own tick callbacks get the same behaviour
with `motion::AnimationClock`.

To compare with the reference behaviour, run the demos (`demos/README.md`). Each feature
has one, and each uses the API in this guide.
