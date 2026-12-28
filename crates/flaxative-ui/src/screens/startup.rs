//! The start-up screen: what the window shows while a saved login is checked and the client
//! connects, instead of the login form (#1320). It clones the original's splash screen
//! (`fork:fluxer_app/src/features/app/components/layout/SplashScreen.{tsx,module.css}`,
//! shown by `RootComponent.tsx` while `isAuthenticated && !canNavigateToProtectedRoutes`): the
//! Fluxer icon with its pulse, a loading quote with its author
//! (`fork:fluxer_app/src/media/data/SplashQuotes.ts`), and at the bottom, once the client
//! has trouble connecting, "Connection issues?" (`ConnectionIssuesLinks.tsx`).
//!
//! - [`shown`] says when: a stored token is being checked (also while the instance cannot
//!   be reached and the check waits to start again), or the session is logged in and the
//!   gateway's first live `READY` has not come yet (the cached data of the last session is
//!   not "connected"). A refused token ends the check: the login form shows its message.
//! - [`model`] computes what it shows; [`view`] draws it.
//!
//! The "Connection issues?" row shows, as the original's, once the screen has been up for
//! [`PROBLEMS_DELAY`] whatever the connection is doing (a stall in any state keeps a way
//! out), and also sooner while the check of the saved login waits for its next attempt or
//! the gateway reconnects.
//!
//! Deviations: the original's connection-issues links go to its hosted status page, which a
//! self-hosted instance does not have; here the row offers "Log out" instead, the way back
//! to the login form (it forgets the saved login). Only the English quotes exist (the client
//! has no translations).

use std::time::Duration;

use flaxative_core::{App, Auth, GatewayState, UserAction};
use iced::advanced::widget::Tree;
use iced::advanced::{Layout, Widget, layout, renderer};
use iced::widget::{button, column, container, row, stack, svg, text};
use iced::{Border, Center, Color, Fill, Length, Padding, Rectangle, Size, border, mouse};

use crate::Element;
use crate::theme::fonts::{FONT_SANS_ITALIC, FONT_SANS_SEMIBOLD};
use crate::theme::icons::{self, IconName};
use crate::theme::{Theme, palette};

/// The original's "Connection issues?" prompt.
pub const CONNECTION_ISSUES: &str = "Connection issues?";
/// The link that ends the attempt and returns to the login form.
pub const LOG_OUT: &str = "Log out";

/// `SplashScreen.tsx` `PROBLEMS_DELAY`: how long the screen is up before the
/// connection-issues row shows, whatever the connection state.
pub const PROBLEMS_DELAY: Duration = Duration::from_secs(10);

/// `.iconWrapper`, `.icon { width: 7rem; height: 7rem }` (from 768 px wide).
const ICON: f32 = 112.0;
/// `.splashContent { gap: var(--spacing-8) }`.
const GAP: f32 = 32.0;
/// `.splashContent { max-width: 42rem }` (from 1024 px wide).
const CONTENT_MAX_WIDTH: f32 = 672.0;
/// `.splashOverlay { padding-inline: var(--spacing-12) }` (from 768 px wide).
const SIDE_PADDING: f32 = 48.0;
/// `.quoteContainer { min-height: 4rem; padding: 0 var(--spacing-4) }`.
const QUOTE_MIN_HEIGHT: f32 = 64.0;
const QUOTE_PADDING: f32 = 16.0;
/// `.quote { font-size: 1rem; line-height: 1.4 }` (from 640 px wide).
const QUOTE_SIZE: f32 = 16.0;
/// `.quoteSource { font-size: 0.75rem; margin-top: var(--spacing-1) }` (from 640 px wide).
const SOURCE_SIZE: f32 = 12.0;
/// `.connectionIssuesOverlay { bottom: var(--spacing-8) }` (from 768 px wide).
const ISSUES_BOTTOM: f32 = 32.0;
/// `.prompt`, `.link { font-size: 0.8125rem }`; `.container { gap: var(--spacing-2) }`.
const ISSUES_SIZE: f32 = 13.0;
const ISSUES_GAP: f32 = 8.0;
/// `animation: splashPulse 1.5s cubic-bezier(0, 0, 0.2, 1) infinite`.
const PULSE_PERIOD: Duration = Duration::from_millis(1500);
/// `@keyframes splashPulse`: at 0 % `scale(1)`, `opacity: 0.75`; from 75 % on `scale(2)`,
/// `opacity: 0`.
const PULSE_OPACITY: f32 = 0.75;
const PULSE_GROWTH: f32 = 1.0;
const PULSE_ACTIVE: f32 = 0.75;

