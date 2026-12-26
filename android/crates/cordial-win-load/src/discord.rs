//! Discord's "Playing ..." line. Both clients use `shared/discord`.

pub use tonic_discord::{playing, Game};

use crate::settings::Settings;

/// Starts the line, if the settings ask for it.
pub fn start(settings: &Settings) {
    tonic_discord::start(tonic_discord::Client::Android, &settings.0, |url| cordial_update::http::get_bytes(url).ok());
}
