//! Flaxative: the desktop client's wiring.
//!
//! See `README.md` in this crate for what it does, how to use it and what it depends on.
//!
//! [`Runtime`] drives a `flaxative_core::Client` (the machine and its accounts; one account for
//! now), executes its effects against `fluxer-api`, `fluxer-gateway` and `flaxative-platform`
//! and publishes the state as [`ClientSnapshot`]s and, for the account shown, [`AppSnapshot`]s;
//! [`VoiceBackend`] is the media room and sound system voice uses (`voice_rt.rs`,
//! `audio_rt.rs`); [`CaptureBackend`] the screen and stream audio capture of screen share
//! (`capture_rt.rs`; previews in `preview_rt.rs`); [`CameraBackend`] the camera (`camera_rt.rs`);
//! [`desktop_rt::Desktop`] the clipboard and
//! file dialogs of text chat and the window's controls, [`upload_rt`] its message sends with
//! files; [`dailyuse_rt`] the daily-use requests, the idle time and notification icons;
//! [`admin_rt`] the server administration requests and the identity check's token;
//! [`profile_rt`] the save of Settings → Profile and the username change; `media_rt.rs` plays
//! video attachments and embeds (Text chat 68), [`wallpaper_rt`] the video of the user's CSS
//! theme; [`sound_edit_rt`] reads, outlines and trims the
//! sound files of the soundboard and entrance-sound dialogs; [`update_rt`] checks for,
//! downloads and installs updates; [`shell_rt`] the desktop shell (tray, autostart, badge,
//! the single instance, quit and restart); [`shortcuts_rt`] global shortcuts (the back end
//! the store asks for, the recorder's capture); [`games_rt`] game detection's thread (Game activity); [`Config`] is what the command line and the environment ask for; [`logging`] sets up the
//! log files and the panic hook; [`debug_info`] is `--debug-info`; [`record`] is `--record`.
//! The binary (`main.rs`) only puts them together.

// One account's runtime (multi-instance plan, Task 13).
mod account_link;
pub mod account_rt;
pub mod admin_rt;
// The desktop's colour scheme and reduced motion (#1201, #1227).
pub mod appearance_rt;
mod audio_rt;
pub mod camera_rt;
pub mod capture_rt;
pub mod config;
pub mod dailyuse_rt;
pub mod debug_info;
pub mod desktop_rt;
pub mod games_rt;
mod keep_awake_rt;
pub mod logging;
// The machine's runtimes, once per client (multi-instance plan, Task 13).
mod machine_rt;
mod media_rt;
mod origins;
pub mod overlay_rt;
mod preview_rt;
pub mod profile_rt;
pub mod record;
mod revoke_rt;
pub mod runtime;
pub mod settings_rt;
pub mod shell_rt;
pub mod shortcuts_rt;
pub mod sound_edit_rt;
pub mod speech_rt;
pub mod template_rt;
// Multi-instance plan, Task 15: the per-account layout in use.
pub mod storage_rt;
// Streaming privacy's detector thread (Settings plan Task 21).
pub mod streamer_rt;
pub mod update_rt;
pub mod upload_rt;
mod voice_note_rt;
mod voice_rt;
pub mod wallpaper_rt;

pub use audio_rt::check_noise_suppression;
pub use camera_rt::{CameraBackend, CameraInfo};
pub use capture_rt::{CaptureBackend, CaptureInfo};
pub use config::{Config, ConfigError};
pub use dailyuse_rt::{IdleProbe, InputClock, UtcOffsetSource};
pub use desktop_rt::Desktop;
pub use flaxative_core::{ClientEvent, ClientSnapshot};
pub use runtime::{AppSnapshot, Handle, NotifierFactory, QuitInterrupter, Runtime};
pub use voice_rt::VoiceBackend;