/// A loading quote and who wrote it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Quote {
    pub text: &'static str,
    pub source: &'static str,
}

const fn quote(text: &'static str, source: &'static str) -> Quote {
    Quote { text, source }
}

/// The original's English quotes (`SplashQuotes.ts`, `PRODUCT_NAME` = "Fluxer",
/// `PREMIUM_PRODUCT_NAME` = "Plutonium", `SPLASH_IRC_SERVER` = "irc.fluxer.com:6667"), in its
/// order; the last one counts them all.
pub const QUOTES: [Quote; 40] = [
    quote("Aren't you supposed to be sleeping?", "kitkatz"),
    quote(
        "After careful consideration, we have decided we did, in fact, need loading lines.",
        "vky",
    ),
    quote(
        "There is no cloud... only other people's computers.",
        "Siliconic",
    ),
    quote(
        "Did you know that Fluxer spelled backwards makes no sense? Why would you do that?",
        "jackzie",
    ),
    quote(
        "Have you considered touching grass while you wait?",
        "Lilith",
    ),
    quote(
        "Unfortunately, it doesn't run on regular unleaded gasoline. It requires something with \
         a little more kick. Plutonium.",
        "Cookie",
    ),
    quote("9/10 dentists recommend Fluxer.", "Hugopuntocom"),
    quote("Is this thing on?", "Pufty"),
    quote("Now supports sending messages over the Internet!", "99"),
    quote(
        "Flux capacitors use 99.99% less water than your typical AI data center!",
        "snappyapple632",
    ),
    quote("No soldering skills required!", "99"),
    quote("Removed Herobrine.", "Manfre"),
    quote(
        "Please enjoy this loading quote while you wait.",
        "illspirit",
    ),
    quote(
        "Fluxer is 100% powered by flux capacitors. And furries. We don't forget about the \
         furries.",
        "jb",
    ),
    quote("Unable to decrypt loading quote.", "SteveLinkNoah"),
    quote(
        "Remember to hydrate! Or don't, I'm not the boss of you.",
        "jb",
    ),
    quote(
        "Congratulations! This is the special rare loading screen message!",
        "jb",
    ),
    quote("Nu \u{e4}r det dags f\u{f6}r en fika.", "Chip"),
    quote(
        "Is Fluxer loading? Why are you asking me? I'm just a loading screen!",
        "Caus",
    ),
    quote("Welcome back to 2015!", "Pan"),
    quote("Connecting to irc.fluxer.com:6667...", "viriona"),
    quote("Wait, hold on, I'm not ready yet!", "Vee"),
    quote("Feel that? That's Fluxer.", "TheFastestBoy"),
    quote(
        "The real Fluxer was the friends we made along the way.",
        "viriona",
    ),
    quote(
        "Is Fluxer an instrument? No, Fluxer is a communication platform.",
        "Comfy_Deer",
    ),
    quote("Hi! I'm a loading screen!", "jackzie"),
    quote("3 Billion Devices Run Fluxer.", "jackzie"),
    quote("To connect or not to connect, that is the question.", "Tea"),
    quote("Please do not the Fluxer.", "Chris"),
    quote("I am the one who fluxes.", "Anonymous"),
    quote(
        "Installing Fluxer on the nearest smart fridge...",
        "TyphonBagrid",
    ),
    quote("Ya like Jazz?", "catnaros"),
    quote(
        "If it smells like chicken, you're holding the soldering iron wrong.",
        "viriona",
    ),
    quote("Everything is in flux.", "Alyx"),
    quote("Happy new year 1999!", "99"),
    quote("Heating up the engine.", "Ray"),
    quote("Pong!", "Cookie"),
    quote("Every day I'm fluxin' it.", "Liminalis"),
    quote("I am the word", "Bird"),
    quote(
        "Your odds of landing on this particular loading quote were 1 in 40.",
        "vky",
    ),
];

/// The quote shown for `seed` (the shell picks the seed at random once per start, as the
/// original picks once per splash).
#[must_use]
pub fn pick(seed: usize) -> Quote {
    QUOTES[seed % QUOTES.len()]
}

