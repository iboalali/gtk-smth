//! Frame statistics measured the same way for every demo, from the frame clock: frames
//! drawn while animating, frames missed, and how long each frame took (wall clock) from
//! the start of the update phase (animation callbacks) to the end of painting.
//!
//! It also counts the CPU time the GTK thread spent in those frames: unlike wall-clock
//! time, that barely changes when other programs compete for the CPU, so it compares runs
//! on a busy machine. The CPU time is split by frame clock phase (update, layout, paint),
//! and with a [`FrameStats::meter`] around the window's content the paint phase is split
//! again into building the render nodes (snapshot) and rendering them (GSK, the rest).
//!
//! Drawn frames are not the same as frames on screen: the display shows at most one frame
//! per refresh (60 Hz here), and the compositor may skip one. The stats read the frame
//! clock's timings and count the frames that were presented, and the refreshes in between
//! that showed no new frame.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;
use std::time::Instant;

use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

#[derive(Default, Clone, Copy, Debug)]
pub struct Stats {
    /// Frames drawn while active.
    pub frames: u64,
    /// Frame clock intervals missed between drawn frames.
    pub dropped: u64,
    pub fps: f64,
    pub work_us: u64,
    /// CPU time of the GTK thread inside frames.
    pub cpu_us: u64,
    /// CPU time per frame clock phase: update (tick callbacks), layout (measure and
    /// allocate), paint (snapshot and rendering).
    pub update_us: u64,
    pub layout_us: u64,
    pub paint_us: u64,
    /// CPU time spent building render nodes, if a meter is attached; part of `paint_us`.
    pub snapshot_us: u64,
    /// Drawn frames whose timings came back from the compositor.
    pub reported: u64,
    /// Of those, the frames the compositor presented.
    pub presented: u64,
    /// Refreshes between two presented frames that showed no new frame.
    pub missed_refreshes: u64,
    /// Time from the first to the last presented frame of each run of frames, in µs.
    pub presented_span_us: u64,
    /// Number of intervals in `presented_span_us`.
    pub presented_intervals: u64,
}

impl Stats {
    fn per_frame(&self, us: u64) -> f64 {
        if self.frames == 0 { 0.0 } else { us as f64 / self.frames as f64 / 1000.0 }
    }

    pub fn avg_work_ms(&self) -> f64 {
        self.per_frame(self.work_us)
    }

    pub fn avg_cpu_ms(&self) -> f64 {
        self.per_frame(self.cpu_us)
    }

    /// Frames on screen per second while animating: the intervals between presented
    /// frames drawn one after the other, over the time they span. `None` when no two
    /// presented frames followed each other (a very slow run that draws one frame per
    /// animation), since there is no interval to measure a rate from.
    ///
    /// It is not presented frames over the whole benchmark: the benchmarks pause between
    /// animations, and that time would count as frames not shown.
    pub fn presented_fps(&self) -> Option<f64> {
        (self.presented_intervals > 0 && self.presented_span_us > 0)
            .then(|| self.presented_intervals as f64 * 1e6 / self.presented_span_us as f64)
    }

    pub fn summary(&self) -> String {
        format!(
            "{:.0} fps · {} animated frames · {} dropped · {:.2} ms/frame · cpu {:.2} ms/frame",
            self.fps,
            self.frames,
            self.dropped,
            self.avg_work_ms(),
            self.avg_cpu_ms()
        )
    }

    /// Frames on screen: presented of drawn, the rate on screen and refreshes without a
    /// new frame.
    pub fn presented_summary(&self) -> String {
        format!(
            "presented {} of {} reported frames · {} fps on screen · {} refreshes without a new frame",
            self.presented,
            self.reported,
            self.presented_fps().map_or_else(|| "n/a".to_owned(), |fps| format!("{fps:.1}")),
            self.missed_refreshes
        )
    }

