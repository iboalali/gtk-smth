# AnimatedContainer, layouts and ListAnimator

What `AnimatedContainer` does like a stock GTK container, the layout interface and the
built-in layouts, and `ListAnimator` for stock list views. The API docs (`cargo doc -p gtk-smth --features relm4 --open`) have every item.

## AnimatedContainer as a container

What it does like a stock GTK container (compare `GtkFlowBox`, `GtkGrid`):

- **Size.** Height-for-width. The minimum width gives every child at least its minimum
  width in its cell for the column count, the natural width its natural width, and the
  height at a width is the layout's height there; rows grow so no child gets less than its
  minimum height. It works in a `GtkScrolledWindow`, a box, a window or a pane.
- **Items.** Every child is wrapped in an `AnimatedContainerItem`, like `GtkFlowBoxChild`.
  Methods take the app's widget or its item; `layout_children()` returns the app's widgets.
  API: `append`, `prepend`, `insert`, `insert_after`, `move_after`, `move_to`, `set_order`,
  `remove`, `remove_all`, `item_for`, `child_at_index`, `child_at_pos`, `scroll_to`,
  `layout_children_items`, and the selection and model API below.
- **Properties** (notify, `.ui` files, bindings, relm4 `#[watch]`): `layout` (the layout
  object, [below](#layouts); a `GridLayout` by default), `reorderable`, `size-mode`,
  `spring-damping-ratio`, `spring-mass`, `spring-stiffness`,
  `reorder-spring-damping-ratio`, `reorder-spring-mass`, `reorder-spring-stiffness`,
  `time-scale`, `selection-mode`, `activate-on-single-click`, `scale-fit`,
  `scale-xalign`, `scale-yalign`, `move-as-picture`, `content-fade`, `animate-hiding`;
  on each item `column-span`, `row-span`, `featured`, and `size-mode`, `scale-fit`,
  `move-as-picture`, `content-fade` (each with a `*-set` flag) to move differently from
  its siblings. The layout's own
  settings (`columns`, spacing, ...) are properties of the layout object. In a `.ui` file a plain `<child>` is wrapped;
  a `SmthAnimatedContainerItem` child keeps its span:

  ```xml
  <object class="SmthAnimatedContainer">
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

  (Call `gtk_smth::init()` before building, so GtkBuilder knows the names.)
- **Accessibility.** The layout decides the roles; the tile layouts use `list` and
  `list-item`, with position in set and set size (`posinset` / `setsize` over AT-SPI), and
  the reorder shortcuts as `keyshortcuts`. Swapping to a layout with other roles changes
  them while shown (see [Layouts](#layouts)).
- **Keyboard.** Items are focusable (focus ring `animatedcontaineritem:focus-visible`, at the
  lowest style priority so themes override it); Enter or Space select the item and emit
  `child-activated`. Alt+Shift+arrows, Home and End emit `reorder(item, position) -> bool`:
  return true when the app moved the child in its own model (the demos do), otherwise the
  container moves it. The new position is announced (GTK ≥ 4.14) and scrolled into view.
- **Scrolling to focus.** When an item (or something in it) gets focus, the nearest
  scrollable ancestor scrolls to the item's final place, so this also works while it moves.
  A `GtkViewport` with `scroll-to-focus` off is respected.
- **Removal.** `remove` unparents the child at once, as stock containers do, so it can go
  elsewhere straight away; a picture of it fades and shrinks out while the others close
  the gap. Adding the same widget back mid-fade continues from the picture's state.
- **Hidden children** (`visible` false on the child or its item) take no space and leave
  the layout, keyboard navigation and the accessibility tree at once, as in any stock
  container (where `GtkFlowBox` keeps an empty cell for a hidden child, the item hides with
  it). Focus in a child that hides moves to the next shown child, as `GtkFlowBox` moves it
  from a cell that hides. Only a picture is left: it fades and shrinks out where the child
  was drawn (from where it was mid-flight, with its motion), the removal animation, while
  the others close the gap; at reduced motion it only fades, with animations off it is
  gone at once. Showing the child again grows it in like a new child, or, while its
  picture still fades, turns around from the picture with its speed. Hidden and removed
  in one go, the picture fades out all the same; hidden while it is dragged to a new
  place, the drag ends with it, as on removal; a child hidden before it was ever drawn
  leaves none. GTK unmaps a hidden child at once, so the picture is made from the
  child's last drawing, which the container keeps (it records it again only when GTK
  drew the child anew: about 0.08 ms a frame in the tile demo's stress run with every
  card reflowing, nothing while they rest). `animate-hiding` (default true) off: no
  drawings are kept and a hidden child is gone at once. The filter and a layout's
  `hides_child` (a collapsed tab group) always animate.
- **Selection**, like `GtkFlowBox` (its rules, ported from GTK 4.22): properties
  `selection-mode` (`GtkSelectionMode`, default single) and `activate-on-single-click`
  (default true); `selected_children`, `select_child`, `unselect_child`, `select_all`,
  `unselect_all`; signals `selected-children-changed`, `child-activated`; keybinding
  signals `move-cursor`, `toggle-cursor-child`, `activate-cursor-child`, `select-all`,
  `unselect-all` with `GtkFlowBox`'s bindings; on the item `is_selected()`, `index()`,
  `:selected`, the accessible `selected` state; `multiselectable` on the container in
  multiple mode. A click selects (Ctrl toggles, Shift extends, a tap on a touchscreen adds)
  or activates; arrows, Home/End, Page Up/Down move the cursor where the layout says (by
  default left/right through the order, up/down to the nearest child on screen). Focus coming
  into the container lands on the selected child. The selection belongs to the items: it
  survives moves, reordering, animations and right to left; a removed child leaves it
  (signalled).
- **Rubber band** (multiple mode): a drag that nothing else claims draws the stock
  `rubberband` CSS node and selects the children it touches when let go (Shift adds, Ctrl
  toggles, Escape cancels, wherever the focus is). By area, like `GtkGridView`, because in Masonry and Featured
  the child order doesn't run along the rows (`GtkFlowBox` selects an order range). While
  dragged, the children it would select are `:active` and the container has the
  `rubberband-active` class; past the view's edge it scrolls. It runs in the bubble phase:
  an app's own drag on the children (to reorder) claims first if it uses the capture phase
  or sits on the item, as in the demos.
- **List models.** `bind_model(model, create_widget_func)` like `GtkFlowBox::bind_model`
  (`unbind_model()`, `model()`): the function makes each item's widget (return an
  `AnimatedContainerItem` to set its span, or bind its properties). `items-changed` animates:
  new items grow in, removed ones fade out, and an item removed and added again in the same
  change, or in the same main loop turn (`GListStore` has no move), keeps its widget and
  moves, with its selection and focus. While bound, `append`, `insert`, `remove`,
  `move_to` and the other mutators refuse. Keyboard reordering still emits `reorder`: with
  a bound `GListStore` and no handler that takes it, the container moves the item in the
  store; with another model the app does. `request_reorder(widget, position)` sends an
  app's own drag the same way. There is no `GtkSelectionModel`: the selection stays on the
  items as in `GtkFlowBox` (see [research.md](../research.md) for why).
- **Filter and sort functions**, like `GtkFlowBox`: `set_filter_func`,
  `unset_filter_func`, `invalidate_filter`, `set_sort_func`, `unset_sort_func`,
  `invalidate_sort`, and `AnimatedContainerItem::changed()` to re-check one child. Children
  filtered out fade and shrink away (the removal animation) and grow back in; they keep
  their selection, as in `GtkFlowBox`, but keyboard navigation, `select_all`, the rubber
  band and the accessibility tree skip them (position in the set counts shown children).
  New children go where the sort puts them. While a sort is set, `move_to`, `move_after`,
  `set_order` and unhandled `reorder`s are refused. With a bound model both are ignored
  with a warning, as in `GtkFlowBox`: use `GtkFilterListModel` / `GtkSortListModel`.
- **Spacing and padding.** Spacing is the layout's (the tile layouts' `row-spacing` and
  `column-spacing` animate when they change). The padding around the children is CSS:
  `animatedcontainer { padding: 12px; }` at the lowest priority, so an app or theme sets its
  own.
- **Drag to reorder** (`reorderable`, default off: no stock container reorders by
  itself, so an app opts in): a drag on a child past the drag threshold lifts it (style
  class `dragging`, a bigger shadow), it follows the pointer, and when it hovers over another child it takes
  that place through `reorder`, so a relm4 factory, a bound `GListStore` (also under a
  `GtkFilterListModel` or a `GtkSortListModel` without a sorter) or the container moves
  it. Past the view's edge it scrolls; it mirrors for right to left; Escape (wherever the
  keyboard focus is in the window, as for a stock drag) puts the child back; the drop settles with the reorder spring. A drag from a gap still draws the
  rubber band. Touch: a swipe scrolls, a long press then drag reorders (the scrolled
  window gives the drag up after a long press). Drags between containers use GTK's drag
  and drop (`GtkDragSource` / `GtkDropTarget`) with `begin_drop` on the receiving
  container (`board`, `tabs`), or on a `ListAnimator` (below). A layout can have other children move with the dragged one
  as a **run** (`drag_companions`: a tab strip's joined tabs, its selected tabs, which the strip then puts where a browser would): they
  gather beside it, move and land as one block (a `reorder` per child, so a relm4 factory
  or a bound model follows), and Escape puts each back; dragged out, `drag-out` comes once
  and `drag_out_children` lists the run, and the receiving container takes several with
  `begin_drop_many` / `finish_drop_many(_with)`.
- **Moving between containers.** A child removed from one `AnimatedContainer` and added to
  another in the same main loop turn (`move_child_to`, or `remove` and `append`), or a model
  item moved from one bound model to another (the same object), flies from where it was
  drawn, keeping its speed, above both containers through the `TransitionLayer` above them.
  The speed is kept on screen: a receiver drawn at another scale (zoomed, in a `Scale`
  size-mode card) takes it into its own units.
  From a plain GTK container: `Departure::remember(&widget)` before removing it; for a
  widget the app or a relm4 factory makes anew: `insert_from` / `arrive_with` with a
  `Departure::capture`d one. Reduced motion crossfades, animations off jump, another window
  or a container shown only later fades in. The same works into and out of a stock list
  view run by a `ListAnimator` (below).
- **Expensive children.** `size-mode` `scale` lays a moving child out once at its final size
  and scales it into its box (`scale-fit`, `scale-xalign`, `scale-yalign`), per container or
  per item. While it is scaled it is drawn from a texture of its drawing (live text
  would have every glyph rasterized again at each scale), rendered again in the frame
  the drawing changes (with the Cairo renderer drawn live then, and rendered between
  frames when there is time before the next), and live again once it settles: as a
  layer on other platforms, its text is a little softer on the way and sharp at rest.
  `move-as-picture` draws it from a texture taken once (new content shows when it
  settles, or crossfades in).
- **Content that changes while a child moves** (`content-fade`, per container or per
  item; off by default): its old look fades into the new one over the move instead of
  jumping, like Compose's `sharedBounds` with its enter and exit fades. The modes are the
  container transform's (`ContentFade`: `in`, the new look above the old one, which stays
  whole beneath, Material's default; `out`; `cross`, both at once; `through`, one after
  the other). The old look is a texture of the child as it was last drawn (the drawing
  the container keeps, as for hiding), fitted into the moving box like the child itself
  (`scale-fit` and alignment; unscaled in `clip`), the new look the child as its size mode
  draws it now, so the two line up. What starts one:
  - a move that changes the child's size, in every size mode: from its look at the start
    to its look at the end (a card that shows more at a bigger span). `scale` and `clip`
    lay the child out at its final size from the start, so its new look would otherwise
    show at once, scaled or cut off; with `content-fade`, `clip` lays out a shrinking
    child at its final size from the start too (the old look fades out over it) instead
    of jumping to it when it settles;
  - with `move-as-picture`, new content while the child moves (GTK draws it anew): its
    picture fades into a new one. Changed again in the middle of that crossfade, it fades
    from what is drawn into the live child, which it stays until it settles (content that
    keeps changing, like a spinner, would need a new picture every frame; in `scale` the
    live child is drawn from a texture rendered again for each new drawing);
  - `crossfade_content(child)`, for content that changes at a moment the container can't
    see: at rest, or a card that switches to another look at a width while it reflows
    (it may call it from its own `size_allocate`; the frame that first draws the new look
    already crossfades). Without a mode set it fades in.
  The crossfade runs on the container's curve for fading (its change curve without
  overshoot) from the moment the content changed; a child that settles first keeps
  fading in place. A size change or new content in the middle of a crossfade starts a new
  one from the two looks as they were drawn, so nothing jumps. At reduced motion a child
  doesn't move (it crossfades from its old place, its old look with it), and
  `crossfade_content` still crossfades; with animations off the new look is there at
  once. A child out of sight, or never drawn, just shows its new look. The cost, in the
  tile demo's stress run (every card resizing or reflowing all the time): 6.83 against
  6.57 ms of CPU a frame (+4 %), a texture rendered for each crossfade that starts;
  nothing when off or at rest.

## Layouts

The container animates whatever its layout decides. The layout is a GObject,
`AnimatedLayoutManager` ([src/layout_manager.rs](../gtk-smth/src/layout_manager.rs)), an abstract class
like `GtkLayoutManager`: an app subclasses it, or uses a built-in one, and sets it with the
container's `layout` property (`.ui` files and bindings work, relm4 `#[watch]`es it).
Setting another layout animates every child from where it is to its new place, also in
the middle of another animation. A layout object serves one container at a time.

What a layout answers (all but `allocate` and `measure` have defaults):

| Virtual method | What for | Default |
|---|---|---|
| `request_mode` | height-for-width, width-for-height or constant | height-for-width |
| `measure(children, orientation, for_size)` | minimum and natural size, either direction | — |
| `allocate(children, width, height)` | an `Arrangement`: one `ChildPlacement` per child (a box, a `ChildTransform`, an opacity, a drawing order), an arrangement key (when it changes, a resize animates instead of snapping), and optionally a scroll direction to snap in | — |
| `navigate(cx, from, step)` | keyboard: the child left/right/up/down, start/end, a page back/forward | left/right through the order (mirrored right to left), up/down to the nearest child on screen, a page along the main direction |
| `orientation` | the main direction: paging, scroll-to-focus margins | vertical |
| `accessible_role`, `child_accessible_role` | the container's and the children's roles | `list`, `list-item` |
| `features` | `LayoutFeatures`: `SELECTION`, `RUBBERBAND`, `REORDER`, `SPANS`, `LIST_SEMANTICS` (positions in the set) | all |
| `mirrors_itself` | the layout handles right to left (otherwise the container mirrors it) | false |
| `scroll_margins` | room kept around a child scrolled into view | none |
| `attached(container)`, `detached(container)` | install and remove what the layout needs on its container: event controllers (pointer tracking, shortcuts), signal handlers | nothing |
| `hides_child(item)` | the layout hides this child (a collapsed group): it fades away and leaves the layout, keyboard navigation and the accessibility tree, like a filtered-out child | false |
| `child_accessible_role_for(item)` | a role per child (a group header among tabs is a button) | `child_accessible_role` |
| `enter_rect(rect)`, `exit_rect(rect)` | where a new child starts, where a removed child's picture goes (clipped to a box animating there) | grow down from no height; shrink and fade |
| `reorder_target(cx)` | where a dragged or keyboard-moved child goes (`ReorderContext`: every child, final boxes, a drag's drawn box and pointer or a keyboard step) | the child under the pointer (not the one just swapped with); a step where `navigate` goes |
| `drag_companions(cx)` | the children that move with the dragged or keyboard-moved one, as one run (including it, in order); `reorder_target` then answers for the run's place | none: it moves alone |
| `settle_order(items, fixed)` | the order the children have to be in, asked after the children or their order changed and before anything is measured, allocated or drawn (a tab strip keeps its joined tabs together). The container asks the order's owner through `reorder` in a tick before the frame's layout pass, so a bound model (or a handler that keeps the order) follows before anything is drawn; a change that comes in during a layout pass, or an owner that moves later, gets the order on screen at once and the owner asked (or waited for) in the next tick, its own order put back before its next change. With `fixed` (a sort function, or the owner refused) the layout adjusts its own state instead | keep the order |
| `drag_position(cx)` | where a dragged child is drawn: kept on an axis or in an area, `Out` (dragged out: the drag ends, the container emits `drag-out`), or `Refuse` (can't be dragged) | where the pointer puts it |
| `snapshot_below(cx, snapshot)` | decorations under the children at their drawn places (`DecorationContext`): separators, a group's colour | nothing |
| `scroll_animated` | scrolling a child into view animates | false |
| `accessible_positions(items)` | each child's position in the set and the set's size for screen readers, or none (a group header outside the set of tabs) | every shown child counts (`default_accessible_positions`) |
| `motion()` | the layout's own timing (`LayoutMotion`: curves for changes, reorders and scrolling), used while the container's `layout-motion` is on; setting a spring or timed curve on the container turns that off | none: the container's spring or timed curve |
| `children_mask(cx)` | a mask over the scrolling children (edge fades), with `DecorationContext::visible`, `scroll_area` and `scrolled_out` | none |

A `ChildPlacement` can be **sticky** (`with_sticky(Sticky::start(orientation, inset))`,
`Sticky::end`, `.within(from, to)`, `.covering(margin)`): like CSS `position: sticky`,
the child stays at least `inset` from the visible edge of the view while it scrolls (inside
`within`, measured inside the container's padding). Scrolling doesn't animate it; a change
of its place or stickiness does, without a jump. A covering sticky child hides what
scrolls under it (clipped, not clickable there, scrolled out from under it when focused,
and kept out of a drag's way through `ReorderContext::scroll_area`). Pinned tabs and
section headers use it. `Arrangement::follows_scroll` asks for a redraw while the view
scrolls. The container can also hold **overlays** (`add_overlay`), widgets above the
children placed over the uncovered visible area, like `GtkOverlay` (the tab strip's
edge indicators), and take a child dragged in from outside (`begin_drop`, `drop_motion`,
`finish_drop`, `cancel_drop`): its place opens and follows the pointer, then it shows or
closes again. With a bound model (or a relm4 factory) the app adds the dropped child
itself, `finish_drop_with(|position| ...)`, and the new child takes over the place.

`LayoutChildren` hands the layout the children that take space (shown, not filtered out),
in order: their sizes (never measured below their minimum in the other direction), their
items (span, `featured`, `is_selected()`), and `scroll_extent(orientation)`, how much a
scrolling view shows (the container measures again when that changes). A layout calls
`layout_changed()` when its own settings change, `features_changed()` when its features or
roles do. `ChildTransform` has translation, rotation, scale, skew, a 3D tilt
(`rotation_x`/`rotation_y` with `perspective`) and a pivot (`origin_x`/`origin_y`, the
middle by default); `ChildTransform::from_affine` takes any 2D matrix. Every channel is
sprung, and clicks, drop targets and the rubber band hit the child as drawn.

A layout of its own, in short (a full one is the ring in
[An app's own layout](#an-apps-own-layout)):

```rust
mod imp {
    #[derive(Default)]
    pub struct Diagonal;

    #[glib::object_subclass]
    impl ObjectSubclass for Diagonal {
        const NAME: &'static str = "MyDiagonal";
        type Type = super::Diagonal;
        type ParentType = AnimatedLayoutManager;
    }
    impl ObjectImpl for Diagonal {}

    impl AnimatedLayoutManagerImpl for Diagonal {
        fn request_mode(&self) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::ConstantSize
        }
        fn measure(&self, children: &LayoutChildren, _: gtk::Orientation, _: i32) -> (i32, i32) {
            let n = children.len() as i32;
            (100 + 40 * n, 100 + 40 * n)
        }
        fn allocate(&self, children: &LayoutChildren, _width: i32, _height: i32) -> Arrangement {
            Arrangement::new((0..children.len()).map(|k| {
                ChildPlacement::new(Rect::new(40.0 * k as f64, 40.0 * k as f64, 100.0, 100.0))
                    .with_transform(ChildTransform::rotated(5.0 * k as f64))
                    .with_opacity(1.0 - 0.1 * k as f64)
                    .with_z(-(k as i32)) // the first on top
            }).collect())
        }
        // No selection or spans; reordering only. Navigation and roles: the defaults.
        fn features(&self) -> LayoutFeatures {
            LayoutFeatures::REORDER
        }
    }
}

glib::wrapper! {
    pub struct Diagonal(ObjectSubclass<imp::Diagonal>) @extends AnimatedLayoutManager;
}

container.set_layout(glib::Object::new::<Diagonal>().upcast_ref::<AnimatedLayoutManager>());
```

(`set_layout` is the property setter, so it takes an `AnimatedLayoutManager`: pass
`layout.upcast_ref()`.)

### Built-in layouts

| Layout | What it does | Its settings |
|---|---|---|
| `GridLayout` | Cells in equal columns, all rows alike; children span cells (first fit) | `columns` (0: as many as fit, between `min-children-per-line` and `max-children-per-line`, like `GtkFlowBox`), `homogeneous` (no effect: rows are always alike), `row-spacing`, `column-spacing` |
| `ListLayout` | One child per row, full width; each row as tall as its child (`homogeneous`: all as tall as the tallest) | the same |
| `MasonryLayout` | Each child at its natural height in the shortest column (`homogeneous`: a packed grid) | the same |
| `FeaturedLayout` | Featured children large across the top, the rest in a grid below | the same |
| `FlowLayout` | `GtkFlowBox`'s allocation, ported line for line from GTK 4.22 ([src/flow.rs](../gtk-smth/src/flow.rs)): lines that each take their tallest child, aligned columns, horizontal or vertical, `halign`/`valign` of the container as item and line alignment; no spans | `orientation`, `homogeneous`, `min-children-per-line` (0), `max-children-per-line` (7), `row-spacing`, `column-spacing` (0), as `GtkFlowBox`; `children_per_line()` |
| `TabStripLayout` | A row of tabs, like `AdwTabBar`: tabs share the width between a minimum and a maximum (or by their natural widths), then the strip scrolls; pinned tabs (narrow, at the start); groups (`TabGroup`: a header, a colour line, collapse); closing with the pointer holds the widths until it leaves; drags stay on the row, change the strip only after 16 px of pointer motion, and join or leave groups as in Chrome (a header drags its whole group, collapsed while dragged); keyboard moves as Chrome's (only the active tab; at a group's edge it joins or leaves first); pinned tabs stay while the others scroll; edge fades; needs-attention marks and edge indicators; a live placeholder for a tab dragged in (`begin_drop`, several with `begin_drop_many`); joined tabs (`TabLink`: drawn and moved as one unit, kept whole: a change that would split one is put right before the strip is laid out, in a bound model too, so no frame shows it apart; coming apart with one tab left); a browser's multiple selection (active tab, selected set, anchor; a drag takes every selected tab, pinned or not and from any group, shown where they would land while held, and they land as in Chrome: pinned ones back with the pinned tabs, the others where dropped, joining or leaving groups); libadwaita's timing (200 ms `ease`, 250 ms reorders); libadwaita's shortcuts; roles `tab-list`, `tab`, headers `button` (positions count tabs only). See the module docs | `spacing` (6), `min-tab-width` (120), `max-tab-width` (220), `expand-tabs`, `homogeneous`, `enabled-shortcuts` (`TabStripShortcuts`: one flag per shortcut as `AdwTabViewShortcuts`, all on; `add_shortcuts`, `remove_shortcuts`), `shortcuts` (all on or off), read-only `resize-frozen` (drag out: the container's `can-drag-out`); read-only `active-tab`; per child `set_tab_pinned`, `set_tab_group`, `set_group_header`, `set_tab_content`, `set_tab_link`; `link_tabs`, `unlink_tabs`, `linked_tabs`, `selected_tabs`, `set_active_tab`; `begin_drop(_many)`, `finish_drop(_many)`, `finish_drop(_many)_with`, `cancel_drop`; signals `close-request`, `tab-link-changed`, `tab-group-changed`; style classes `tab-active`, `tab-selected`, `linked`, `linked-start`, `linked-end`, `linked-selected` |
| `PaneLayout` | Panes side by side, sharing the width; when the scrolling view is narrower than all of them at `min-pane-width`, a horizontal row of panes one view wide that snaps to a pane when scrolling stops. Roles `group`; reordering only | `min-pane-width` (320), `spacing` (12), read-only `narrow` |

The five tile layouts share `TileLayout` (`TileLayoutExt` has the setters, `columns_in_use()`
and `copy_settings_from()`); `TileLayoutKind::create()` makes one by kind. Grid keeps all rows
alike; for lines sized on their own, like `GtkFlowBox`, use Flow.

`PaneLayout` needs a view that scrolls sideways (a `GtkScrolledWindow` whose horizontal
policy isn't `never`); without one it asks for the width of the panes side by side, as
any container asks for what it needs. Focusing something in a pane scrolls the row to it.
The switch between side by side and the row animates (its arrangement key changes); a
plain window resize snaps, like every layout.

### An app's own layout

[`src/bin/tiles-prototype/radial.rs`](../demos/src/bin/tiles-prototype/radial.rs) is the ring in
`tiles-prototype`'s drop-down, written outside the library with nothing but the public
interface: the cards stand on a ring seen from slightly above, each tilted (in 3D) to face
the middle, smaller, fainter and further back the further they are from the front. The
selected card turns to the front, so clicking or the arrow keys turn the ring, and turning
again mid-turn retargets. It uses `measure`, `allocate` (box, transform with perspective,
opacity, drawing order), `features` (selection and reordering, no rubber band or spans)
and the default navigation and roles. `SMTH_LAYOUTS=<file.mp4>` (with `SMTH_CAPTURE`)
records the container going through every layout, the ring turning included.

### Accessibility when the layout changes

GTK fixes a widget's accessible role once assistive technology may have seen it. The
container and its items therefore get a new accessible object with the new roles when a
layout with other roles comes in (the old one leaves, the new one arrives; checked over
AT-SPI). Accessible properties an app set on the container or an item itself, like a
label, can't be carried over (GTK has no getter): set them again on
`notify::accessible-role`. `accessible_role()` reports the new role once a screen reader
has asked for the object.

### Code written against the prototype

The old names and how they map to the current API are in
[migrating-from-the-prototype.md](migrating-from-the-prototype.md).

## ListAnimator: a stock list view, animated

For long lists the widget stays a stock `GtkListView` or `GtkGridView`
([src/list_animator.rs](../gtk-smth/src/list_animator.rs)), so nothing of what GTK does
for lists is lost: widgets only for the rows near the view, recycled; scrolling;
selection with clicks, keys and the rubber band; sections; the accessibility tree.
`ListAnimator` sits around the scrolled window and makes model changes move, like
Android's `ItemAnimator` does for a `RecyclerView`:

- `set_child(scrolled_window)`, `set_list(list_view)`: the list view's model is wrapped
  in a pass-through `ListAnimatorModel` (list, selection and section model, with
  `n-items`, which the list view needs for each row's set size), so the animator hears
  of a change before the list view and notes where each item's row is drawn (and takes
  pictures of the rows). The factories must be
  `GtkSignalListItemFactory`s: their `bind`/`unbind` say which row shows which item.
- After the list view lays out again, each row whose item was drawn elsewhere glides
  there (a translation on GTK's own row widget, so its background, focus ring and click
  area move along); new rows fade in; removed rows fade out as pictures above the list;
  rows come into view from the edge they come from and leave as pictures; rows the list
  view creates while others move start mid-flight; a grid that changes its column count
  reflows.
- `set_spring`, `time-scale` (the demo's **Slow**), `is_animating`, `finish`. Reduced
  motion: fades only; animations off: nothing.
- **Items flying in and out.** An item removed from the list's model and inserted into a
  bound `AnimatedContainer`'s model or another `ListAnimator`'s list in the same main loop
  turn (the same object) flies from its row to its new place, and the other way round,
  drawn above both through the `TransitionLayer` above them; between two lists too. The
  row widget is the list view's and is recycled, so the departure comes from the
  animator: it notes one for every item it loses whose row is drawn, and
  `ListAnimator::departure(&item)` gives one for an item that appears somewhere else as
  a new object or widget (relm4's `TypedListView` wraps every value anew; a container
  the app fills itself: `insert_from` / `arrive_with`). Into a list, a departure is
  matched by the item: the same object, `Departure::expect(&item)` (a drop: a
  `Departure::from_bounds` where it was let go), or `ListAnimator::arrive_with(departure,
  || store.insert(..))` for the first item put in during it. The arriving row is the
  list view's own row widget, drawn in flight by the animator (put aside meanwhile, so
  nothing shows at its place), its whole allocation landing in the row's box (below for
  how it is sized on the way); it keeps its speed when it is sent on mid-flight. When its row isn't laid out
  (far down the list) or goes mid-flight (scrolled away, recycled), it flies to where the
  row is, over the list's edge, cut off by the list's visible part (as a shared element's
  `Resolve::Auto`), drawn from the picture of where it left or its row's last drawing;
  a row that turns up meanwhile is flown to. The other rows glide apart or close the gap
  as for any insert or removal. `accept-arrivals` off: it grows in as a new row while
  the place it left fades out its picture; `Departure::forget(&item)` opts one move out.
  Reduced motion: the row fades in, the place it left fades out; animations off: it is
  just there. Remove the item first, then insert it (as between containers).
- **How a row flying in is sized** (a card wide in a board column and narrow in the
  list, or the other way round), as a child moving between containers, with the same
  properties on the animator: `size-mode` (`set_size_mode`), `scale-fit`,
  `scale-xalign`, `scale-yalign`, `move-as-picture` and `content-fade`, one choice for
  all its rows. The default is today's `clip`:
  - `clip`: the row at the size the list view gives it, cut to the box growing or
    shrinking from where it left. Nothing is laid out again.
  - `reflow-all`: the row laid out at the box's size in every frame (text re-wraps as
    the card's width turns into the row's), never below its minimum size (cut to the box
    then); `reflow-width`: the box's width in 12 px steps, the row's height. The list
    view allocates its rows, but the row in flight is put aside, and the animator's
    allocation runs right after the list view's: it lays the row out again there. The
    list never sees that size: the room the row takes in the list is the list view's.
    When the list view lays its rows out again (scrolling), the row gets its own size back
    and the animator its in-between size in the same frame; landed, recycled or scrolled
    away mid-flight, it is at its own size again.
  - `scale`: laid out once at the row's size and fitted into the box (`scale-fit`,
    `FillWidth` by default; `scale-xalign` 0.5, mirrored right to left; `scale-yalign`
    0, the top), cut to the box where it sticks out. Scaled, the row is drawn from a
    texture of its drawing, rendered again in the frame it changes (as a container's
    child in `scale`), and live once it lands. With `move-as-picture` (in `scale` and
    `clip`) the row is drawn from a texture of it taken the first time it is drawn in
    flight. What changes in the row on the way shows when it lands, or with
    `content-fade` crossfades into a new texture (changed again in the middle of that:
    from what is drawn into the live row).
  - `content-fade` (`ContentFade`, none by default): the look the item had where it left
    (the card's picture, the other list's row, a drop's picture) fades into the row's on
    the way, fitted into the box as the row is (unscaled in `clip`, by the fit
    otherwise), on the animator's curve for fading; the flight lands when the crossfade
    is done. A drop's icon (`set_drop_icon`) fades with this mode (cross without one). A
    row sent on in the middle of the crossfade carries it on. The other way, out of a
    list into an `AnimatedContainer` with `content-fade`, the row's look fades into the
    child, which flies in its container's own size mode.
  A row without a row laid out (far down the list, scrolled away) is drawn from its
  picture: scaled by the fit in `scale`, stretched to the box otherwise. The cost, CPU a
  frame of the board's flights into its backlog: `clip` 2.57 ms, with `content-fade`
  2.60, `reflow-all` 2.80, `scale` 4.62 (the scaled live text), `scale` as a picture
  2.65 (this machine's headless session; see
  [findings](../findings.md#done-closed-from-the-to-do-list-on-2026-12-09)).
- **A drop with a live gap.** `begin_drop(&stand_in, x, y, hotspot)` / `drop_motion` /
  `cancel_drop` / `finish_drop_with`, as on a container: the stand-in is an item the
  list's factory binds, put into the pass-through model only (the app's model and
  selection never see it; selection, sections and the wrapped model's changes are mapped
  around it). The list view lays its row out (grids, sections, the end of the list,
  scrolling: GTK's own) and the animator keeps it empty: opacity 0, not targeted, hidden
  from screen readers, the list item not focusable, selectable or activatable. The rows
  around glide apart, the gap follows the pointer (by the middle of the box it holds:
  before a row is an earlier line, or the near half of the row's line) and closes on
  leave or cancel; GTK's list view scrolls near its edges during a drag and the gap
  follows. A sorted model puts the gap where the sorter would put the item (it doesn't
  follow the pointer), unless the app sorts by a rule of its own and says so
  (`set_drop_order(DropOrder::Pointer)`: the gap follows the pointer and the app gives
  the dropped item the sort key for its position, and the section `drop_section` says);
  where the pointer places it, the gap joins the section before it, or passes section
  headers like rows and opens a section of its own (`set_drop_sections`); a filter
  that refuses the stand-in means no gap. On the drop the item flies from where it was
  let go into the gap (drawn once; the rows don't move again). `begin_drop_many` /
  `finish_drop_many_with` for several; `set_drop_icon` when the drag icon isn't drawn
  like the row (it crossfades into the row as it lands).
  `set_stand_in_factory` (and `set_stand_in_header_factory` for a section's header)
  gives the gap's row a factory of the animator's own, so the list's factory never
  binds a stand-in: the list view's `factory` is then the animator's, handing every
  other row to the app's; the app's row widgets come back as they were when a row is
  recycled between the gap and an item. A signal factory or a `.ui` template
  (`GtkBuilderListItemFactory`, the `stand-in-factory` property).

A row whose widget the app hides is not animated: a stock list view keeps the row (the
item stays in the model and its selection; GTK lays the row out with no height, checked
with GTK 4.22). That isn't the stock way to hide an item from a list view: a filter
(`GtkFilterListModel`) is, and the animator already animates it as a removal.

What it can't do, the benchmark against the stock list view, and whether a virtualized
`AnimatedContainer` is still needed: [findings.md](../findings.md#findings-from-animating-a-stock-list-view-listanimator).
