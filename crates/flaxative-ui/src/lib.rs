//! Fluxer iced views, widgets and theme; renders &App, emits CoreEvents, no I/O
//!
//! See `README.md` in this crate for what it does, how to use it and what it depends on.
//!
//! [`run`] is the application: it shows the latest `flaxative_core::ClientSnapshot` the runtime
//! publishes and puts what the user does into the runtime's client event queue as
//! `ClientEvent`s. [`view`] is a pure function of one account's `flaxative_core::App` and the
//! view-local state ([`Local`]), [`view_client`] the same of the client;
//! [`UiMessage`] is everything the shell reacts to. Each screen in [`screens`] has its own
//! message type, a model computed from `&App`, and a `view` drawing that model. [`testing`]
//! is for tests only: it draws an element offscreen and compares it with a golden image.
//! [`offscreen`] draws an element without a window; [`overlay`] is the in-game overlay's
//! content, drawn by it with iced's software renderer into a bitmap.

pub mod account_ui;
pub mod app;
pub mod cosmetic_fonts;
pub mod files;
pub mod images;
pub mod keybinds;
pub mod message;
pub mod offscreen;
pub mod overlay;
pub mod screens;
pub mod shell;
pub mod testing;
pub mod theme;
pub mod user_theme;
pub mod widgets;

pub use account_ui::AccountUi;
pub use app::{Local, Services, run, view, view_client};
pub use message::{Then, UiMessage, WindowEvent};

/// An iced element drawn with the client's [`theme::Theme`].
pub type Element<'a, Message> = iced::Element<'a, Message, theme::Theme, iced::Renderer>;