    /// CPU ms per frame by phase.
    pub fn phases_summary(&self) -> String {
        let mut s = format!(
            "cpu per frame: update {:.2} · layout {:.2} · paint {:.2}",
            self.per_frame(self.update_us),
            self.per_frame(self.layout_us),
            self.per_frame(self.paint_us)
        );
        if self.snapshot_us > 0 {
            s.push_str(&format!(
                " (snapshot {:.2} · render {:.2})",
                self.per_frame(self.snapshot_us),
                self.per_frame(self.paint_us.saturating_sub(self.snapshot_us))
            ));
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_consecutive_presented_frames_is_not_zero_fps() {
        // Eight frames presented, none right after another: no rate, not 0.0.
        let s = Stats { frames: 8, reported: 8, presented: 8, ..Stats::default() };
        assert_eq!(s.presented_fps(), None);
        assert!(s.presented_summary().contains("· n/a fps on screen ·"), "{}", s.presented_summary());
        assert_eq!(Stats::default().presented_fps(), None);
    }

    #[test]
    fn presented_fps_is_intervals_over_their_span() {
        let s = Stats { presented: 61, presented_intervals: 60, presented_span_us: 1_000_000, ..Stats::default() };
        assert_eq!(s.presented_fps(), Some(60.0));
        assert!(s.presented_summary().contains("· 60.0 fps on screen ·"));
    }

    #[test]
    fn pause_between_bursts_is_not_missed_refreshes() {
        let mut s = Stats::default();
        let mut p = PresentedFrames::default();
        for (burst, at) in [(1, 1_000_000), (1, 1_016_667), (1, 1_033_333), (2, 1_420_000), (2, 1_436_667)] {
            p.add(&mut s, burst, at, 16_667);
        }
        assert_eq!((s.presented, s.presented_intervals, s.missed_refreshes), (5, 3, 0));
        assert_eq!(s.presented_fps().map(f64::round), Some(60.0));
    }

    #[test]
    fn late_frame_within_a_burst_is_missed_refreshes() {
        let mut s = Stats::default();
        let mut p = PresentedFrames::default();
        // The third frame isn't presented, the fourth comes three refreshes after the second.
        for at in [1_000_000, 1_016_667, 0, 1_066_667, 1_083_333] {
            p.add(&mut s, 1, at, 16_667);
        }
        assert_eq!((s.reported, s.presented, s.presented_intervals, s.missed_refreshes), (5, 4, 3, 2));
        assert_eq!(s.presented_span_us, 83_333);
    }
}

/// CPU time this thread has run, in µs.
pub fn thread_cpu_us() -> u64 {
    let mut ts = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: `ts` is a valid timespec to write to.
    if unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut ts) } != 0 {
        return 0;
    }
    ts.tv_sec as u64 * 1_000_000 + ts.tv_nsec as u64 / 1000
}

/// Where the current frame is, for splitting its CPU time by phase.
#[derive(Clone, Copy)]
struct FrameMarks {
    start: Instant,
    cpu_start: u64,
    /// CPU time at the end of the last phase seen.
    cpu_mark: u64,
    /// The frame counts in the stats (else it is only logged).
    active: bool,
    /// CPU time of this frame by phase (update, layout, paint).
    phases: [u64; 3],
    frame_time: i64,
}

/// One frame of a frame log ([`FrameStats::log_frames`]): what the log's label said
/// after it was painted, its time on the frame clock, and its CPU time by phase (µs).
#[derive(Clone, Debug)]
pub struct FrameRecord {
    pub label: String,
    pub frame_time: i64,
    pub update_us: u64,
    pub layout_us: u64,
    pub paint_us: u64,
    /// CPU time building render nodes (part of `paint_us`), with a meter.
    pub snapshot_us: u64,
    /// Wall-clock time from the start of the update phase to the end of painting.
    pub wall_us: u64,
}

impl FrameRecord {
    pub fn cpu_us(&self) -> u64 {
        self.update_us + self.layout_us + self.paint_us
    }
}

/// The frames a frame log keeps, and what labels them (`None`: not kept).
type FrameLog = (Box<dyn Fn() -> Option<String>>, Vec<FrameRecord>);

/// Counts reported frames into the presented-frame stats.
#[derive(Default, Clone, Copy)]
struct PresentedFrames {
    /// The last presented frame: its burst and presentation time.
    last: Option<(u64, i64)>,
}

