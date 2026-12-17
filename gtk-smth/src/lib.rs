//! Smooth layout animation for GTK 4, libadwaita and relm4 apps.
//!
//! - [`AnimatedContainer`] is a container that animates its children to wherever its layout
//!   puts them: moves, resizes, inserts, removals, filtering, sorting, drag to reorder
//!   and layout swaps all glide on springs, and a change in the middle of an animation
//!   turns the children towards the new target without losing their speed. It does what
//!   `GtkFlowBox` does (selection, rubber band, keyboard, list models, filter and sort
//!   functions, accessibility), with any arrangement.
//! - The arrangement is a pluggable layout object, an [`AnimatedLayoutManager`]: the
//!   built-in [`GridLayout`] (the default), [`FlowLayout`] (`GtkFlowBox`'s lines),
//!   [`ListLayout`], [`MasonryLayout`], [`FeaturedLayout`], [`PaneLayout`] and
//!   [`TabStripLayout`] (a row of tabs like `AdwTabBar`, with pinned tabs and
//!   [`TabGroup`]s), or an app's own subclass
//!   ([`subclass::prelude::AnimatedLayoutManagerImpl`]). A layout answers sizes, places
//!   every child with a box, a transform, an opacity and a drawing order, and the container
//!   animates all of it; it can also install controllers on its container, hide children,
//!   say how children enter and leave, where a dragged child goes, and draw decorations.
//! - A child moves between containers: removed from one [`AnimatedContainer`] and added
//!   to another (or a model item moved from one bound model to another), it flies from
//!   where it was, keeping its speed, drawn above both through a [`TransitionLayer`]; a
//!   [`Departure`] carries where a widget was from any other parent. The receiving
//!   container can turn that off (`accept-arrivals`). Dragged well past its container
//!   (the container's `can-drag-out`, with any layout), a child becomes a drag and drop
//!   (the `drag-out` signal; give it a drag content type of the app's own, so other apps
//!   can't take the child away); a container it is dragged over makes room for it live
//!   ([`AnimatedContainer::begin_drop`]), and a cancelled drag flies it back from where
//!   the pointer let go ([`DragReturn`]). Children with expensive layout can move laid
//!   out once and scaled ([`SizeMode::Scale`], Compose's `ScaleToBounds`), or as a picture
//!   (`move-as-picture`).
//! - Shared element transitions: a [`SharedElement`] around one end (a thumbnail, a
//!   title) with a key; after [`TransitionLayer::begin_transition`] and a change of what
//!   is shown (another `GtkStack` page, say), every element flies from where its key was
//!   to where it is now, above everything, on one progress ([`SharedTransition`]) that
//!   can be interrupted, sought by a gesture, finished or cancelled. With
//!   [`TransitionLayer::set_navigation_view`] the elements follow libadwaita's
//!   `AdwNavigationView` by themselves: pushes, pops and swipes back.
//! - [`ListAnimator`] animates a stock `GtkListView` or `GtkGridView` from outside, for
//!   long lists: GTK keeps virtualizing, recycling, scrolling, selecting and the
//!   accessibility tree; rows glide to their new places after a model change, new ones
//!   fade in, removed ones fade out.
//! - [`spring`] has the closed-form springs the container runs on, on their own: a value
//!   ([`spring::SpringValue`]) stepped by time for custom-drawn canvases, or driven by a
//!   widget's frame clock ([`spring::SpringAnimation`]), for one number or several
//!   ([`spring::Animatable`]), with retargeting that keeps position and velocity.
//! - [`timed`] has timed curves next to the springs: cubic Béziers and paths, Material 3's
//!   easing (the emphasized curve as Android's path) and CSS's, on a value stepped by hand
//!   ([`timed::TimedValue`]) or on a frame clock ([`timed::TimedAnimation`]), retargeted
//!   additively so nothing jumps. The container and [`ListAnimator`] can run on one
//!   instead of their springs.
//! - [`motion`] has named presets (Material 3's springs, easing curves and durations), the
//!   one switch that follows `gtk-enable-animations` and `gtk-interface-reduced-motion`
//!   (at reduced motion the container and [`ListAnimator`] crossfade instead of moving),
//!   and [`motion::AnimationClock`], the frame time everything runs on: it starts with the
//!   first frame that shows a change, so a slow first frame doesn't skip the start.
//! - [`FastLabel`] is a measuring stick for text cost, not a label to ship.
//!
//! # Plain GTK
//!
//! ```no_run
//! use gtk::prelude::*;
//! use gtk_smth::prelude::*;
//! use gtk_smth::{AnimatedContainer, AnimatedLayoutManager, ChildLayout, MasonryLayout};
//!
//! fn build(window: &gtk::ApplicationWindow) {
//!     let container = AnimatedContainer::new();
//!     let masonry = MasonryLayout::new();
//!     masonry.set_columns(3);
//!     container.set_layout(masonry.upcast_ref::<AnimatedLayoutManager>());
//!     container.set_selection_mode(gtk::SelectionMode::Multiple);
//!     container.set_reorderable(true);
//!
//!     for text in ["One", "Two", "Three"] {
//!         container.append(&gtk::Label::new(Some(text)), ChildLayout::default());
//!     }
//!     // Two cells wide; the others move out of its way.
//!     let wide = gtk::Label::new(Some("Wide"));
//!     container.append(&wide, ChildLayout { columns: 2, ..Default::default() });
//!
//!     window.set_child(Some(&gtk::ScrolledWindow::builder().child(&container).build()));
//! }
//! ```
//!
//! # Shared elements
//!
//! Wrap each end in a [`SharedElement`] with the same key, under one [`TransitionLayer`].
//! Following libadwaita's `AdwNavigationView` takes one call
//! ([`TransitionLayer::set_navigation_view`]); anywhere else, begin a transition and then
//! change what is shown:
//!
//! ```no_run
//! use gtk::prelude::*;
//! use gtk_smth::{ScaleFit, SharedElement, TransitionLayer};
//!
//! fn build(window: &gtk::ApplicationWindow) {
//!     let stack = gtk::Stack::new();
//!     let layer = TransitionLayer::new();
//!     layer.set_child(Some(&stack)); // both screens are under the layer
//!     window.set_child(Some(&layer));
//!
//!     let thumbnail = gtk::Picture::for_filename("photo-42.jpg");
//!     let tile = SharedElement::new("photo-42"); // in the grid
//!     tile.set_child(Some(thumbnail.upcast_ref::<gtk::Widget>()));
//!     let picture = gtk::Picture::for_filename("photo-42.jpg");
//!     let hero = SharedElement::new("photo-42"); // on the detail screen: the same key
//!     hero.set_child(Some(picture.upcast_ref::<gtk::Widget>()));
//!     hero.set_scale_fit(ScaleFit::Cover);
//!     stack.add_named(&tile, Some("grid"));
//!     stack.add_named(&hero, Some("detail"));
//!
//!     // Later, on a click: remember where the photo is, change the screen, and it
//!     // flies from the tile to the hero.
//!     let transition = layer.begin_transition_for(["photo-42"]);
//!     stack.set_visible_child_name("detail");
//!     transition.connect_finished(|_, committed| println!("landed: {committed}"));
//! }
//! ```
//!
//! The [user guide](https://github.com/iboalali/gtk-smth/blob/main/docs/shared-elements.md)
//! covers each case: navigation views, container transforms ([`SharedMode::Bounds`]),
//! rows of list views ([`Resolve`]), boxes of a canvas
//! ([`TransitionLayer::register_bounds`]), libadwaita's dialogs ([`SmthApplicationWindow`]),
//! relm4 and `.ui` files, the motion levels, software rendering and what it costs.
//!
//! # relm4
//!
//! With the `relm4` cargo feature, `AnimatedContainer` is a factory view: the order of a
//! `FactoryVecDeque` is the layout order, its "position" is each child's
//! [`ChildLayout`], and every factory edit animates.
//!
//! ```ignore
//! use gtk_smth::{AnimatedContainer, ChildLayout};
//! use relm4::factory::{DynamicIndex, FactoryComponent, FactorySender, FactoryVecDeque, Position};
//! use relm4::prelude::*;
//!
//! struct Card(String);
//!
//! #[relm4::factory]
//! impl FactoryComponent for Card {
//!     type Init = String;
//!     type Input = ();
//!     type Output = ();
//!     type CommandOutput = ();
//!     type ParentWidget = AnimatedContainer;
//!     type Index = DynamicIndex;
//!
//!     view! {
//!         gtk::Label { set_label: &self.0 }
//!     }
//!
//!     fn init_model(text: String, _: &DynamicIndex, _: FactorySender<Self>) -> Self {
//!         Card(text)
//!     }
//! }
//!
//! // The factory "position" is the child's span, like `GridPosition` for `gtk::Grid`.
//! impl Position<ChildLayout, DynamicIndex> for Card {
//!     fn position(&self, _: &DynamicIndex) -> ChildLayout {
//!         ChildLayout::default()
//!     }
//! }
//!
//! // In the parent component's `init`:
//! let mut cards = FactoryVecDeque::<Card>::builder().launch(AnimatedContainer::new()).detach();
//! cards.guard().push_back("One".into()); // grows in
//! cards.guard().push_back("Two".into());
//! cards.guard().swap(0, 1);              // both glide to their new places
//! // Put `cards.widget()` into the view (`#[local_ref]`), keep `cards` in the model.
//! ```
//!
//! # GTK types
//!
//! Every GObject type is prefixed `Smth`, in `.ui` files and introspection:
//! `SmthAnimatedContainer`, `SmthAnimatedContainerItem`, `SmthAnimatedLayoutManager`,
//! `SmthTileLayout`, `SmthGridLayout`, `SmthListLayout`, `SmthMasonryLayout`,
//! `SmthFeaturedLayout`, `SmthFlowLayout`, `SmthPaneLayout`, `SmthTabStripLayout`,
//! `SmthTabGroup`, `SmthFastLabel`, `SmthTransitionLayer`,
//! `SmthSharedElement`, `SmthSharedTransition`,
//! `SmthListAnimator`, `SmthListAnimatorModel`, the boxed `SmthContainerTransform`, and the
//! enums and flags `SmthAnimatedContainerSizeMode`, `SmthScaleFit`, `SmthContentFade`, `SmthSharedResize`, `SmthSharedPicture`,
//! `SmthSharedMode`, `SmthSharedEffects`, `SmthFadeMode`, `SmthFitMode`, `SmthTileLayoutKind`,
//! `SmthLayoutFeatures`, `SmthTabStripShortcuts`, `SmthEasingPreset`. Call [`init`] (or each type's `static_type()`) before building
//! a `.ui` file that names them. Every setting of a shared element is a property (a list
//! item template keys its rows with `<binding name="key-item"><lookup name="item">GtkListItem</lookup></binding>`),
//! and `SmthWindow` / `SmthApplicationWindow` can be a composite template's parent. With
//! the `relm4` feature, a widget nested in a [`SharedElement`], a [`TransitionLayer`] or
//! one of the windows in `view!` is its child. The CSS nodes are `animatedcontainer`,
//! `animatedcontaineritem`, `listanimator`, `transitionlayer` and `sharedelement`.
//!
//! # Versions
//!
//! Builds against gtk4-rs 0.11 with GTK ≥ 4.14 (the `v4_14` feature; apps can enable any
//! later one, up to `v4_22` / `gnome_50`), and, with the `relm4` feature, relm4 0.11. It
//! doesn't need libadwaita. Rust ≥ 1.92 (gtk4-rs 0.11's minimum), ≥ 1.93 with the
//! `relm4` feature (relm4 0.11's). Releases are git tags; while the version is 0.x a
//! breaking change bumps the minor version. Items hidden from these docs and
//! `__private` are for the repository's demos and tests, not part of the API.

