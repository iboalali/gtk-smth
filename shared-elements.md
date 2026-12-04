# Shared element transitions: research notes

Research from 2026-12-02 on Android Views, Jetpack Compose, and GTK 4.22 / libadwaita 1.9
(read from source: AOSP main, androidx-main, MDC, GTK gtk-4-22 0d41402, libadwaita-1-9 bc155fc).
This is research; the design built on it is [shared-element-design.md](shared-element-design.md).

## Android View system
- Transition framework: capture start values -> app mutates tree -> capture end values on next pre-draw -> createAnimator. Views paired by transitionName first, then instance/id. Start and end can be different objects.
- ChangeBounds animates the real frame (setLeftTopRightBottom) with parent.suppressLayout; children not re-laid out. ChangeTransform animates the RenderNode animation matrix; reparent via GhostView.
- GhostView: draws the real view's live display list in the root overlay, hides the original without moving it in the tree. Not a bitmap.
- ChangeImageTransform lerps the image matrix (centerCrop -> fitCenter without jump). ChangeClipBounds animates clip rect.
- Activities: only screen-space bounds, elevation, scaleType/matrix and a snapshot cross over. The destination's real views are forced into start geometry, then normal transitions animate to the real layout. Bitmap snapshot used only for rejected elements. Source keeps its elements visible >= 2 frames after the destination starts (double buffering) to avoid a gap.
- postponeEnterTransition/startPostponed for async content; fragments have a timeout overload, activities don't (can freeze).
- Fragments: both views in one container; incoming views temporarily renamed to outgoing names so one transition pairs them.
- Interruption: pause running, capture in-flight state as new start, cancel conflicting animators -> no jump, but velocity is lost.
- Seeking (predictive back): AndroidX only, API 34, opt-in per transition; ChangeTransform and MaterialContainerTransform can't seek -> fragmented support.
- MaterialContainerTransform: one drawable in an overlay draws both live views (alpha 0 on the originals) under a lerped rounded-rect union mask, with scrim (0x52000000), elevation shadow, container colour. Fade modes IN/OUT/CROSS/THROUGH (0.35 threshold), fit modes WIDTH/HEIGHT/AUTO, separate progress ranges for fade/scale/mask/shape (enter fade 0–0.25, shape 0–0.75).

## Jetpack Compose
- Stable since 1.10 (Dec 2025). SharedTransitionLayout/Scope holds a key -> SharedElement registry; one entry per call site. Matching is deferred to the lookahead layout pass so a hide in one place and a show elsewhere aren't seen as "no match".
- sharedElement: only the incoming content is drawn, re-measured to animated size. sharedBounds: both contents drawn with enter/exit fades; resizeMode default scaleToBounds(FillWidth, Center) (lay out once at final size, scale graphically) vs RemeasureToBounds.
- Target bounds from lookahead; initial bounds = real on-screen bounds of the previous target -> continuous interruption. Scroll offset tracked separately (added, doesn't restart).
- Bounds animation is a deferred animation on the parent AnimatedContent/Nav transition -> one clock; seeking for predictive back via SeekableTransitionState; bounds are a pure function of progress while seeking.
- Retarget keeps value and velocity, reuses the spring; BoundsTransform only consulted at first start. Default spring stiffness 400, damping 1, 1 px threshold.
- Overlay: content recorded into a GraphicsLayer, drawn at the scope root sorted by zIndex with clip path (ParentClip / OverlayClip(shape)); layers created lazily to avoid one-frame flicker. renderInSharedTransitionScopeOverlay lifts bars/FABs.
- placeholderSize ContentSize (parent doesn't move) vs AnimatedSize (relayout every frame, costly). skipToLookaheadSize to avoid text reflow.
- Text: sharedBounds + scaleToBounds, no reflow. Images: ContentScale and shape morph not animated; use same cache key for placeholder.
- Lists: key includes id; if target disposed mid-flight, cancel unless alternativeTargetBounds given.
- Limits: no cross-window/dialog, overlay draws above everything, z-sort doesn't keep parent/child order, matrix transforms in lookahead coords unsupported.

## GTK 4.22 / libadwaita 1.9
- compute_bounds = border box (no shadow/margins). Before first allocation returns 0x0 or stale with TRUE (silent). AdwNavigationPage::showing fires before the new page is allocated; tick callbacks run before layout. Reliable place to measure: snapshot of a wrapper above the view (after layout, same frame). Moving page's slide is an allocation transform, so measured bounds include it.
- GtkWidgetPaintable = widget's last render node, lags one frame, empty when unmapped or opacity 0 (take current_image() before hiding), clips to border box (loses shadow). snapshot_child only for own children. Render nodes reusable for free; render_texture costs GPU offscreen.
- Clips: AdwNavigationView, AdwToolbarView, AdwBreakpointBin, ScrolledWindow are overflow HIDDEN; overlay layer must be an ancestor outside them: a wrapper whose snapshot draws child then the flying element (AdwTabOverview pattern) or GtkOverlay with can-target=false.
- AdwNavigationView: private spring (damping 1, stiffness 1000) drives progress; swipe via private AdwSwipeTracker; no public progress, no external driving, no postpone. animate-transitions=FALSE makes push/pop instant but gestures still animate. Workaround to follow swipe: read moving page transform in our snapshot. Or own transitions + own swipe (can-pop=false).
- AdwSpringAnimation: initial-velocity, readable velocity, calculate_value/velocity pure functions; retarget manually (set from/to/velocity, play()). AdwAnimation auto-skips when unmapped.
- Reduced motion: GtkSettings gtk-interface-reduced-motion (new in 4.22, portal-fed) -> crossfade instead; gtk-enable-animations=FALSE -> finish instantly. Overlay drawn only in snapshot has no a11y node (good).
- Prior art: AdwTabOverview (tab thumbnail <-> full view): recomputes bounds every frame, snapshots live content under translate+scale+rounded clip, hides real thumbnail with opacity, draws by hand because widgets have integer sizes. gtk-smth removal ghost uses WidgetPaintable::current_image() and allocation transforms.

## Best ideas (combined, first pass)
- Scope widget above the page container: key registry, overlay drawn in its snapshot, measuring there.
- Defer matching until both sides exist; animate the real destination (live), keep snapshots only for unmatched/outgoing.
- Start from real on-screen bounds, carry velocity on retarget (better than Android Views).
- Drive bounds from one progress so the swipe-back gesture can seek it.
- Two modes: element (incoming only) and bounds/container (both, crossfade, MCT-style fade/fit modes, rounded-rect mask, scrim, shadow).
- Scale-to-bounds by default (no text reflow); relayout only on request (our Pango work makes ReflowWidth cheap).
- Postpone with timeout; remap hook for lists; cancel/fallback bounds if the target disappears.
- Honour reduced motion (crossfade) and enable-animations.

## Pitfalls
- Measuring before allocation (silent 0x0/stale). Paintable empty after opacity 0. Hiding source before destination's first frame (1-frame gap). Postpone without timeout. Non-seekable by default. Relayout every frame by default. Ignoring parent transforms. AdwNavigationView internals may change; AdwNavigationSplitView reparents pages when collapsed.