impl PresentedFrames {
    /// A reported frame of `burst`, presented at `presented` (0 if it wasn't).
    ///
    /// Only frames of the same burst are compared: the frame clock idles between
    /// animations without advancing its counter, so a pause would otherwise count as
    /// missed refreshes.
    fn add(&mut self, s: &mut Stats, burst: u64, presented: i64, refresh_interval: i64) {
        s.reported += 1;
        if presented == 0 {
            return;
        }
        s.presented += 1;
        if let Some((last_burst, last_time)) = self.last
            && last_burst == burst
            && presented > last_time
        {
            let interval = if refresh_interval > 0 { refresh_interval as f64 } else { 16_667.0 };
            let gap = (presented - last_time) as f64;
            s.missed_refreshes += ((gap / interval).round() as u64).saturating_sub(1);
            s.presented_span_us += (presented - last_time) as u64;
            s.presented_intervals += 1;
        }
        self.last = Some((burst, presented));
    }
}

pub struct FrameStats {
    stats: Cell<Stats>,
    frame: Cell<Option<FrameMarks>>,
    last_frame_time: Cell<Option<i64>>,
    /// Number of the current run of active frames.
    burst: Cell<u64>,
    /// Burst and frame counter of measured frames whose timings aren't complete yet.
    pending: RefCell<VecDeque<(u64, i64)>>,
    presented: Cell<PresentedFrames>,
    /// Snapshot CPU time from the meter, added to the frame being painted.
    snapshot_us: Rc<Cell<u64>>,
    /// Render nodes the meter keeps for [`render_profile`](crate::render_profile).
    samples: Rc<NodeSamples>,
    log: RefCell<Option<FrameLog>>,
    /// Wall-clock and CPU time of each measured frame (µs), for the tail.
    times: RefCell<Vec<(u64, u64)>>,
}

/// Every `every`th frame's render nodes, up to `limit`; off while `every` is 0.
#[derive(Default)]
struct NodeSamples {
    every: Cell<u32>,
    limit: Cell<usize>,
    seen: Cell<u32>,
    nodes: RefCell<Vec<gtk::gsk::RenderNode>>,
    /// Only frames for which this says yes are counted and kept (all without one).
    when: RefCell<Option<Box<dyn Fn() -> bool>>>,
}

