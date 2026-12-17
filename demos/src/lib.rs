//! The demos of gtk-smth: a tile demo that runs either on stock libadwaita animations or
//! on `AnimatedContainer`, and the recording, frame-stats and tour helpers the demos'
//! scripted runs use.

pub mod demo;
pub mod record;
pub mod toggles;
pub mod stats;
pub mod render_profile;
pub mod tour;

/// Starts the agent interface (`gtk-smth-agent`) if the demo was started with
/// `GTK_SMTH_AGENT` set; every demo calls it first thing in `main`. Debug builds only: in a
/// release build it does nothing.
pub fn start_agent() {
    gtk_smth_agent::start();
}
