//! Scripted tours: steps that run one after another on the main loop, and checks that
//! wait for their condition instead of a fixed time.
//!
//! A tour is written with the times the steps would have on an idle machine
//! ([`Tour::at`], in ms from the start). A check ([`Tour::check`]) doesn't look once at its
//! time: it waits there until its condition holds (an animation settled, a card landed),
//! up to [`TIMEOUT`], and only then fails. Everything after it moves back by however long
//! it waited, so a slow frame (a video being recorded, a busy machine) makes the tour
//! longer instead of failing a check that ran too early. Steps keep their order; their
//! spacing is kept as written.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk::glib;

/// How long a check waits for its condition before it fails.
pub const TIMEOUT: Duration = Duration::from_secs(15);

/// How often a waiting check looks again.
const POLL: Duration = Duration::from_millis(10);

enum Step {
    Run(Box<dyn FnOnce()>),
    /// Wait for `cond`; then report it (`then` is `None`) or run `then`.
    Check { what: String, cond: Box<dyn Fn() -> bool>, then: Option<Box<dyn FnOnce()>> },
}

struct Inner {
    steps: RefCell<Vec<(u64, Step)>>,
    /// Added to every step's time (the window needs a moment to show).
    offset: u64,
    start: Cell<Option<Instant>>,
    /// How far the tour is behind its written times (checks that waited).
    delay: Cell<Duration>,
    passed: Cell<u32>,
    failed: Cell<u32>,
}

/// A scripted tour (see the module docs). Cloning gives another handle to the same tour.
#[derive(Clone)]
pub struct Tour(Rc<Inner>);

impl Tour {
    /// A tour whose step times count from `offset_ms` after [`start`](Self::start).
    pub fn new(offset_ms: u64) -> Self {
        Tour(Rc::new(Inner {
            steps: RefCell::default(),
            offset: offset_ms,
            start: Cell::new(None),
            delay: Cell::new(Duration::ZERO),
            passed: Cell::new(0),
            failed: Cell::new(0),
        }))
    }

    /// Run `f` at `ms` (plus whatever the checks before it waited).
    pub fn at(&self, ms: u64, f: impl FnOnce() + 'static) {
        self.0.steps.borrow_mut().push((ms, Step::Run(Box::new(f))));
    }

    /// At `ms`, wait until `cond` holds (up to [`TIMEOUT`]) and print `check <what>: ok`
    /// (or `FAILED` if it never did). Later steps wait for it.
    pub fn check(&self, ms: u64, what: impl Into<String>, cond: impl Fn() -> bool + 'static) {
        self.0.steps.borrow_mut().push((ms, Step::Check { what: what.into(), cond: Box::new(cond), then: None }));
    }

    /// At `ms`, wait until `cond` holds (up to [`TIMEOUT`]), then run `then` (which prints
    /// what it saw); if it never held, print `check <what>: FAILED`. For observations that
    /// need the change to have shown (a frame drawn) rather than a fixed delay.
    pub fn wait_then(&self, ms: u64, what: impl Into<String>, cond: impl Fn() -> bool + 'static, then: impl FnOnce() + 'static) {
        self.0.steps.borrow_mut().push((ms, Step::Check { what: what.into(), cond: Box::new(cond), then: Some(Box::new(then)) }));
    }

    /// Print the outcome of a check made elsewhere (in a frame callback, say) and count it.
    pub fn report(&self, what: &str, ok: bool) {
        println!("check {what}: {}", if ok { "ok" } else { "FAILED" });
        let n = if ok { &self.0.passed } else { &self.0.failed };
        n.set(n.get() + 1);
    }

    /// The checks so far: (ok, failed).
    pub fn results(&self) -> (u32, u32) {
        (self.0.passed.get(), self.0.failed.get())
    }

    /// Print how many checks passed and failed, and how far the tour ran behind its
    /// written times.
    pub fn summary(&self) {
        let (ok, failed) = self.results();
        println!("checks: {ok} ok, {failed} failed (waited {:.1} s in all)", self.0.delay.get().as_secs_f64());
    }

    /// Start running the steps, in the order of their times (steps with the same time in
    /// the order they were added).
    pub fn start(&self) {
        self.0.steps.borrow_mut().sort_by_key(|(ms, _)| *ms);
        self.0.steps.borrow_mut().reverse();
        self.0.start.set(Some(Instant::now()));
        self.next();
    }

    /// When the step written for `ms` is due now.
    fn due(&self, ms: u64) -> Instant {
        let start = self.0.start.get().expect("started");
        start + Duration::from_millis(self.0.offset + ms) + self.0.delay.get()
    }

    fn next(&self) {
        let Some((ms, step)) = self.0.steps.borrow_mut().pop() else { return };
        let due = self.due(ms);
        let wait = due.saturating_duration_since(Instant::now());
        let tour = self.clone();
        glib::timeout_add_local_once(wait, move || match step {
            Step::Run(f) => {
                f();
                tour.next();
            }
            Step::Check { what, cond, then } => tour.wait_for(due, what, cond, then),
        });
    }

    fn wait_for(&self, due: Instant, what: String, cond: Box<dyn Fn() -> bool>, then: Option<Box<dyn FnOnce()>>) {
        let begun = Instant::now();
        let then = RefCell::new(then);
        let finish = move |tour: &Tour, ok: bool| {
            let waited = Instant::now().saturating_duration_since(due);
            tour.0.delay.set(tour.0.delay.get() + waited);
            if ok {
                match then.take() {
                    Some(then) => then(),
                    None => tour.report(&what, true),
                }
            } else {
                tour.report(&format!("{what} (gave up after {:.1} s)", waited.as_secs_f64()), false);
            }
            tour.next();
        };
        if cond() {
            finish(self, true);
            return;
        }
        let tour = self.clone();
        let mut finish = Some(finish);
        glib::timeout_add_local(POLL, move || {
            let ok = cond();
            if ok || begun.elapsed() >= TIMEOUT {
                if let Some(finish) = finish.take() {
                    finish(&tour, ok);
                }
                return glib::ControlFlow::Break;
            }
            glib::ControlFlow::Continue
        });
    }
}