impl FrameStats {
    /// Start measuring frames of `widget`'s window while `active()` returns true.
    pub fn attach(widget: &impl IsA<gtk::Widget>, active: impl Fn() -> bool + 'static) -> Rc<Self> {
        let this = Rc::new(Self {
            stats: Cell::default(),
            frame: Cell::new(None),
            last_frame_time: Cell::new(None),
            burst: Cell::new(0),
            pending: RefCell::default(),
            presented: Cell::default(),
            snapshot_us: Rc::default(),
            samples: Rc::default(),
            log: RefCell::default(),
            times: RefCell::default(),
        });
        let active = Rc::new(active);
        let weak = Rc::downgrade(&this);
        widget.connect_realize(move |widget| {
            let Some(clock) = widget.frame_clock() else { return };
            let (w, a) = (weak.clone(), active.clone());
            clock.connect_update(move |clock| {
                let Some(this) = w.upgrade() else { return };
                let active = a();
                let cpu = thread_cpu_us();
                let frame_time = clock.frame_time();
                let marks = FrameMarks { start: Instant::now(), cpu_start: cpu, cpu_mark: cpu, active, phases: [0; 3], frame_time };
                if !active {
                    this.last_frame_time.set(None);
                    this.frame.set(this.log.borrow().is_some().then_some(marks));
                    return;
                }
                if this.last_frame_time.get().is_none() {
                    this.burst.set(this.burst.get() + 1);
                }
                this.frame.set(Some(marks));
                this.snapshot_us.set(0);
                let mut s = this.stats.get();
                if let Some(last) = this.last_frame_time.get() {
                    let dt = (frame_time - last).max(0) as f64;
                    let (interval, _) = clock.refresh_info(frame_time);
                    let expected = if interval > 0 { interval as f64 } else { 16_667.0 };
                    if dt > expected * 1.5 {
                        s.dropped += ((dt / expected).round() as u64).saturating_sub(1);
                    }
                }
                s.fps = clock.fps();
                this.stats.set(s);
                this.last_frame_time.set(Some(frame_time));
            });
            // The phases' own handlers (GTK's tick callbacks, layout, rendering) run
            // before these, which run after every other handler of the signal.
            for (signal, phase) in [("update", 0_usize), ("layout", 1), ("paint", 2)] {
                let w = weak.clone();
                clock.connect_closure(
                    signal,
                    true,
                    glib::closure_local!(move |_: gtk::gdk::FrameClock| {
                        let Some(this) = w.upgrade() else { return };
                        let Some(mut marks) = this.frame.get() else { return };
                        let cpu = thread_cpu_us();
                        let spent = cpu.saturating_sub(marks.cpu_mark);
                        marks.cpu_mark = cpu;
                        marks.phases[phase] += spent;
                        this.frame.set(Some(marks));
                        if !marks.active {
                            return;
                        }
                        let mut s = this.stats.get();
                        match phase {
                            0 => s.update_us += spent,
                            1 => s.layout_us += spent,
                            _ => s.paint_us += spent,
                        }
                        this.stats.set(s);
                    }),
                );
            }
            let w = weak.clone();
            clock.connect_after_paint(move |clock| {
                let Some(this) = w.upgrade() else { return };
                let marks = this.frame.take();
                if let Some(marks) = marks
                    && let Some((label, frames)) = &mut *this.log.borrow_mut()
                    && let Some(label) = label()
                {
                    let [update_us, layout_us, paint_us] = marks.phases;
                    let wall_us = marks.start.elapsed().as_micros() as u64;
                    frames.push(FrameRecord { label, frame_time: marks.frame_time, update_us, layout_us, paint_us, snapshot_us: this.snapshot_us.get(), wall_us });
                }
                if let Some(marks) = marks.filter(|m| m.active) {
                    let mut s = this.stats.get();
                    let (wall, cpu) = (marks.start.elapsed().as_micros() as u64, thread_cpu_us().saturating_sub(marks.cpu_start));
                    this.times.borrow_mut().push((wall, cpu));
                    s.frames += 1;
                    s.work_us += wall;
                    s.cpu_us += cpu;
                    s.snapshot_us += this.snapshot_us.take();
                    this.stats.set(s);
                    this.pending.borrow_mut().push_back((this.burst.get(), clock.frame_counter()));
                }
                this.collect_presented(clock);
            });
        });
        this
    }

    /// Reads the timings of measured frames the compositor has reported on.
    fn collect_presented(&self, clock: &gtk::gdk::FrameClock) {
        let mut pending = self.pending.borrow_mut();
        let mut s = self.stats.get();
        let mut frames = self.presented.get();
        while let Some(&(burst, counter)) = pending.front() {
            // The clock keeps the timings of the last few frames only; an older frame
            // that fell out of that history is not counted.
            let Some(timings) = clock.timings(counter) else {
                pending.pop_front();
                continue;
            };
            if !timings.is_complete() {
                break;
            }
            pending.pop_front();
            frames.add(&mut s, burst, timings.presentation_time(), timings.refresh_interval());
        }
        self.presented.set(frames);
        self.stats.set(s);
    }

    /// Wraps `child` (the window's content) in a widget that adds the CPU time spent
    /// building its render nodes to the stats.
    pub fn meter(&self, child: &impl IsA<gtk::Widget>) -> gtk::Widget {
        let meter: SnapshotMeter = glib::Object::new();
        meter.imp().spent.replace(Some(self.snapshot_us.clone()));
        meter.imp().samples.replace(Some(self.samples.clone()));
        child.set_parent(&meter);
        meter.upcast()
    }

    /// From now on, keep the render nodes of every `every`th frame the meter draws, up
    /// to `limit` frames; [`take_samples`](Self::take_samples) returns them.
    pub fn sample_nodes(&self, every: u32, limit: usize) {
        self.samples.every.set(every);
        self.samples.limit.set(limit);
        self.samples.seen.set(0);
        self.samples.nodes.borrow_mut().clear();
    }

    /// Like [`sample_nodes`](Self::sample_nodes), counting only the frames in which
    /// `when` says yes.
    pub fn sample_nodes_when(&self, every: u32, limit: usize, when: impl Fn() -> bool + 'static) {
        self.samples.when.replace(Some(Box::new(when)));
        self.sample_nodes(every, limit);
    }

