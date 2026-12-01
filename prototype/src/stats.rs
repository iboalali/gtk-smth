//! Frame statistics measured the same way for both demo variants, from the frame clock:
//! frames drawn while animating, frames missed, and how long each frame took (wall
//! clock) from the start of the update phase (animation callbacks) to the end of painting.
//! It also counts the CPU time the GTK thread spent in those frames: unlike wall-clock
//! time, that barely changes when other programs compete for the CPU, so it compares runs
//! on a busy machine.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Instant;

use gtk::prelude::*;

#[derive(Default, Clone, Copy, Debug)]
pub struct Stats {
    pub frames: u64,
    pub dropped: u64,
    pub fps: f64,
    pub work_us: u64,
    /// CPU time of the GTK thread inside frames.
    pub cpu_us: u64,
}

impl Stats {
    pub fn avg_work_ms(&self) -> f64 {
        if self.frames == 0 { 0.0 } else { self.work_us as f64 / self.frames as f64 / 1000.0 }
    }

    pub fn avg_cpu_ms(&self) -> f64 {
        if self.frames == 0 { 0.0 } else { self.cpu_us as f64 / self.frames as f64 / 1000.0 }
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
}

/// CPU time this thread has run, in µs (Linux; 0 elsewhere).
fn thread_cpu_us() -> u64 {
    std::fs::read_to_string("/proc/thread-self/schedstat")
        .ok()
        .and_then(|s| s.split_whitespace().next()?.parse::<u64>().ok())
        .map_or(0, |ns| ns / 1000)
}

pub struct FrameStats {
    stats: Cell<Stats>,
    /// Wall clock and thread CPU time at the start of the current frame.
    frame_start: Cell<Option<(Instant, u64)>>,
    last_frame_time: Cell<Option<i64>>,
}

impl FrameStats {
    /// Start measuring frames of `widget`'s window while `active()` returns true.
    pub fn attach(widget: &impl IsA<gtk::Widget>, active: impl Fn() -> bool + 'static) -> Rc<Self> {
        let this = Rc::new(Self { stats: Cell::default(), frame_start: Cell::new(None), last_frame_time: Cell::new(None) });
        let active = Rc::new(active);
        let weak = Rc::downgrade(&this);
        widget.connect_realize(move |widget| {
            let Some(clock) = widget.frame_clock() else { return };
            let (w, a) = (weak.clone(), active.clone());
            clock.connect_update(move |clock| {
                let Some(this) = w.upgrade() else { return };
                if !a() {
                    this.last_frame_time.set(None);
                    this.frame_start.set(None);
                    return;
                }
                this.frame_start.set(Some((Instant::now(), thread_cpu_us())));
                let frame_time = clock.frame_time();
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
            let w = weak.clone();
            clock.connect_after_paint(move |_| {
                let Some(this) = w.upgrade() else { return };
                if let Some((start, cpu_start)) = this.frame_start.take() {
                    let mut s = this.stats.get();
                    s.frames += 1;
                    s.work_us += start.elapsed().as_micros() as u64;
                    s.cpu_us += thread_cpu_us().saturating_sub(cpu_start);
                    this.stats.set(s);
                }
            });
        });
        this
    }

    pub fn get(&self) -> Stats {
        self.stats.get()
    }

    pub fn reset(&self) {
        self.stats.set(Stats::default());
    }
}
