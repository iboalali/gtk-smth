# Moving code from the prototype

How code written against the prototype crate (`gtk-smth-prototype`) maps to `gtk-smth`.
The container itself is described in [animated-container.md](animated-container.md).

## From the enum layouts to layout objects

| Before | Now |
|---|---|
| `layout-kind` property, `set_layout_kind(LayoutKind::Masonry)` | `layout` property: `container.set_layout(MasonryLayout::new().upcast_ref())`, or `TileLayoutKind::Masonry.create()` |
| `columns`, `min-children-per-line`, `max-children-per-line`, `homogeneous`, `row-spacing`, `column-spacing` on the container | the same properties on the tile layout (`TileLayoutExt`): `GridLayout::new().set_columns(3)`; for the current one, `container.layout().downcast::<TileLayout>()` |
| `container.columns_in_use()` | `tile_layout.columns_in_use()` |
| `.ui`: `<property name="layout-kind">masonry</property>` | `<property name="layout"><object class="ProtoMasonryLayout">…</object></property>` (now `SmthMasonryLayout`, see the next section) |
| Switching kinds and keeping `columns` and spacing | one layout object per kind, settings bound or copied (`copy_settings_from`), or keep one object and only change its settings |
| relm4: `#[watch] set_layout_kind: model.kind`, `#[watch] set_columns: model.columns` | `#[watch] set_layout: model.layout()`, where `layout()` returns the current layout object with its settings applied (see `tiles-relm4`) |
| `animated_layout::Rect` | still there (now `gtk_smth::Rect`) |

Nothing else changed: springs, retargeting, size modes, removal, selection, rubber band,
keyboard, drag, scroll-to-focus, model binding, filter and sort, right to left and hidden
children work as before with every layout, as far as its features allow.

## From the prototype to the library (0.1.0)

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
