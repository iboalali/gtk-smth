//! Video recording of a window from inside the app: every painted frame is rendered
//! to a texture and piped to ffmpeg as raw BGRA. Frames are placed on a 60 fps
//! timeline by their frame-clock time, and gaps (frames GTK didn't paint because
//! nothing changed, or dropped frames) are filled by repeating the previous frame, so
//! the video plays at real speed.

use std::cell::RefCell;
use std::io::Write;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::rc::Rc;

use gtk::{gdk, graphene, prelude::*};

const FRAME_US: f64 = 1_000_000.0 / 60.0;

pub struct Recorder {
    window: gtk::Window,
    width: i32,
    height: i32,
    ffmpeg: RefCell<Option<(Child, ChildStdin)>>,
    start: RefCell<Option<i64>>,
    last: RefCell<Option<(i64, Vec<u8>)>>,
}

impl Recorder {
    /// Start recording `window` (at its current size) into `path` (e.g. `out.mp4`).
    pub fn start(window: &impl IsA<gtk::Window>, path: &std::path::Path) -> std::io::Result<Rc<Self>> {
        let window = window.clone().upcast::<gtk::Window>();
        let (width, height) = (window.width(), window.height());
        let mut child = Command::new("ffmpeg")
            .args(["-y", "-loglevel", "error", "-f", "rawvideo", "-pix_fmt", "bgra"])
            .args(["-s", &format!("{width}x{height}"), "-r", "60", "-i", "-"])
            // x264's 4:2:0 needs even sizes; a window can be odd (constrained by the screen).
            .args(["-vf", "crop=trunc(iw/2)*2:trunc(ih/2)*2"])
            .args(["-c:v", "libx264", "-preset", "medium", "-crf", "18", "-pix_fmt", "yuv420p"])
            .arg(path)
            .stdin(Stdio::piped())
            .spawn()?;
        let stdin = child.stdin.take().expect("piped stdin");
        let this = Rc::new(Self {
            window: window.clone(),
            width,
            height,
            ffmpeg: RefCell::new(Some((child, stdin))),
            start: RefCell::default(),
            last: RefCell::default(),
        });
        if let Some(clock) = window.frame_clock() {
            let weak = Rc::downgrade(&this);
            clock.connect_after_paint(move |clock| {
                if let Some(this) = weak.upgrade() {
                    this.capture(clock.frame_time());
                }
            });
        }
        this.window.queue_draw();
        Ok(this)
    }

    fn render(&self) -> Option<Vec<u8>> {
        let (w, h) = (self.width, self.height);
        let snapshot = gtk::Snapshot::new();
        gtk::WidgetPaintable::new(Some(&self.window)).snapshot(&snapshot, w as f64, h as f64);
        let node = snapshot.to_node()?;
        let renderer = self.window.renderer()?;
        let texture = renderer.render_texture(&node, Some(&graphene::Rect::new(0.0, 0.0, w as f32, h as f32)));
        let mut downloader = gdk::TextureDownloader::new(&texture);
        downloader.set_format(gdk::MemoryFormat::B8g8r8a8Premultiplied);
        let (bytes, stride) = downloader.download_bytes();
        // Repack rows in case the stride has padding.
        let row = w as usize * 4;
        let mut data = Vec::with_capacity(row * h as usize);
        for y in 0..h as usize {
            data.extend_from_slice(&bytes[y * stride..y * stride + row]);
        }
        Some(data)
    }

    fn capture(&self, frame_time: i64) {
        if self.ffmpeg.borrow().is_none() {
            return;
        }
        let start = *self.start.borrow_mut().get_or_insert(frame_time);
        let slot = ((frame_time - start) as f64 / FRAME_US).round() as i64;
        let Some(data) = self.render() else { return };
        let mut last = self.last.borrow_mut();
        if let Some((last_slot, last_data)) = last.as_ref() {
            // Repeat the previous frame up to (not including) this slot.
            for _ in last_slot + 1..slot {
                self.write(last_data);
            }
            if slot <= *last_slot {
                *last = Some((*last_slot, data));
                return;
            }
        }
        self.write(&data);
        *last = Some((slot, data));
    }

    fn write(&self, data: &[u8]) {
        if let Some((_, stdin)) = self.ffmpeg.borrow_mut().as_mut() {
            let _ = stdin.write_all(data);
        }
    }

    /// Fill up to `frame_time` with the last frame, close the stream and wait for ffmpeg.
    pub fn finish(&self, frame_time: i64) {
        if let (Some(start), Some((last_slot, data))) = (*self.start.borrow(), self.last.borrow().as_ref()) {
            let end = ((frame_time - start) as f64 / FRAME_US).round() as i64;
            for _ in last_slot + 1..=end {
                self.write(data);
            }
        }
        if let Some((mut child, stdin)) = self.ffmpeg.borrow_mut().take() {
            drop(stdin);
            let _ = child.wait();
        }
    }
}

/// Save the next painted frame of `window` as a PNG at `path` (a capture for the docs or a
/// check; waits for the frame, so a pending allocation is drawn first).
pub fn save_png(window: &impl IsA<gtk::Widget>, path: &std::path::Path) {
    let w = window.as_ref().clone();
    let path = path.to_path_buf();
    let id: Rc<std::cell::RefCell<Option<gtk::glib::SignalHandlerId>>> = Rc::default();
    let i = id.clone();
    let Some(clock) = w.frame_clock() else { return };
    let w2 = w.clone();
    *id.borrow_mut() = Some(clock.connect_after_paint(move |clock| {
        if let Some(id) = i.borrow_mut().take() {
            clock.disconnect(id);
        }
        let paintable = gtk::WidgetPaintable::new(Some(&w2));
        let snapshot = gtk::Snapshot::new();
        paintable.snapshot(&snapshot, w2.width() as f64, w2.height() as f64);
        if let (Some(node), Some(renderer)) = (snapshot.to_node(), w2.native().and_then(|n| n.renderer()))
            && let Err(err) = renderer.render_texture(&node, None).save_to_png(&path)
        {
            eprintln!("capture failed: {err}");
        }
    }));
    w.queue_draw();
}