/// Whether the window shows the start-up screen instead of the login form or the main
/// screen (see the module's documentation).
#[must_use]
pub fn shown(app: &App) -> bool {
    let session = &app.session;
    match session.auth {
        Auth::Discovering | Auth::LoggingIn => session.is_restoring(),
        // `READY` brings the account's settings; the cached ones of the last session leave
        // the store stale until it comes.
        Auth::LoggedIn { .. } => app.stale || session.user_settings.is_none(),
        Auth::LoggedOut { .. }
        | Auth::AwaitingTotp { .. }
        | Auth::Registering
        | Auth::Recovering
        | Auth::Browser
        | Auth::Identifying => false,
    }
}

/// What the start-up screen shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StartupModel {
    pub quote: Quote,
    /// The screen has been up for [`PROBLEMS_DELAY`], or the instance could not be reached
    /// and the client is trying again: the "Connection issues?" row with "Log out" shows.
    pub connection_issues: bool,
    /// The instance that cannot be reached, named in the connection-issues row
    /// ([`StartupModel::issues_text`]) while other accounts are signed in (multi-instance
    /// spec §6.4, plan Task 21); `None` with one account, as before.
    pub host: Option<String>,
}

impl StartupModel {
    /// The model with the unreachable instance `host` named ([`StartupModel::host`]).
    #[must_use]
    pub fn with_host(self, host: Option<String>) -> StartupModel {
        StartupModel { host, ..self }
    }

    /// The connection-issues row's prompt: "Connection issues?", or with the host
    /// "Connection issues with elsewhere.example?".
    #[must_use]
    pub fn issues_text(&self) -> String {
        match &self.host {
            Some(host) => format!("Connection issues with {host}?"),
            None => CONNECTION_ISSUES.to_owned(),
        }
    }
}

/// Computes the start-up screen's model; `seed` picks the quote ([`pick`]), `waited` is how
/// long the screen has been up.
#[must_use]
pub fn model(app: &App, seed: usize, waited: Duration) -> StartupModel {
    let session = &app.session;
    StartupModel {
        quote: pick(seed),
        connection_issues: waited >= PROBLEMS_DELAY
            || session.restore_retrying()
            || session.gateway == GatewayState::Reconnecting,
        host: None,
    }
}

/// A message of the start-up screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Message {
    /// "Log out": end the attempt, forget the saved login, show the login form.
    LogOut,
}

/// What the store has to be told for `message`.
#[must_use]
pub fn update(message: Message) -> Vec<UserAction> {
    match message {
        Message::LogOut => vec![UserAction::Logout],
    }
}

/// Where the icon's pulse is after `elapsed` of the animation clock: its scale and
/// opacity. With less motion the pulse stands still at its first frame.
#[must_use]
pub fn pulse(elapsed: Duration, reduced_motion: bool) -> (f32, f32) {
    if reduced_motion {
        return (1.0, PULSE_OPACITY);
    }
    let period = PULSE_PERIOD.as_secs_f32();
    let phase = (elapsed.as_secs_f32() % period) / period;
    let progress = ease_out((phase / PULSE_ACTIVE).min(1.0));
    (
        1.0 + PULSE_GROWTH * progress,
        PULSE_OPACITY * (1.0 - progress),
    )
}

/// `cubic-bezier(0, 0, 0.2, 1)` at `x` in `[0, 1]`.
fn ease_out(x: f32) -> f32 {
    // x(t) = 3(1-t)t²·0.2 + t³ ... solved for t by bisection; y(t) = 3(1-t)t² + t³.
    let bezier = |t: f32, p1: f32, p2: f32| {
        let u = 1.0 - t;
        3.0 * u * u * t * p1 + 3.0 * u * t * t * p2 + t * t * t
    };
    let (mut low, mut high) = (0.0_f32, 1.0_f32);
    for _ in 0..24 {
        let mid = f32::midpoint(low, high);
        if bezier(mid, 0.0, 0.2) < x {
            low = mid;
        } else {
            high = mid;
        }
    }
    bezier(f32::midpoint(low, high), 0.0, 1.0)
}

