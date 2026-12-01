# gtk-animation

Research for adding layout animations to the GTK4 / libadwaita / relm4 stack.

**Goal:** change a layout (move, resize, reorder or show/hide widgets), animate from the old
state to the new one, and allow the target to change while an animation is still running.
The animation then has to head for the new target from where it is right now, without a jump.
It has to stay smooth on low-end hardware too (see
[Smooth on low-end devices](#smooth-on-low-end-devices)).

Status: research only, no code yet. Checked against GTK 4.22.4 and libadwaita 1.9.1 (installed
on this laptop, 2026-12-01).

## What the goal needs

Every framework that does this well solves the same three problems:

1. **Know the target layout.** Run layout with the new state to get each widget's final
   position and size, before anything is drawn there.
2. **Draw the in-between state.** Each frame, show each widget somewhere between where it was
   and where it is going.
3. **Retarget mid-flight.** When the state changes again, start the new animation from the
   current *drawn* position **and its current velocity**. Keeping the velocity is what makes a
   retarget look smooth. Without it the widget stops dead and changes direction.

Point 3 is why springs are the right default. A spring is defined by physics, not by a
duration and a curve, so "start from here, at this speed, towards there" is its normal input.
A timed curve (ease-in-out over 300 ms) has no good answer to that question.

## Reference frameworks

| Framework | Target layout | In-between state | Retarget mid-flight |
|---|---|---|---|
| **Jetpack Compose** (`LookaheadScope`, `Modifier.animateBounds`, `approachLayout`) | A *lookahead* layout pass computes the final layout first | An *approach* pass lays the widget out at the interpolated size and position each frame | `Animatable.animateTo` continues from the current value and velocity |
| **Framer Motion** (`layout` prop) | Real DOM layout is applied straight away | FLIP: the element is drawn with a transform that makes it look like it is still at the old spot, and the transform animates to identity | Starts from the current drawn bounds. Velocity handling has changed between versions |
| **SwiftUI** (`withAnimation`, `matchedGeometryEffect`) | The layout system computes the new layout | Interpolated per frame by the framework | Springs are the default since iOS 17 and keep velocity when retargeted |
| **Android Views** (`TransitionManager.beginDelayedTransition`, `ChangeBounds`) | Captures bounds before and after the change | Animates real bounds | Weak: a new transition mostly restarts from current bounds, with no velocity |
| **Clutter** (GNOME Shell, `ease` / implicit transitions) | Property is set; Clutter animates to it | Interpolated property | Changing the property mid-flight retargets from the current value |

**Best reference: Jetpack Compose**, for the model (lookahead + approach) and its API shape. Use
Framer Motion's FLIP / "layout projection" as the cheap drawing trick, and libadwaita's springs
for the physics. Clutter is worth reading because it is GNOME code with the same object model
(GObject) and already does implicit retargeting.

### Compose in more detail

- `LookaheadScope { … }` makes every layout inside it run twice: a lookahead pass that finds
  the destination layout, then an approach pass that decides what is actually shown.
- `Modifier.approachLayout` (stable) is the low-level hook for the approach pass. It gets the
  lookahead size and position and can measure and place at anything in between.
  `isMeasurementApproachInProgress` / `isPlacementApproachInProgress` say when it is done.
- `Modifier.animateBounds(lookaheadScope)` is the high-level version: it animates position and
  size changes inside the scope, using a `BoundsTransform` to choose the animation spec.
  It was added as `@ExperimentalSharedTransitionApi`; check whether it is still experimental.
- Shared element transitions (`SharedTransitionLayout`, `Modifier.sharedElement`) are built on
  the same machinery.

## What GTK4 and libadwaita have today

**GTK4**

- No general layout animation. Window resize animations are also missing
  ([gtk#6365](https://gitlab.gnome.org/GNOME/gtk/-/issues/6365)).
- Only widget-specific transitions: `GtkStack`, `GtkRevealer`. `GtkStack` applies its
  transitions during size-allocate.
- The building blocks are there:
  - `GtkLayoutManager` measures and allocates a widget's children. It can be subclassed and
    swapped in without subclassing the widget.
  - `gtk_widget_allocate (child, width, height, baseline, GskTransform *transform)` lets a
    parent allocate a child at its final size and draw it at another position or scale. This
    is FLIP built into the API.
  - `gtk_widget_add_tick_callback` / `GdkFrameClock` for per-frame updates.
  - `gtk_widget_compute_bounds` / `compute_transform` to read where a widget is drawn now.
- A 2016-era [strawman proposal](https://discourse.gnome.org/t/gtk4-animations-a-strawman-proposal/239)
  for a GTK4 animation API was never shipped. Worth reading for the design discussion.

**libadwaita**

- `AdwAnimation` (base), `AdwTimedAnimation`, `AdwSpringAnimation`, with
  `AdwCallbackAnimationTarget` / `AdwPropertyAnimationTarget`.
- Each animation drives **one double**. A rectangle needs four (x, y, width, height), or one
  progress value 0→1 for the whole layout.
- `AdwSpringAnimation` has what retargeting needs: `value-from`, `value-to`,
  `initial-velocity`, `velocity` (current), and since 1.3 `calculate_value(t)` /
  `calculate_velocity(t)`. Retarget = read `value` and `velocity`, then start a new spring with
  `value_from = value`, `initial_velocity = velocity`, `value_to = new target`.
- Follows the system "reduce animations" setting
  (`follow-enable-animations-setting`, 1.3).
- Its own widgets (`AdwNavigationView`, `AdwCarousel`, swipes) use springs this way.

## Two ways to draw the in-between state in GTK

**A. Transform only (FLIP).** Allocate every child at its final size and position at once.
Pass a `GskTransform` that translates (and scales) it back to its old bounds, and animate that
transform to identity.
- Cheap: no layout work per frame.
- Size changes are drawn as a *scale*, so text and borders stretch during the animation.
  Framer Motion has the same problem and corrects children with counter-scaling, which is
  fiddly.

**B. Real allocation per frame.** Each frame, allocate each child at the interpolated
size and position.
- Content reflows correctly (text wraps, borders stay crisp).
- Costs a child measure/allocate per frame. Only the animated container's children need
  `queue_allocate`, not a full `queue_resize` of the window, because the container's own
  size is already final.

**C. Clip.** Allocate the child once at its final size (or the larger of old and new) and
animate a clip rectangle around it. This is how `GtkRevealer` works.
- Cheap: no layout work per frame, and content neither stretches nor reflows.
- Fits growing and shrinking containers (expanding rows, cards, panels). It doesn't fit a
  widget whose content has to rearrange at the in-between size.

**Proposed: A + C by default, B only when asked for.** Animate position with the transform
and size with a clip, so a frame normally costs no layout at all. Real per-frame allocation
(B) is an opt-in per child, for content that has to reflow while it animates. Compose gives
the same advice: animate in `graphicsLayer` (draw only) where possible and leave layout
alone. See the next section for why.

## Smooth on low-end devices

A low-end device has a weak CPU, a weak integrated GPU, or no GPU (software rendering). At
60 Hz each frame has 16.7 ms for everything. The animation stays smooth if a frame does as
little work as possible and dropped frames don't slow it down.

**Keep layout out of the frame.**
- Layout (measure + allocate) is the expensive part, especially text: every label that
  changes width is re-shaped and re-wrapped by Pango.
- With transform (A) and clip (C), the layout is computed **once** when the state changes.
  Each frame after that only changes numbers in the parent's snapshot.
- Per-frame allocation (B) re-measures every animated child on every frame. Keep it opt-in
  and avoid it for anything holding wrapping text.
- The animated container must not change its own size per frame. That would `queue_resize`
  up to the window and lay out everything. Give it its final size at once and animate its
  look with a clip instead.

**Let GTK reuse what's already drawn.**
- GTK4 keeps each widget's last render node and reuses it when the widget hasn't asked to be
  redrawn. If only the transform a parent passes to `gtk_widget_allocate` changes, the
  child's drawing should be reusable and only the parent re-snapshots. *To verify* in
  `gtk_widget_allocate` (`gtkwidget.c`) and with the GTK Inspector recorder: does a
  transform-only change keep the child's cached node?
- Avoid effects that render to an offscreen buffer each frame: opacity on a widget with
  children, blur, shadows that change size. Fade leaf widgets only, or keep fades short.

**Cheap maths.**
- `AdwSpringAnimation` computes the spring with a formula
  (`adw_spring_animation_calculate_value (t)`), not step-by-step simulation. Cost per frame
  is a few floating-point operations per value, even after retargeting.
- One progress value (0→1) per child is cheaper to manage than four separate values, but
  retargeting each axis separately keeps the velocity right. Benchmark before choosing.

**Time-based, not frame-based.**
- Drive everything from `GdkFrameClock` (tick callback, `gdk_frame_clock_get_frame_time`).
  If a frame is dropped, the next one jumps to the right place; the animation never runs
  slower, and it ends on time.
- Start the animation on the frame after the state change, so the layout pass and the first
  animated frame don't land in the same 16.7 ms.

**Fallback.** When the system's "reduce animations" setting is on, jump straight to the final
layout. `AdwAnimation` does this already (`follow-enable-animations-setting`).

**How to test on a slow machine without one.**
- Software rendering: `GSK_RENDERER=cairo`.
- Slow CPU: pin to one core and cap it, e.g.
  `systemd-run --user --scope -p CPUQuota=25% taskset -c 0 ./app`.
- Measure: GTK Inspector (Ctrl+Shift+D) shows the frame rate and records render nodes per
  frame; Sysprof shows where frame time goes, including GTK's own marks.
- Pass criterion: no dropped frames for a list of ~50 items being reordered and retargeted
  repeatedly, under both limits at once. Also try a real low-end device (e.g. a Raspberry
  Pi or an old laptop) once the prototype works.

## Which layer to build it in

**Start outside both forks.** All the pieces above are public API, so the first prototype can
be a standalone container in Rust (gtk4-rs + libadwaita-rs):

- `AnimatedBox` (or a reusable `AnimatedLayout` layout manager) that wraps a normal layout
  manager (box, grid, flow).
- On every allocate it asks the wrapped layout manager for the target layout (the lookahead
  pass), compares it with what each child currently shows, and starts or retargets one spring
  per child per axis.
- A tick callback updates each child's transform and clip from the current spring values
  (the approach pass) until all springs settle. Per-frame allocation only for children that
  opt in.

Only fork when the prototype hits a wall. Likely walls:

- **libadwaita:** a multi-value spring (animate a rectangle or a transform as one animation)
  and an implicit "animate any property change" API. This is the natural home for the
  container itself once it works.
- **GTK4:** anything that needs to animate *across* containers, like a shared element moving
  from one parent to another, or animating every widget's allocation without wrapping it.
  That needs GTK to remember each widget's previous drawn bounds.
- **relm4:** probably nothing. Relm4's `view!` macro updates widget properties on state
  change. The animated container reacts to the resulting relayout, so relm4 code just puts
  children in an `AnimatedBox`. A relm4 change would only make sense for sugar like a
  `#[animate]` attribute.

## Next steps

1. Read Compose's `animateBounds` / `ApproachLayoutModifierNode` source and the libadwaita
   spring implementation (`adw-spring-animation.c`).
2. Read Clutter's transition retargeting in GNOME Shell's Mutter tree.
3. Prototype `AnimatedBox` in Rust: a vertical list where items can be reordered, added and
   removed. Test retargeting by clicking quickly while it moves.
4. Run the prototype under the low-end limits above. Measure A + C against B with heavy
   children (labels with wrapping text), and check whether transform-only changes reuse the
   child's render node.
5. Decide whether anything needs a fork.

## Sources

- Compose: [`animateBounds`](https://developer.android.com/reference/kotlin/androidx/compose/animation/animateBounds.modifier),
  [`ApproachLayoutModifierNode`](https://developer.android.com/reference/kotlin/androidx/compose/ui/layout/ApproachLayoutModifierNode),
  [`LookaheadScope`](https://developer.android.com/reference/kotlin/androidx/compose/ui/layout/LookaheadScope.composable),
  [commit adding animateBounds](https://android.googlesource.com/platform/frameworks/support/+/94b9394bd96f2c5b261551679c8d3e33dbe2b65a),
  [release notes](https://developer.android.com/jetpack/androidx/releases/compose-animation),
  [Animations with Lookahead](https://proandroiddev.com/animations-with-lookahead-in-jetpack-compose-60423fe0d1a7)
- Framer Motion: [layout animations](https://motion.dev/docs/react-layout-animations),
  [The Secrets of Framer's Magic Motion](https://buttondown.com/nan/archive/the-secrets-of-framers-magic-motion),
  [Layout projection](https://gist.github.com/taowen/e102cf5731e527cb9ac02574783c4119)
- GTK: [Layout managers in GTK 4](https://blog.gtk.org/2019/03/27/layout-managers-in-gtk-4/),
  [gtk#6365 no resize animations](https://gitlab.gnome.org/GNOME/gtk/-/issues/6365),
  [GTK4 animations strawman](https://discourse.gnome.org/t/gtk4-animations-a-strawman-proposal/239),
  [animating screen transitions in GTK4](https://discourse.gnome.org/t/how-to-animate-screen-transitions-in-gtk4-can-i-vector-screenshot-a-widget-and-animate-a-lookalike-vector-graphik/14608)
- libadwaita: [`AdwSpringAnimation`](https://gnome.pages.gitlab.gnome.org/libadwaita/doc/main/class.SpringAnimation.html),
  [libadwaita-rs `SpringAnimation`](https://world.pages.gitlab.gnome.org/Rust/libadwaita-rs/git/docs/libadwaita/struct.SpringAnimation.html),
  local headers in `/usr/include/libadwaita-1/`