    /// The kept render nodes; stops keeping more.
    pub fn take_samples(&self) -> Vec<gtk::gsk::RenderNode> {
        self.samples.every.set(0);
        self.samples.nodes.take()
    }

    /// From now on, keep every frame for which `label` says something, with what it
    /// says (whether the stats count it or not); [`take_log`](Self::take_log) returns
    /// them.
    pub fn log_frames(&self, label: impl Fn() -> Option<String> + 'static) {
        self.log.replace(Some((Box::new(label), Vec::new())));
    }

    /// The frames logged so far; stops logging.
    pub fn take_log(&self) -> Vec<FrameRecord> {
        self.log.take().map(|(_, frames)| frames).unwrap_or_default()
    }

    pub fn get(&self) -> Stats {
        self.stats.get()
    }

    /// The tail of the frames' times: wall clock (start of the update phase to the end
    /// of painting) at the median, 95th and 99th percentile and the longest, the frames
    /// longer than a refresh (16.7 ms), and the CPU time at the same points.
    pub fn tail_summary(&self) -> String {
        let times = self.times.borrow();
        let at = |mut v: Vec<u64>| {
            v.sort_unstable();
            let p = |q: f64| v.get(((v.len() as f64 - 1.0) * q).round() as usize).map_or(0.0, |&t| t as f64 / 1000.0);
            (p(0.5), p(0.95), p(0.99), p(1.0))
        };
        let wall = at(times.iter().map(|t| t.0).collect());
        let cpu = at(times.iter().map(|t| t.1).collect());
        let long = times.iter().filter(|t| t.0 > 16_667).count();
        format!(
            "frame ms: p50 {:.2} · p95 {:.2} · p99 {:.2} · max {:.2} · {long} over 16.7 · cpu p50 {:.2} · p95 {:.2} · p99 {:.2} · max {:.2}",
            wall.0, wall.1, wall.2, wall.3, cpu.0, cpu.1, cpu.2, cpu.3
        )
    }

    pub fn reset(&self) {
        self.times.borrow_mut().clear();
        self.stats.set(Stats::default());
        self.pending.borrow_mut().clear();
        self.presented.set(PresentedFrames::default());
    }
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct SnapshotMeter {
        pub(super) spent: RefCell<Option<Rc<Cell<u64>>>>,
        pub(super) samples: RefCell<Option<Rc<NodeSamples>>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for SnapshotMeter {
        const NAME: &'static str = "SmthDemoSnapshotMeter";
        type Type = super::SnapshotMeter;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.set_layout_manager_type::<gtk::BinLayout>();
        }
    }

    impl ObjectImpl for SnapshotMeter {
        fn dispose(&self) {
            while let Some(child) = self.obj().first_child() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for SnapshotMeter {
        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let start = thread_cpu_us();
            let samples = self.samples.borrow().clone();
            let keep = samples.as_ref().is_some_and(|s| {
                let every = s.every.get();
                if every == 0 || s.when.borrow().as_ref().is_some_and(|when| !when()) {
                    return false;
                }
                s.seen.set(s.seen.get() + 1);
                every > 0 && s.seen.get().is_multiple_of(every) && s.nodes.borrow().len() < s.limit.get()
            });
            if keep {
                // Build into a snapshot of its own so the node can be kept, then hand it
                // over unchanged.
                let own = gtk::Snapshot::new();
                self.parent_snapshot(&own);
                if let Some(node) = own.to_node() {
                    snapshot.append_node(&node);
                    if let Some(s) = samples {
                        s.nodes.borrow_mut().push(node);
                    }
                }
            } else {
                self.parent_snapshot(snapshot);
            }
            if let Some(spent) = self.spent.borrow().as_ref() {
                spent.set(spent.get() + thread_cpu_us().saturating_sub(start));
            }
        }
    }
}

glib::wrapper! {
    /// A bin that measures the CPU time of its child's snapshot.
    pub struct SnapshotMeter(ObjectSubclass<imp::SnapshotMeter>) @extends gtk::Widget, @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}