/// Draws the start-up screen; the pulse at `elapsed` of the animation clock.
pub fn view<'a>(
    model: &StartupModel,
    elapsed: Duration,
    reduced_motion: bool,
) -> Element<'a, Message> {
    let (scale, opacity) = pulse(elapsed, reduced_motion);
    // `FluxerIcon`: the waves in `--brand-primary-fill` on a `--brand-primary` disc.
    let icon = container(
        svg(icons::svg(IconName::FluxerMark))
            .width(ICON)
            .height(ICON)
            .style(|theme: &Theme, _| svg::Style {
                color: Some(theme.colors().brand_primary_fill),
            }),
    )
    .style(|theme: &Theme| container::Style {
        background: Some(theme.colors().brand_primary.into()),
        border: border::rounded(ICON / 2.0),
        ..container::Style::default()
    });
    let icon = stack![
        Element::new(Pulse {
            size: ICON,
            scale,
            opacity,
        }),
        icon
    ];

    let quote = container(
        column![
            text(model.quote.text)
                .size(QUOTE_SIZE)
                .line_height(1.4)
                .font(FONT_SANS_ITALIC)
                .width(Fill)
                .align_x(Center)
                .style(palette::text::secondary),
            // `.quoteSource { text-transform: uppercase; letter-spacing: 0.05em;
            // font-weight: 600 }`.
            text(model.quote.source.to_uppercase())
                .size(SOURCE_SIZE)
                .font(FONT_SANS_SEMIBOLD)
                .width(Fill)
                .align_x(Center)
                .style(palette::text::muted),
        ]
        .spacing(4)
        .width(Fill),
    )
    .width(Fill)
    .center_y(QUOTE_MIN_HEIGHT)
    .padding(Padding::from([0.0, QUOTE_PADDING]));

    let content = container(
        column![icon, quote]
            .spacing(GAP)
            .align_x(Center)
            .width(Fill)
            .max_width(CONTENT_MAX_WIDTH),
    )
    .center(Fill)
    .padding(Padding::from([0.0, SIDE_PADDING]));

    let issues: Option<Element<'a, Message>> = model.connection_issues.then(|| {
        container(
            column![
                text(model.issues_text())
                    .size(ISSUES_SIZE)
                    .line_height(1.4)
                    .style(palette::text::secondary),
                row![
                    button(text(LOG_OUT).size(ISSUES_SIZE))
                        .padding(0)
                        .style(link_style)
                        .on_press(Message::LogOut),
                ],
            ]
            .spacing(ISSUES_GAP)
            .align_x(Center),
        )
        .width(Fill)
        .height(Fill)
        .align_x(Center)
        .align_bottom(Fill)
        .padding(Padding {
            bottom: ISSUES_BOTTOM,
            ..Padding::ZERO
        })
        .into()
    });

    // `.splashOverlay { background-color: var(--background-secondary) }`.
    container(stack![content].push(issues))
        .width(Fill)
        .height(Fill)
        .style(palette::container::secondary)
        .into()
}

/// `.link`: `--text-link` (the hover underline is not drawn: iced's text has none).
fn link_style(theme: &Theme, _status: button::Status) -> button::Style {
    button::Style {
        background: None,
        text_color: theme.colors().text_link,
        ..button::Style::default()
    }
}

/// The pulse behind the icon: a `--brand-primary` disc of `size` grown by `scale` around
/// its centre at `opacity`. It takes the icon's room in the layout and draws over its
/// edges, as the original's `position: absolute; inset: 0` disc with a CSS transform.
struct Pulse {
    size: f32,
    scale: f32,
    opacity: f32,
}

impl<Message> Widget<Message, Theme, iced::Renderer> for Pulse {
    fn size(&self) -> Size<Length> {
        Size::new(Length::Fixed(self.size), Length::Fixed(self.size))
    }

    fn layout(
        &mut self,
        _tree: &mut Tree,
        _renderer: &iced::Renderer,
        _limits: &layout::Limits,
    ) -> layout::Node {
        layout::Node::new(Size::new(self.size, self.size))
    }

    fn draw(
        &self,
        _tree: &Tree,
        renderer: &mut iced::Renderer,
        theme: &Theme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        _viewport: &Rectangle,
    ) {
        if self.opacity <= 0.0 {
            return;
        }
        let bounds = layout.bounds();
        let grown = self.size * self.scale;
        let disc = Rectangle {
            x: bounds.center_x() - grown / 2.0,
            y: bounds.center_y() - grown / 2.0,
            width: grown,
            height: grown,
        };
        let color: Color = theme.colors().brand_primary.scale_alpha(self.opacity);
        renderer::Renderer::fill_quad(
            renderer,
            renderer::Quad {
                bounds: disc,
                border: Border {
                    radius: (grown / 2.0).into(),
                    ..Border::default()
                },
                snap: false,
                ..renderer::Quad::default()
            },
            color,
        );
    }
}