#![warn(missing_docs)]

mod a11y;
mod adw_runtime;
mod animated_container;
mod animated_container_item;
mod arrival_options;
mod bounds_a11y;
mod channel;
mod container_transform;
mod content_fade;
mod departure;
mod drag_return;
mod driver;
mod fast_label;
mod fit;
#[cfg(feature = "introspect")]
#[doc(hidden)]
pub mod introspect;
mod flight;
mod flow;
mod layout_manager;
mod layouts;
mod list_animator;
mod list_animator_model;
pub mod motion;
mod occlusion;
mod pane_layout;
mod runs;
mod scaled_cache;
mod picture;
#[cfg(feature = "relm4")]
mod relm4_support;
mod resolve;
mod shared;
mod shared_element;
mod software;
pub mod spring;
mod tab_strip;
mod tile_layouts;
pub mod timed;
mod transition_layer;
mod window;

pub use animated_container::{AnimatedContainer, SizeMode};
pub use animated_container_item::AnimatedContainerItem;
pub use arrival_options::ArrivalOptions;
pub use container_transform::{ContainerTransform, FadeMode, FitMode, ProgressRange, ProgressRanges, SharedEffects, SharedMode};
pub use content_fade::ContentFade;
pub use departure::Departure;
pub use drag_return::DragReturn;
pub use fast_label::FastLabel;
pub use fit::ScaleFit;
pub use layout_manager::{
    AnimatedLayoutManager, AnimatedLayoutManagerClass, Arrangement, ChildPlacement, ChildTransform, LayoutChildren,
    DecorationContext, DragPosition, LayoutFeatures, LayoutMotion, Navigation, NavigationContext, Rect, ReorderContext, ReorderKind, Sticky,
    default_accessible_positions, default_navigate, default_reorder_target,
};
pub use layouts::{ChildLayout, TileLayoutKind};
pub use list_animator::{DropOrder, DropSection, DropSections, ListAnimator};
pub use list_animator_model::ListAnimatorModel;
pub use pane_layout::PaneLayout;
pub use resolve::{Resolve, SharedFallback};
pub use shared::SharedTransition;
pub use shared_element::{SharedBounds, SharedElement, SharedKey, SharedPicture, SharedResize};
pub use tab_strip::{TabGroup, TabLink, TabStripLayout, TabStripShortcuts};
pub use tile_layouts::{FeaturedLayout, FlowLayout, GridLayout, ListLayout, MasonryLayout, TileLayout};
pub use transition_layer::TransitionLayer;
pub use window::{SmthApplicationWindow, SmthWindow};

