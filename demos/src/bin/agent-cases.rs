//! Cases the agent (`gtk-smth-agent`) has to get right in real apps, in one window: a
//! modal `AdwDialog` over the content and a modal window, a menu button whose popover
//! holds text and a hidden label, a button with a label that isn't drawn, a text entry
//! built from a bare `GtkText` in a box without a role, an entry whose own key
//! controller takes Enter before the entry does, a label rebuilt as a new widget, a save
//! that ends a while after its click, a spinner turned on and off by a toggle, a column of buttons stacked edge to edge with
//! room beside it (the picture's tags), and a pad that only real input reaches: it says
//! which button pressed it and how many times, from a mouse or a touchscreen, a long
//! press, and how far a drag on it went.
//!
//! The label at the bottom says the last thing that happened (`Last: …`).

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use gtk::glib;

fn labelled(label: &str, w: &impl IsA<gtk::Widget>) -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    let l = gtk::Label::builder()
        .label(label)
        .xalign(0.0)
        .width_chars(10)
        .build();
    w.as_ref()
        .update_relation(&[gtk::accessible::Relation::LabelledBy(&[l.upcast_ref()])]);
    w.set_hexpand(true);
    row.append(&l);
    row.append(w);
    row
}

fn build_ui(app: &adw::Application) {
    let status = gtk::Label::builder()
        .label("Last: nothing")
        .xalign(0.0)
        .margin_start(12)
        .margin_top(6)
        .margin_bottom(6)
        .build();
    let say = {
        let status = status.clone();
        Rc::new(move |s: String| status.set_label(&format!("Last: {s}")))
    };
    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title("Agent cases")
        .default_width(1280)
        .default_height(760)
        .build();

    let left = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(12)
        .margin_top(12)
        .margin_start(12)
        .margin_end(12)
        .width_request(420)
        .build();

    // A modal dialog over the content, and a modal window.
    let openers = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let open_dialog = gtk::Button::with_label("Open dialog");
    let w = window.clone();
    let s = say.clone();
    open_dialog.connect_clicked(move |_| {
        let body = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(12)
            .margin_top(12)
            .margin_bottom(12)
            .margin_start(12)
            .margin_end(12)
            .build();
        body.append(&gtk::Label::new(Some("Dialog body")));
        let entry = gtk::Entry::builder()
            .placeholder_text("Dialog name")
            .build();
        body.append(&labelled("Name", &entry));
        let spin = gtk::SpinButton::with_range(1.0, 9.0, 1.0);
        body.append(&labelled("Count", &spin));
        let close = gtk::Button::with_label("Close dialog");
        body.append(&close);
        let toolbar = adw::ToolbarView::new();
        toolbar.add_top_bar(&adw::HeaderBar::new());
        toolbar.set_content(Some(&body));
        let dialog = adw::Dialog::builder()
            .title("Settings")
            .content_width(360)
            .child(&toolbar)
            .build();
        let d = dialog.clone();
        let s2 = s.clone();
        close.connect_clicked(move |_| {
            d.close();
            s2("dialog closed".into());
        });
        dialog.present(Some(&w));
        s("dialog opened".into());
    });
    openers.append(&open_dialog);
    let open_window = gtk::Button::with_label("Open window");
    let w = window.clone();
    open_window.connect_clicked(move |_| {
        let done = gtk::Button::builder()
            .label("Done")
            .margin_top(24)
            .margin_bottom(24)
            .margin_start(24)
            .margin_end(24)
            .build();
        let modal = gtk::Window::builder()
            .title("Modal window")
            .modal(true)
            .transient_for(&w)
            .default_width(240)
            .default_height(120)
            .child(&done)
            .build();
        let m = modal.clone();
        done.connect_clicked(move |_| m.close());
        modal.present();
    });
    openers.append(&open_window);
    left.append(&openers);

    // A menu button whose popover holds text, a button and a hidden label; a button
    // with a label that isn't drawn (opacity 0) after its text.
    let popover_box = gtk::Box::new(gtk::Orientation::Vertical, 6);
    popover_box.append(&gtk::Label::new(Some("Pick one")));
    let inside = gtk::Button::with_label("Inside");
    let s = say.clone();
    inside.connect_clicked(move |_| s("inside".into()));
    popover_box.append(&inside);
    let error = gtk::Label::new(Some("Error: offline"));
    error.set_visible(false);
    popover_box.append(&error);
    let popover = gtk::Popover::builder().child(&popover_box).build();
    let options = gtk::MenuButton::builder()
        .label("Options")
        .popover(&popover)
        .halign(gtk::Align::Start)
        .build();
    let send_content = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    send_content.append(&gtk::Label::new(Some("Send")));
    let failed = gtk::Label::new(Some("(failed)"));
    failed.set_opacity(0.0);
    send_content.append(&failed);
    let send = gtk::Button::builder().child(&send_content).build();
    let s = say.clone();
    send.connect_clicked(move |_| s("send".into()));
    let menus = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    menus.append(&options);
    menus.append(&send);
    left.append(&menus);

    // A text entry built from a bare `GtkText` in a box without a role (as a custom
    // search field is): AT-SPI shows only its placeholder.
    let search_text = gtk::Text::builder()
        .placeholder_text("Search messages")
        .hexpand(true)
        .build();
    let s = say.clone();
    search_text.connect_changed(move |t| s(format!("search {}", t.text())));
    let search = gtk::Box::builder()
        .accessible_role(gtk::AccessibleRole::None)
        .spacing(6)
        .css_classes(["card"])
        .build();
    search.append(&gtk::Image::from_icon_name("system-search-symbolic"));
    search.append(&search_text);
    left.append(&search);

    // An entry whose own key controller (capture phase) takes Enter first, as a message
    // box's does to send; the entry's own activation isn't connected.
    let message = gtk::Entry::builder().placeholder_text("Message").build();
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    let s = say.clone();
    let m = message.clone();
    keys.connect_key_pressed(move |_, key, _, _| {
        if matches!(key, gtk::gdk::Key::Return | gtk::gdk::Key::KP_Enter) {
            s(format!("sent {}", m.text()));
            m.set_text("");
            return glib::Propagation::Stop;
        }
        glib::Propagation::Proceed
    });
    message.add_controller(keys);
    left.append(&labelled("Message", &message));

    // A label rebuilt as a new widget a moment after the click.
    let holder = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    holder.append(&gtk::Label::new(Some("Count 0")));
    let rebuild = gtk::Button::with_label("Rebuild");
    let count = Rc::new(Cell::new(0));
    let h = holder.clone();
    rebuild.connect_clicked(move |_| {
        let h = h.clone();
        let count = count.clone();
        glib::timeout_add_local_once(Duration::from_millis(300), move || {
            count.set(count.get() + 1);
            if let Some(old) = h.first_child() {
                h.remove(&old);
            }
            h.append(&gtk::Label::new(Some(&format!("Count {}", count.get()))));
        });
    });
    let rebuilds = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    rebuilds.append(&rebuild);
    rebuilds.append(&holder);
    left.append(&rebuilds);

    // A save that ends 1.2 s after its click, with no frame on the way.
    let saved = gtk::Label::new(Some("Not saved"));
    let save = gtk::Button::with_label("Save later");
    let l = saved.clone();
    save.connect_clicked(move |_| {
        let l = l.clone();
        glib::timeout_add_local_once(Duration::from_millis(1200), move || l.set_label("Saved"));
    });
    let saves = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    saves.append(&save);
    saves.append(&saved);
    // A spinner that turns while "Spin" is down: an animation that never settles.
    let spin = gtk::ToggleButton::with_label("Spin");
    let spinner = gtk::Spinner::new();
    spin.bind_property("active", &spinner, "spinning").build();
    saves.append(&spin);
    saves.append(&spinner);
    left.append(&saves);

    // A column of buttons stacked edge to edge, with room on both sides.
    let column = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .halign(gtk::Align::Center)
        .valign(gtk::Align::Start)
        .margin_top(12)
        .hexpand(true)
        .build();
    for k in 1..=8 {
        let b = gtk::Button::with_label(&format!("Item {k}"));
        let s = say.clone();
        b.connect_clicked(move |_| s(format!("item {k}")));
        column.append(&b);
    }

    // Rows with a title at their start, a button, and room at their end (where a row's
    // number goes without hiding its title).
    let rows = gtk::ListBox::builder()
        .halign(gtk::Align::Center)
        .width_request(420)
        .margin_top(12)
        .css_classes(["boxed-list"])
        .build();
    for k in 1..=4 {
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        line.append(
            &gtk::Label::builder()
                .label(format!("Row title {k}"))
                .xalign(0.0)
                .hexpand(true)
                .margin_start(6)
                .build(),
        );
        let open = gtk::Button::builder()
            .label("Open")
            .margin_top(6)
            .margin_bottom(6)
            .margin_end(64)
            .build();
        let s = say.clone();
        open.connect_clicked(move |_| s(format!("open {k}")));
        line.append(&open);
        rows.append(&line);
    }
    // A pad with gestures of its own, which only real input reaches: a click of any
    // button (and how many in a row), from a mouse or a touchscreen, a long press, a
    // drag.
    let pad = gtk::DrawingArea::builder()
        .content_height(120)
        .width_request(420)
        .halign(gtk::Align::Center)
        .margin_top(12)
        .build();
    pad.set_accessible_role(gtk::AccessibleRole::Img);
    pad.update_property(&[gtk::accessible::Property::Label("Pad")]);
    pad.set_draw_func(|_, cr, w, h| {
        cr.set_source_rgb(0.85, 0.9, 0.85);
        cr.rectangle(0.0, 0.0, w as f64, h as f64);
        let _ = cr.fill();
    });
    let source = |g: &gtk::Gesture| {
        let touch = g
            .current_event_device()
            .is_some_and(|d| d.source() == gtk::gdk::InputSource::Touchscreen);
        if touch { "touch" } else { "mouse" }
    };
    let click = gtk::GestureClick::builder().button(0).build();
    let s = say.clone();
    click.connect_pressed(move |g, n, _, _| {
        s(format!(
            "pad button {} ×{n} {}",
            g.current_button(),
            source(g.upcast_ref())
        ))
    });
    pad.add_controller(click);
    let long = gtk::GestureLongPress::new();
    long.set_touch_only(false);
    // (The source as the press began: `pressed` comes from a timeout.)
    let began = Rc::new(Cell::new("mouse"));
    let b = began.clone();
    long.connect_begin(move |g, _| b.set(source(g.upcast_ref())));
    let s = say.clone();
    long.connect_pressed(move |_, _, _| s(format!("pad long press {}", began.get())));
    pad.add_controller(long);
    let drag = gtk::GestureDrag::new();
    let s = say.clone();
    drag.connect_drag_end(move |g, dx, dy| {
        if dx.abs() > 8.0 || dy.abs() > 8.0 {
            s(format!(
                "pad drag {},{} {}",
                dx.round(),
                dy.round(),
                source(g.upcast_ref())
            ))
        }
    });
    pad.add_controller(drag);

    let right = gtk::Box::new(gtk::Orientation::Vertical, 0);
    right.set_hexpand(true);
    right.append(&column);
    right.append(&rows);
    right.append(&pad);
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    row.append(&left);
    row.append(&right);
    let body = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .build();
    row.set_vexpand(true);
    body.append(&row);
    body.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
    body.append(&status);
    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&adw::HeaderBar::new());
    toolbar.set_content(Some(&body));
    window.set_content(Some(&toolbar));
    window.present();
}

fn main() -> glib::ExitCode {
    gtk_smth_demos::start_agent();
    let app = adw::Application::builder()
        .application_id("org.example.AgentCases")
        .build();
    app.connect_activate(build_ui);
    app.run_with_args::<&str>(&[])
}
