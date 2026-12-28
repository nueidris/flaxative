//! The screens of the client. Each has its own `Message`, a model computed from
//! `&flaxative_core::App`, and a `view` drawing that model.
//!
//! - [`login`]: instance, credentials, the TOTP step and the reasons a login failed.
//! - [`entity_settings`]: the full-screen layout of the community and channel settings
//!   and their unsaved-changes bar.
//! - [`main`]: guild rail, channel sidebar, header and member list around the message view.
//! - [`settings`]: the settings navigation and pages: the panels Foundation builds and a
//!   placeholder for everything else.
//! - [`storage_notice`]: the banner of a session whose local storage keeps nothing.
//! - [`status_notice`]: the incident or maintenance the selected account's status page lists.

pub mod entity_settings;
pub mod login;
pub mod main;
pub mod settings;
pub mod startup;
pub mod storage_notice;
pub mod status_notice;