/// Registers every GObject type of this crate, so a `GtkBuilder` (a `.ui` file, a
/// template) can name them. Call it after `gtk::init()`; calling it again is harmless.
pub fn init() {
    use gtk::prelude::StaticType;
    AnimatedContainer::static_type();
    AnimatedContainerItem::static_type();
    AnimatedLayoutManager::static_type();
    TileLayout::static_type();
    GridLayout::static_type();
    ListLayout::static_type();
    MasonryLayout::static_type();
    FeaturedLayout::static_type();
    FlowLayout::static_type();
    PaneLayout::static_type();
    TabStripLayout::static_type();
    TabGroup::static_type();
    TabStripShortcuts::static_type();
    FastLabel::static_type();
    ListAnimator::static_type();
    ListAnimatorModel::static_type();
    TransitionLayer::static_type();
    SmthWindow::static_type();
    SmthApplicationWindow::static_type();
    SharedElement::static_type();
    SharedTransition::static_type();
    SharedResize::static_type();
    SharedPicture::static_type();
    SharedMode::static_type();
    SharedFallback::static_type();
    SharedEffects::static_type();
    Resolve::static_type();
    SharedKey::static_type();
    FadeMode::static_type();
    FitMode::static_type();
    ContainerTransform::static_type();
    SizeMode::static_type();
    ContentFade::static_type();
    ScaleFit::static_type();
    TileLayoutKind::static_type();
    LayoutFeatures::static_type();
    motion::EasingPreset::static_type();
}

