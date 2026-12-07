# AnimatedContainer, layouts and ListAnimator

What `AnimatedContainer` does like a stock GTK container, the layout interface and the
built-in layouts, `ListAnimator` for stock list views, and how to move code from older
versions. The API docs (`cargo doc -p gtk-smth --features relm4 --open`) have every item.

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
  `scale-xalign`, `scale-yalign`, `move-as-picture`; on each item
  `column-span`, `row-span`, `featured`, and `size-mode`, `scale-fit`, `move-as-picture`
  (each with a `*-set` flag) to move differently from its siblings. The layout's own settings (`columns`, spacing,
  ...) are properties of the layout object. In a `.ui` file a plain `<child>` is wrapped;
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
  `child-activated`. Alt+Shift+arrows, Home and End emit `reorder(item, position) -> bool`: return true when
  the app moved the child in its own model (the demos do), otherwise the container moves
  it. The new position is announced (GTK ≥ 4.14) and scrolled into view.
- **Scrolling to focus.** When an item (or something in it) gets focus, the nearest
  scrollable ancestor scrolls to the item's final place, so this also works while it moves.
  A `GtkViewport` with `scroll-to-focus` off is respected.
- **Removal.** `remove` unparents the child at once, as stock containers do, so it can go
  elsewhere straight away; a picture of it fades and shrinks out while the others close
  the gap. Adding the same widget back mid-fade continues from the picture's state.
- **Hidden children** take no space and leave the accessibility tree; showing one grows it
  in like a new child.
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
  toggles, Escape cancels). By area, like `GtkGridView`, because in Masonry and Featured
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
  itself, so an app opts in): a drag on a child past the drag threshold lifts it (style class `dragging`, a
  bigger shadow), it follows the pointer, and when it hovers over another child it takes
  that place through `reorder`, so a relm4 factory, a bound `GListStore` (also under a
  `GtkFilterListModel` or a `GtkSortListModel` without a sorter) or the container moves
  it. Past the view's edge it scrolls; it mirrors for right to left; Escape puts the
  child back; the drop settles with the reorder spring. A drag from a gap still draws the
  rubber band. Touch: a swipe scrolls, a long press then drag reorders (the scrolled
  window gives the drag up after a long press). Drags between containers use GTK's drag
  and drop (`GtkDragSource` / `GtkDropTarget`) with `begin_drop` on the receiving
  container (`board`, `tabs`).
- **Moving between containers.** A child removed from one `AnimatedContainer` and added to
  another in the same main loop turn (`move_child_to`, or `remove` and `append`), or a model
  item moved from one bound model to another (the same object), flies from where it was
  drawn, keeping its speed, above both containers through the `TransitionLayer` above them.
  From a plain GTK container: `Departure::remember(&widget)` before removing it; for a
  widget the app or a relm4 factory makes anew: `insert_from` / `arrive_with` with a
  `Departure::capture`d one. Reduced motion crossfades, animations off jump, another window
  or a container shown only later fades in.
- **Expensive children.** `size-mode` `scale` lays a moving child out once at its final size
  and scales it into its box (`scale-fit`, `scale-xalign`, `scale-yalign`), per container or
  per item; `move-as-picture` draws it as a texture while it moves.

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

