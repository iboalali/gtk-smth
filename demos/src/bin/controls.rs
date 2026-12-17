//! Stock GTK controls in one window, for the agent's actions (`gtk-smth-agent`'s `act`)
//! on widgets the other demos don't have: a button, a button whose action is disabled,
//! a toggle button, a check button, a switch, a scale, a spin button, an entry, a text
//! view, an expander, a revealer, a drop-down, a menu button with a menu, a tree of
//! rows with expanders, a canvas that only takes a click from a real pointer, and rows
//! far down the scrolled page. Ctrl+S runs `win.save` (an application accelerator).
//!
//! The label at the bottom says the last thing that happened (`Last: …`), so a test
//! reads the effect of an action in the tree. `SMTH_RTL=1` starts right to left.

use std::cell::Cell;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gio, glib};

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
        .build();
    let say = {
        let status = status.clone();
        Rc::new(move |s: String| status.set_label(&format!("Last: {s}")))
    };
    let page = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(12)
        .margin_top(12)
        .margin_bottom(12)
        .margin_start(12)
        .margin_end(12)
        .build();

    // Buttons.
    let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let hello = gtk::Button::with_label("Say hello");
    let s = say.clone();
    hello.connect_clicked(move |_| s("hello".into()));
    let never = gtk::Button::builder()
        .label("Never")
        .action_name("win.never")
        .build();
    let bold = gtk::ToggleButton::with_label("Bold");
    let s = say.clone();
    bold.connect_toggled(move |b| s(format!("bold {}", b.is_active())));
    let subscribe = gtk::CheckButton::with_label("Subscribe");
    let s = say.clone();
    subscribe.connect_toggled(move |b| s(format!("subscribe {}", b.is_active())));
    for b in [
        hello.upcast_ref::<gtk::Widget>(),
        never.upcast_ref(),
        bold.upcast_ref(),
        subscribe.upcast_ref(),
    ] {
        buttons.append(b);
    }
    page.append(&buttons);

    // A switch, a scale, a spin button, an entry, a text view.
    let wifi = gtk::Switch::builder().halign(gtk::Align::Start).build();
    let s = say.clone();
    wifi.connect_active_notify(move |w| s(format!("wifi {}", w.is_active())));
    page.append(&labelled("Wi-Fi", &wifi));
    let volume = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, 100.0, 1.0);
    volume.set_round_digits(0);
    volume.set_value(20.0);
    let s = say.clone();
    volume.connect_value_changed(move |v| s(format!("volume {}", v.value())));
    page.append(&labelled("Volume", &volume));
    let copies = gtk::SpinButton::with_range(1.0, 10.0, 1.0);
    copies.set_hexpand(false);
    let s = say.clone();
    copies.connect_value_changed(move |c| s(format!("copies {}", c.value())));
    page.append(&labelled("Copies", &copies));
    let name = gtk::Entry::builder().placeholder_text("Your name").build();
    let s = say.clone();
    name.connect_activate(move |e| s(format!("name {}", e.text())));
    page.append(&labelled("Name", &name));
    let notes = gtk::TextView::builder().height_request(60).build();
    let frame = gtk::Frame::new(None);
    frame.set_child(Some(&notes));
    page.append(&labelled("Notes", &frame));
    notes.update_relation(&[gtk::accessible::Relation::LabelledBy(&[frame
        .prev_sibling()
        .unwrap()
        .upcast_ref()])]);

    // An expander, a revealer under a toggle, a drop-down, a menu button.
    let details = gtk::Expander::builder()
        .label("Details")
        .child(&gtk::Label::new(Some("The details, shown")))
        .build();
    let s = say.clone();
    details.connect_expanded_notify(move |e| s(format!("details {}", e.is_expanded())));
    page.append(&details);
    let more = gtk::ToggleButton::builder()
        .label("More")
        .halign(gtk::Align::Start)
        .build();
    let revealer = gtk::Revealer::builder()
        .child(&gtk::Label::new(Some("More text, revealed")))
        .build();
    revealer.update_property(&[gtk::accessible::Property::Label("More")]);
    more.bind_property("active", &revealer, "reveal-child")
        .bidirectional()
        .build();
    let s = say.clone();
    revealer.connect_child_revealed_notify(move |r| s(format!("more {}", r.is_child_revealed())));
    page.append(&more);
    page.append(&revealer);
    let size = gtk::DropDown::from_strings(&["Small", "Medium", "Large"]);
    let s = say.clone();
    size.connect_selected_notify(move |d| s(format!("size {}", d.selected())));
    page.append(&labelled("Size", &size));
    let menu = gio::Menu::new();
    menu.append(Some("Say hi"), Some("win.hi"));
    menu.append(Some("Save"), Some("win.save"));
    let menu_button = gtk::MenuButton::builder()
        .label("Menu")
        .menu_model(&menu)
        .halign(gtk::Align::Start)
        .build();
    page.append(&menu_button);

    // A tree of rows with expanders.
    let roots = gtk::StringList::new(&["Fruits", "Vegetables", "Grains"]);
    let tree = gtk::TreeListModel::new(roots, false, false, |item| {
        let name = item.downcast_ref::<gtk::StringObject>()?.string();
        let kids: &[&str] = match name.as_str() {
            "Fruits" => &["Apple", "Pear", "Plum"],
            "Vegetables" => &["Carrot", "Leek"],
            "Grains" => &["Oats"],
            _ => return None,
        };
        Some(gtk::StringList::new(kids).upcast())
    });
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(|_, item| {
        let item = item.downcast_ref::<gtk::ListItem>().unwrap();
        let expander = gtk::TreeExpander::new();
        expander.set_child(Some(&gtk::Label::new(None)));
        item.set_child(Some(&expander));
    });
    factory.connect_bind(|_, item| {
        let item = item.downcast_ref::<gtk::ListItem>().unwrap();
        let row = item.item().and_downcast::<gtk::TreeListRow>().unwrap();
        let expander = item.child().and_downcast::<gtk::TreeExpander>().unwrap();
        expander.set_list_row(Some(&row));
        let text = row
            .item()
            .and_downcast::<gtk::StringObject>()
            .map(|s| s.string())
            .unwrap_or_default();
        expander
            .child()
            .and_downcast::<gtk::Label>()
            .unwrap()
            .set_label(&text);
    });
    let selection = gtk::SingleSelection::new(Some(tree));
    let list = gtk::ListView::new(Some(selection), Some(factory));
    list.update_property(&[gtk::accessible::Property::Label("Food")]);
    let s = say.clone();
    list.connect_activate(move |l, position| {
        let text = l
            .model()
            .and_then(|m| m.item(position))
            .and_downcast::<gtk::TreeListRow>()
            .and_then(|r| r.item())
            .and_downcast::<gtk::StringObject>()
            .map(|s| s.string())
            .unwrap_or_default();
        s(format!("opened {text}"));
    });
    let list_scroll = gtk::ScrolledWindow::builder()
        .child(&list)
        .min_content_height(180)
        .build();
    page.append(&list_scroll);

    // A canvas that takes a click only from a real pointer (a bare gesture), and a key
    // only from a real keyboard (a key controller).
    let canvas = gtk::DrawingArea::builder()
        .content_height(60)
        .focusable(true)
        .build();
    canvas.set_accessible_role(gtk::AccessibleRole::Img);
    canvas.update_property(&[gtk::accessible::Property::Label("Canvas")]);
    canvas.set_draw_func(|_, cr, w, h| {
        cr.set_source_rgb(0.85, 0.88, 0.95);
        cr.rectangle(0.0, 0.0, w as f64, h as f64);
        let _ = cr.fill();
    });
    let click = gtk::GestureClick::new();
    let s = say.clone();
    click.connect_pressed(move |_, _, _, _| s("canvas clicked".into()));
    canvas.add_controller(click);
    let keys = gtk::EventControllerKey::new();
    let s = say.clone();
    keys.connect_key_pressed(move |_, k, _, _| {
        s(format!("canvas key {}", k.name().unwrap_or_default()));
        glib::Propagation::Stop
    });
    canvas.add_controller(keys);
    page.append(&canvas);

    // Rows far down, out of view until scrolled to.
    for k in 1..=30 {
        let b = gtk::Button::with_label(&format!("Far {k}"));
        let s = say.clone();
        b.connect_clicked(move |_| s(format!("far {k}")));
        page.append(&b);
    }

    let scroll = gtk::ScrolledWindow::builder()
        .child(&page)
        .vexpand(true)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .build();
    let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
    body.append(&scroll);
    body.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
    status.set_margin_start(12);
    status.set_margin_top(6);
    status.set_margin_bottom(6);
    body.append(&status);
    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&adw::HeaderBar::new());
    toolbar.set_content(Some(&body));
    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title("Controls")
        .default_width(560)
        .default_height(720)
        .content(&toolbar)
        .build();

    // Window actions: one never enabled, one the menu runs, one under Ctrl+S.
    let never_action = gio::SimpleAction::new("never", None);
    never_action.set_enabled(false);
    window.add_action(&never_action);
    let hi = gio::SimpleAction::new("hi", None);
    let s = say.clone();
    hi.connect_activate(move |_, _| s("hi".into()));
    window.add_action(&hi);
    let saves = Rc::new(Cell::new(0));
    let save = gio::SimpleAction::new("save", None);
    let s = say.clone();
    save.connect_activate(move |_, _| {
        saves.set(saves.get() + 1);
        s(format!("saved {}", saves.get()));
    });
    window.add_action(&save);
    app.set_accels_for_action("win.save", &["<Control>s"]);
    window.present();
}

fn main() -> glib::ExitCode {
    gtk_smth_demos::start_agent();
    let app = adw::Application::builder()
        .application_id("org.example.Controls")
        .build();
    app.connect_activate(|app| {
        if std::env::var_os("SMTH_RTL").is_some() {
            gtk::Widget::set_default_direction(gtk::TextDirection::Rtl);
        }
        build_ui(app);
    });
    app.run_with_args::<&str>(&[])
}