/// Traits for calling methods on this crate's objects: `use gtk_smth::prelude::*;`.
pub mod prelude {
    pub use crate::layout_manager::AnimatedLayoutManagerExt;
    pub use crate::spring::Animatable;
    pub use crate::tile_layouts::TileLayoutExt;
    pub use crate::window::{SmthApplicationWindowExt, SmthWindowExt};
}

/// Traits for subclassing this crate's objects.
pub mod subclass {
    /// Traits for writing an app's own layout: `use gtk_smth::subclass::prelude::*;`.
    pub mod prelude {
        pub use crate::layout_manager::{AnimatedLayoutManagerImpl, AnimatedLayoutManagerImplExt};
    }
}

/// Not part of the public API: hooks for this repository's demos, scripted runs and
/// tests. Anything here can change in any release.
#[doc(hidden)]
pub mod __private {
    pub use crate::layouts::{Config, SizeRange, compute, PADDING, ROW_HEIGHT, SPACING};
    pub use crate::shared::{FlightInfo, set_nav_blind};

    /// What a `ListAnimator` drew of a row flying in, in the last frame
    /// (`ListAnimator::arrival_drawn`), for the tests and the demos' checks.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct ArrivalDrawn {
        /// The box in flight (list coordinates).
        pub rect: crate::Rect,
        /// The size of what was drawn as the row's look before it was fitted into the
        /// box: the row's allocation (re-flowed in a `reflow` mode), or its picture's.
        pub content: (f64, f64),
        /// The scale the row's look was drawn at, across and down (1 unless `scale`).
        pub scale: (f64, f64),
        /// Where its top left corner went in the box.
        pub offset: (f64, f64),
        /// Drawn from the row (`true`), or from a picture with no row laid out.
        pub row: bool,
        /// Drawn from a texture taken once (`move-as-picture`).
        pub picture: bool,
        /// Drawn live and scaled from a texture of the row's drawing this frame, taken
        /// again when the drawing changes (`scale` without `move-as-picture`).
        pub texture: bool,
        /// The opacities of the old look and the new one (`(0, 1)`: no crossfade).
        pub opacities: (f64, f64),
        /// The size of the old look, and its scale in the box, in a crossfade.
        pub old: Option<((f64, f64), (f64, f64))>,
    }

    /// Turns the frame-pacing guard of [`AnimationClock`](crate::motion::AnimationClock)
    /// off (or on again) for every animation, to show what it prevents.
    pub fn set_frame_pacing_guard(on: bool) {
        crate::motion::set_pacing_guard(on);
    }

    /// Turns caching moving children as images with software rendering off (or on
    /// again) in every [`AnimatedContainer`](crate::AnimatedContainer), for measuring.
    pub fn set_raster_cache(on: bool) {
        crate::animated_container::set_raster_cache(on);
    }

    /// Turns drawing children scaled while they move (`SizeMode::Scale`, in an
    /// [`AnimatedContainer`](crate::AnimatedContainer) or flying into a
    /// [`ListAnimator`](crate::ListAnimator)'s list) from a texture of their drawing off
    /// (live in every frame) or on again, for measuring.
    pub fn set_scaled_cache(on: bool) {
        crate::scaled_cache::set_on(on);
    }

    /// Turns drawing the blurred shadows of children scaled while they move from images
    /// with the Cairo renderer off (drawn by GSK at every scale) or on again, for
    /// measuring.
    pub fn set_scaled_shadows(on: bool) {
        crate::scaled_cache::set_shadows(on);
    }

    /// With the Cairo renderer: runs of scaled children's blurred shadows rendered into
    /// images, and the times a child was drawn with its shadows from them, since the start
    /// (this thread).
    pub fn scaled_shadows() -> (u64, u64) {
        crate::scaled_cache::shadow_counts()
    }

    /// With the Cairo renderer: textures of scaled children rendered between frames, the
    /// time spent on them (µs), and renders put off because they didn't fit before the
    /// next frame, since the start (this thread).
    pub fn scaled_cache_ahead() -> (u64, u64, u64) {
        crate::scaled_cache::ahead_counts()
    }

    /// With the Cairo renderer: textures of scaled children rendered inside a frame after
    /// a child waited for one (no time between frames), and the time spent on them (µs),
    /// since the start (this thread).
    pub fn scaled_cache_cairo_in_frame() -> (u64, u64) {
        crate::scaled_cache::in_frame_counts()
    }

    /// With a GPU renderer: renders of scaled children's textures (each a batch of
    /// them), the textures rendered, and the times a child was drawn from the texture at
    /// the zoom next to its own or live while it waited for one, since the start (this
    /// thread).
    pub fn scaled_cache_gpu() -> (u64, u64, u64) {
        crate::scaled_cache::gpu_counts()
    }

    /// Scaled children's textures rendered and dropped without being drawn (their child
    /// drew anew first), since the start (this thread).
    pub fn scaled_cache_unused() -> u64 {
        crate::scaled_cache::unused_count()
    }

    /// With the Cairo renderer: sets the most rows a band of a scaled child's texture
    /// rendered between frames has (`None`: as many as the time allows), for tests.
    pub fn set_scaled_cache_band_rows(rows: Option<i32>) {
        crate::scaled_cache::set_band_rows(rows);
    }

    /// With the Cairo renderer: turns checking every scaled child's texture drawn in
    /// several bands against the same texture drawn in one on or off, for tests (see
    /// [`scaled_cache_band_checks`]).
    pub fn set_scaled_cache_check_bands(on: bool) {
        crate::scaled_cache::set_check_bands(on);
    }

    /// With the Cairo renderer and [`set_scaled_cache_check_bands`] on: textures drawn in
    /// several bands and checked, those whose bytes weren't the ones drawn in one band, and
    /// of the checked ones those begun between frames and finished inside a frame, since
    /// the start (this thread).
    pub fn scaled_cache_band_checks() -> (u64, u64, u64) {
        crate::scaled_cache::band_checks()
    }

    /// Where the last texture checked (see [`set_scaled_cache_check_bands`]) that wasn't
    /// the bytes drawn in one band differed, for tests.
    pub fn scaled_cache_band_difference() -> Option<String> {
        crate::scaled_cache::band_difference()
    }

    /// Sets what a frame may spend on rendering scaled children's textures inside it (a
    /// GPU renderer, or Cairo after waiting), in µs (`None`: the default), for tests.
    pub fn set_scaled_cache_gpu_budget(us: Option<f64>) {
        crate::scaled_cache::set_gpu_budget(us);
    }

    /// Turns drawing the full look's box shadow from references kept from frame to frame
    /// with the Cairo renderer off (blurred again in every frame) or on again, for tests.
    pub fn set_kept_box_shadows(on: bool) {
        crate::software::set_kept_on(on);
    }

    /// With the Cairo renderer: references of container transforms' box shadows
    /// rendered, the shadows drawn from them, the shadows drawn the per-frame way
    /// because a reference wasn't there yet, and the time rendering the references took
    /// (µs, between frames), since the start (this thread).
    pub fn kept_box_shadows() -> (u64, u64, u64, u64) {
        crate::software::kept_counts()
    }

    /// Turns leaving out the nodes of the page under a whole-page container
    /// transform's scrim that its opaque box covers whole off (or on again), for
    /// measuring and comparing. The same pixels either way.
    pub fn set_occlusion(on: bool) {
        crate::occlusion::set_on(on);
    }

    /// Frames in which nodes of the page under a whole-page container transform's
    /// scrim were left out because its box covers them, and the nodes left out (each a
    /// subtree), since the start (this thread).
    pub fn occlusion_counts() -> (u64, u64) {
        crate::occlusion::counts()
    }

    /// Container transforms' boxes drawn (with the Cairo renderer) with some of their
    /// own colour or lower end left out where their upper end covers it with opaque
    /// pixels, since the start (this thread). Counted in [`occlusion_counts`] too.
    pub fn occlusion_box_counts() -> u64 {
        crate::occlusion::box_counts()
    }

    /// Turns checking every frame in which nodes of the page under a whole-page
    /// container transform's scrim are left out on: the layer's drawing of that frame is
    /// rendered again with and without them and compared (slow; measuring and tests).
    pub fn set_occlusion_check(on: bool) {
        crate::occlusion::set_check(on);
    }

    /// With [`set_occlusion_check`]: frames checked, frames whose bytes differed, and
    /// the most bytes that differed in one, since the start (this thread).
    pub fn occlusion_check_counts() -> (u64, u64, u64) {
        crate::occlusion::check_counts()
    }

    /// Turns drawing shared element flights the cheaper way with software rendering
    /// off (or on again): the container transform's shadow put together from a small
    /// one. The same pixels either way; for measuring and comparing.
    pub fn set_software_flights(on: bool) {
        crate::software::set_on(on);
    }
}
