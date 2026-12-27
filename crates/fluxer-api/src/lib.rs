//! Fluxer REST client over reqwest (rustls); transport only
//!
//! See `README.md` in this crate for what it does, how to use it and what it depends on.
//!
//! One [`ApiClient`] holds the instance URL, the installation id and, after login, the
//! token. Every endpoint is an `async fn` that deserializes into a `fluxer-proto` type and
//! maps failures to [`ApiError`]; nothing here interprets the data.

mod account;
mod announcements;
mod auth;
mod authorizations;
pub mod captcha;
mod channels_admin;
mod client;
mod cosmetics;
mod data_requests;
mod dms;
mod downloads;
mod error;
mod expressions;
mod experiments;
mod favorites;
mod forums;
mod game_icons;
mod guild_settings;
mod guild_tags;
mod guilds;
mod instance;
mod invites;
mod messages;
mod mfa;
mod moderation;
mod pins;
mod polls;
mod ratelimit;
mod reactions;
mod relationships;
mod reports;
mod roles;
mod saved;
mod search;
mod sessions;
mod settings;
mod soundboard;
mod streams;
mod threads;
mod uploads;
mod users;
mod voice;

pub use auth::{FormOutcome, RESET_TOKEN_LENGTH, RegisterOutcome, is_reset_token};
pub use client::{
    ApiClient, Exchange, Observer, REDIRECT_NOT_FOLLOWED, SUDO_MODE_HEADER, Sudo, SudoToken,
    USER_AGENT,
};
pub use downloads::MediaDownload;
pub use error::{ApiError, Result, SUDO_VERIFICATION_CODES};
pub use fluxer_proto::models::RefreshedUrl;
pub use guild_settings::GuildKey;
pub use instance::{DISCOVERY_MAX_BYTES, WEB_APP_DISCOVERY_MAX_BYTES, web_app_api};
pub use ratelimit::MAX_RETRY_WAIT;
pub use soundboard::{MAX_MEDIA_BYTES, SoundUpload};
pub use uploads::{Progress, UploadBody, UploadFile};