A layout of its own, in short (the full one is the ring, further down):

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
| `TabStripLayout` | A row of tabs, like `AdwTabBar`: tabs share the width between a minimum and a maximum (or by their natural widths), then the strip scrolls; pinned tabs (narrow, at the start); groups (`TabGroup`: a header, a colour line, collapse); closing with the pointer holds the widths until it leaves; drags stay on the row and pass groups as a whole; pinned tabs stay while the others scroll; edge fades; needs-attention marks and edge indicators; a live placeholder for a tab dragged in (`begin_drop`); libadwaita's timing (200 ms `ease`, 250 ms reorders); libadwaita's shortcuts; roles `tab-list`, `tab`, headers `button` (positions count tabs only). See the module docs | `spacing` (6), `min-tab-width` (120), `max-tab-width` (220), `expand-tabs`, `homogeneous`, `enabled-shortcuts` (`TabStripShortcuts`: one flag per shortcut as `AdwTabViewShortcuts`, all on; `add_shortcuts`, `remove_shortcuts`), `shortcuts` (all on or off), read-only `resize-frozen` (drag out: the container's `can-drag-out`); per child `set_tab_pinned`, `set_tab_group`, `set_group_header`, `set_tab_content`; `begin_drop`, `finish_drop`, `finish_drop_with`, `cancel_drop`; signal `close-request` |
| `PaneLayout` | Panes side by side, sharing the width; when the scrolling view is narrower than all of them at `min-pane-width`, a horizontal row of panes one view wide that snaps to a pane when scrolling stops. Roles `group`; reordering only | `min-pane-width` (320), `spacing` (12), read-only `narrow` |

The five tile layouts share `TileLayout` (`TileLayoutExt` has the setters, `columns_in_use()`
and `copy_settings_from()`); `TileLayoutKind::create()` makes one by kind. Grid keeps all rows
alike, as it always did, and Flow is there for lines sized on their own: that settles the
old open question of a non-homogeneous Grid.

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

### Moving existing code over

| Before | Now |
|---|---|
| `layout-kind` property, `set_layout_kind(LayoutKind::Masonry)` | `layout` property: `container.set_layout(MasonryLayout::new().upcast_ref())`, or `TileLayoutKind::Masonry.create()` |
| `columns`, `min-children-per-line`, `max-children-per-line`, `homogeneous`, `row-spacing`, `column-spacing` on the container | the same properties on the tile layout (`TileLayoutExt`): `GridLayout::new().set_columns(3)`; for the current one, `container.layout().downcast::<TileLayout>()` |
| `container.columns_in_use()` | `tile_layout.columns_in_use()` |
| `.ui`: `<property name="layout-kind">masonry</property>` | `<property name="layout"><object class="ProtoMasonryLayout">…</object></property>` (now `SmthMasonryLayout`, see below) |
| Switching kinds and keeping `columns` and spacing | one layout object per kind, settings bound or copied (`copy_settings_from`), or keep one object and only change its settings |
| relm4: `#[watch] set_layout_kind: model.kind`, `#[watch] set_columns: model.columns` | `#[watch] set_layout: model.layout()`, where `layout()` returns the current layout object with its settings applied (see `tiles-relm4`) |
| `animated_layout::Rect` | still there (now `gtk_smth::Rect`) |

Nothing else changed: springs, retargeting, size modes, removal, selection, rubber band,
keyboard, drag, scroll-to-focus, model binding, filter and sort, right to left and hidden
children work as before with every layout, as far as its features allow.

### Moving to the library (0.1.0)

The prototype crate (`gtk-smth-prototype`, `prototype/`) became the library `gtk-smth`
and these demos. Behaviour is the same; names changed:

| Prototype | gtk-smth 0.1.0 |
|---|---|
| `gtk_smth_prototype::animated_layout::AnimatedLayout`, `...::AnimatedLayoutItem` | `gtk_smth::AnimatedContainer`, `gtk_smth::AnimatedContainerItem` |
| other paths (`layout_manager::`, `tile_layouts::`, `pane_layout::`, `layouts::`, `fast_label::`) | the crate root: `gtk_smth::GridLayout`, `gtk_smth::Arrangement`, ...; extension traits in `gtk_smth::prelude`, subclassing traits in `gtk_smth::subclass::prelude`, springs in `gtk_smth::spring` |
| `LayoutKind` | `TileLayoutKind` |
| `ChildLayout` (alias of `layouts::Item`) | `ChildLayout`, a struct of its own |
| GTypes `ProtoAnimatedLayout`, `ProtoAnimatedLayoutItem`, `ProtoAnimatedLayoutManager`, `ProtoTileLayout`, `ProtoGridLayout`, `ProtoListLayout`, `ProtoMasonryLayout`, `ProtoFeaturedLayout`, `ProtoFlowLayout`, `ProtoPaneLayout`, `ProtoFastLabel` (in `.ui` files) | `SmthAnimatedContainer`, `SmthAnimatedContainerItem`, `SmthAnimatedLayoutManager`, `SmthTileLayout`, `SmthGridLayout`, `SmthListLayout`, `SmthMasonryLayout`, `SmthFeaturedLayout`, `SmthFlowLayout`, `SmthPaneLayout`, `SmthFastLabel` |
| enums and flags `ProtoAnimatedLayoutSizeMode`, `ProtoLayoutKind`, `ProtoLayoutFeatures` | `SmthAnimatedContainerSizeMode`, `SmthTileLayoutKind`, `SmthLayoutFeatures` |
| CSS nodes `animatedlayout`, `animatedlayoutitem` | `animatedcontainer`, `animatedcontaineritem` |
| log domain `AnimatedLayout` | `AnimatedContainer` |
| relm4 support always built | the `relm4` cargo feature |
| calling each type's `static_type()` before GtkBuilder | `gtk_smth::init()` |
| `AnimatedLayout::script_*`, `child_at_slot`, `n_fading`, `avg_snapshot_ms` | still there for the demos and tests, hidden from the docs, not part of the API |
| `layouts::{compute, Config, PADDING, SPACING, ROW_HEIGHT}`, the flow and pane arithmetic | private (the libadwaita demo and the tests use `gtk_smth::__private`) |
| animations off only with `gtk-enable-animations` | also with `gtk-interface-reduced-motion` set to reduce (GTK ≥ 4.20): children go straight to their places |


## ListAnimator: a stock list view, animated

For long lists the widget stays a stock `GtkListView` or `GtkGridView`
([src/list_animator.rs](../gtk-smth/src/list_animator.rs)), so nothing of what GTK does
for lists is lost: widgets only for the rows near the view, recycled; scrolling;
selection with clicks, keys and the rubber band; sections; the accessibility tree.
`ListAnimator` sits around the scrolled window and makes model changes move, like
Android's `ItemAnimator` does for a `RecyclerView`:

- `set_child(scrolled_window)`, `set_list(list_view)`: the list view's model is wrapped
  in a pass-through `ListAnimatorModel` (list, selection and section model), so the
  animator hears of a change before the list view and notes where each item's row is
  drawn (and takes pictures of the rows). The factories must be
  `GtkSignalListItemFactory`s: their `bind`/`unbind` say which row shows which item.
- After the list view lays out again, each row whose item was drawn elsewhere glides
  there (a translation on GTK's own row widget, so its background, focus ring and click
  area move along); new rows fade in; removed rows fade out as pictures above the list;
  rows come into view from the edge they come from and leave as pictures; rows the list
  view creates while others move start mid-flight; a grid that changes its column count
  reflows.
- `set_spring`, `time-scale` (the demo's **Slow**), `is_animating`, `finish`. Reduced
  motion: fades only; animations off: nothing.

What it can't do, the benchmark against the stock list view, and whether a virtualized
`AnimatedContainer` is still needed: [findings.md](../findings.md#findings-from-animating-a-stock-list-view-listanimator).
