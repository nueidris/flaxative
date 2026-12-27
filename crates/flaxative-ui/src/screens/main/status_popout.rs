//! The user area's popout (`fork:fluxer_app/src/features/app/components/floating/UserAreaPopout.{tsx,module.css}`,
//! Daily use 32, spec §3.3): a click on the user area's avatar and name opens it above them
//! (`position="top"`). It is the user's profile card (banner, 80 px avatar, name, username,
//! the custom status or "Set a custom status") with a footer: the action group (the status
//! button, "Copy user ID") and "Edit profile".
//!
//! The status button opens the status menu beside the card (`hoverDelay={0}`): Online,
//! Idle, Do not disturb and Invisible, each with its 14 px indicator in its status colour
//! (the original passes `monochromeColor` without `appearance="monochrome"`, so
//! `StatusIndicator` keeps `var(--status-*)`, #648) and, for the last two, a description. Every
//! status but Online has a caret; resting the pointer on the row for 200 ms opens its expiry
//! submenu (`hoverDelay={200}`, `UserAreaPopout.tsx:188`, #598: "Until I change it", "For 15
//! minutes", … "For 3 days"). A click on a row sets the status until changed, on
//! an expiry for that long; both close the popout. "Set a custom status" (or the custom
//! status itself) opens [`custom_status`](super::modals::custom_status). "Switch accounts"
//! follows the status button, as the original's (`UserAreaPopout.tsx:650-685`): a click opens
//! Settings → Accounts (multi-instance spec §6.3, plan Task 22); the original's submenu of
//! accounts on hover is that tab's list. In developer mode, "Copy build info" and "Copy voice
//! diagnostics" follow "Copy user ID" (Settings plan Task 20, #1226).
//!
//! Whether the popout is open is the store's (`app.presence.popout_open`, through
//! `UserAction::{OpenStatusPopout, CloseStatusPopout}`); where it opens, which menu is
//! unfolded and the custom status modal's draft are this view's ([`State`]).
//!
//! Once, on an instance with game activity, while "Detect the games I run" is off and the
//! notice has not been answered, the card carries the notice of Game activity spec §9.2
//! ("First run", plan Task 13): "New: show the game you're playing", with "Set up" (it opens
//! Settings → Privacy & safety) and "No thanks"; either answers it for good
//! (`GamesAction::DismissNotice`).
//!
//! The custom status line under a name (the user area, member list rows, DM rows) is
//! [`line_view`]: the emoji (1.125 em) and the text on one line, cut with an ellipsis
//! (`CustomStatusDisplay.module.css` `.constrained`).

use std::time::{Duration, Instant};

use flaxative_core::chat::EmojiRef;
use flaxative_core::games::icons::own_icon;
use flaxative_core::games::rules::{self, Broadcast};
use flaxative_core::games::{GamesAction, GamesSettingChange};
use flaxative_core::presence::{ActivityView, CustomStatusView, StatusPopoutModel, StatusRow};
use flaxative_core::selectors::members::display_name;
use flaxative_core::social::{FriendRowModel, FriendSubtext};
use flaxative_core::{App, IdKind, SettingsTab, UserAction};
use fluxer_proto::models::RelationshipType;
use fluxer_proto::{Endpoints, Snowflake, UserStatus};
use iced::widget::text::Wrapping;
use iced::widget::tooltip::Position;
use iced::widget::{
    Column, Space, button, column, container, mouse_area, responsive, row, space, stack, svg, text,
};
use iced::{Bottom, Center, Color, Fill, Font, Length, Padding, Pixels, Rectangle, border};

use super::media::{self, Animate};
use super::modals::custom_status;
use crate::Element;
use crate::theme::Theme;
use crate::theme::fonts::{FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::icons::{self, IconName};
use crate::theme::{palette, user_fonts};
use crate::widgets::emoji::{self, EmojiImages};
use crate::widgets::inline_flow::measure_text;
use crate::widgets::message_content::reactions::to_widget_emoji;
use crate::widgets::tooltip::tooltip_for;
use crate::widgets::{avatar, popout};

/// The placeholder of the custom status row.
pub const SET_CUSTOM_STATUS: &str = "Set a custom status";
/// The footer's button.
pub const EDIT_PROFILE: &str = "Edit profile";
/// The action group's last row.
pub const COPY_USER_ID: &str = "Copy user ID";
/// The row after the status button (`UserAreaPopout.tsx:680`): it opens Settings → Accounts
/// (multi-instance plan Task 22).
pub const SWITCH_ACCOUNTS: &str = "Switch accounts";
/// "Copy build info" (`UserAreaPopout.tsx:614`), in developer mode.
pub const COPY_BUILD_INFO: &str = "Copy build info";
/// "Copy voice diagnostics" (`UserAreaPopout.tsx:627`), in developer mode (#1226).
pub const COPY_VOICE_DIAGNOSTICS: &str = "Copy voice diagnostics";
/// Its hint while in a call (`UserAreaPopout.tsx:628`).
pub const IN_A_CALL: &str = "In a call";
/// The game activity notice (Game activity spec §9.2 "First run"; no original).
pub const GAME_NOTICE_TITLE: &str = "New: show the game you're playing";
/// Its buttons.
pub const GAME_NOTICE_SET_UP: &str = "Set up";
pub const GAME_NOTICE_NO_THANKS: &str = "No thanks";

/// The profile card: `--profile-popout-content-width` (18.75 rem) and its 0.15625 rem
/// borders, as the profile popout.
pub const WIDTH: f32 = super::profile_popout::WIDTH;
const BORDER: f32 = 2.5;
const RADIUS: f32 = 6.0;
/// The banner of a profile without one (`ProfileCardBanner`, `.banner { height }` without an
/// image, less the avatar's overhang).
const BANNER_HEIGHT: f32 = 60.0;
const AVATAR: f32 = 80.0;
const AVATAR_RING: f32 = 3.2;
/// The avatar's top edge over the banner's bottom.
const AVATAR_LEFT: f32 = 10.0;
/// `.profileCardContent { padding: 0 1rem }`, the gap between its lines.
const CONTENT_PADDING: f32 = 16.0;
const CONTENT_GAP: f32 = 4.0;
/// `ProfileCardUserInfo`: the name (1.25 rem semibold) and the username (0.875 rem).
const NAME_SIZE: f32 = 20.0;
const NAME_LINE_HEIGHT: f32 = 24.0;
const TAG_SIZE: f32 = 14.0;
const TAG_LINE_HEIGHT: f32 = 18.0;
/// `.customStatusPlaceholder { font-size: 0.75rem; line-height: 1rem; gap: 0.25em }`, its
/// 14 px Smiley; the custom status itself is `.profileCustomStatusText` (0.875 rem).
const PLACEHOLDER_SIZE: f32 = 12.0;
const PLACEHOLDER_LINE_HEIGHT: f32 = 16.0;
const PLACEHOLDER_ICON: f32 = 14.0;
const CARD_STATUS_SIZE: f32 = 14.0;
const CARD_STATUS_LINE_HEIGHT: f32 = 18.0;
/// `.footer { gap: 0.75rem }` inside `ProfileCardFooter`'s 1 rem padding.
const FOOTER_GAP: f32 = 12.0;
const FOOTER_PADDING: f32 = 12.0;
/// `.actionGroup { border-radius: 0.75rem }`.
const GROUP_RADIUS: f32 = 12.0;
/// `.actionButton { gap: 0.625rem; padding: 0.625rem 0.75rem }`.
const ACTION_GAP: f32 = 10.0;
const ACTION_PADDING: Padding = Padding {
    top: 10.0,
    right: 12.0,
    bottom: 10.0,
    left: 12.0,
};
/// `.actionIcon { width: 1.375rem }`; the icons are 16 px, the status indicator 14 px.
const ACTION_ICON_BOX: f32 = 22.0;
const ACTION_ICON: f32 = 16.0;
/// `.actionLabel { font-size: 0.8125rem; line-height: 1.25 }`.
const ACTION_LABEL_SIZE: f32 = 13.0;
const ACTION_LABEL_LINE_HEIGHT: f32 = 16.25;
/// `.actionHint { font-size: 0.6875rem; line-height: 1.25 }`, under the label
/// (`.actionContent { gap: 0.125rem }`).
const ACTION_HINT_SIZE: f32 = 11.0;
const ACTION_HINT_LINE_HEIGHT: f32 = 13.75;
const ACTION_HINT_GAP: f32 = 2.0;
/// `.actionDivider { margin-inline: 0.75rem; height: 0.0625rem; opacity: 0.3 }`.
const DIVIDER_INSET: f32 = 12.0;
const DIVIDER_OPACITY: f32 = 0.3;
/// The carets (`CaretRightIcon size={14}`).
const CARET: f32 = 14.0;
/// `StatusIndicator size={14}`.
pub const INDICATOR: f32 = 14.0;
/// `.statusMenu { width: 17.5rem; margin-inline-start: 1rem }`, 8 px past the button
/// (`offsetMainAxis={8}`).
const STATUS_MENU_WIDTH: f32 = 280.0;
const STATUS_MENU_GAP: f32 = 8.0 + 16.0;
/// `.expiryPopup { width: 13.75rem; margin-inline-start: 0.375rem }`, 8 px past its row.
const EXPIRY_WIDTH: f32 = 220.0;
const EXPIRY_GAP: f32 = 8.0 + 6.0;
/// `ContextMenu.module.css` `.submenuPopover`: the menu card's padding, border and radius.
const MENU_PADDING: f32 = 6.0;
const MENU_RADIUS: f32 = 8.0;
/// `.item { min-height: 2rem; padding: 0.3125rem 0.5rem; border-radius: 0.375rem }`.
const ITEM_HEIGHT: f32 = 32.0;
const ITEM_PADDING: Padding = Padding {
    top: 6.0,
    right: 9.0,
    bottom: 6.0,
    left: 9.0,
};
const ITEM_RADIUS: f32 = 6.0;
/// `.statusMenuItem { grid-template-columns: 1.125rem 1fr auto }`, `.item { gap: 0.5rem }`.
const STATUS_ICON_BOX: f32 = 18.0;
const ITEM_GAP: f32 = 8.0;
/// `.statusMenuLabel { font-size: 0.875rem; line-height: 1.125rem }`, `.expiryLabel`.
const ITEM_LABEL_SIZE: f32 = 14.0;
const ITEM_LABEL_LINE_HEIGHT: f32 = 18.0;
/// `.itemHint { font-size: 0.75rem; line-height: 1rem }`.
const HINT_SIZE: f32 = 12.0;
const HINT_LINE_HEIGHT: f32 = 16.0;

/// The custom status line's text (`.userStatus`, `.memberCustomStatus`, `.dmItemSubtext`:
/// 0.6875 rem, weight 500).
pub const LINE_SIZE: f32 = 11.0;
/// Their line height (`--member-list-item-status-line-height: 0.875rem`).
pub const LINE_HEIGHT: f32 = 14.0;
/// `.statusEmoji { width: 1.125em }` (and `margin-inline-end: 0.25em`, see [`line_view`]).
const LINE_EMOJI: f32 = LINE_SIZE * 1.125;
/// `color-mix(in srgb, var(--text-primary-muted) 85%, transparent)`.
pub const LINE_ALPHA: f32 = 0.85;
/// What `text-overflow: ellipsis` ends a cut line with.
const ELLIPSIS: char = '…';

/// How long the pointer rests on a status row before its expiry submenu opens
/// (`hoverDelay={200}`, `UserAreaPopout.tsx:188`).
pub const EXPIRY_HOVER_DELAY: Duration = Duration::from_millis(200);

/// The popout's view state.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    /// The user area's avatar and name, in window coordinates: the popout opens above them.
    pub anchor: Option<Rectangle>,
    /// The status menu is unfolded beside the card.
    pub status_menu: bool,
    /// The status row (of [`StatusPopoutModel::rows`]) whose expiry submenu is open.
    pub expiry: Option<usize>,
    /// The status row the pointer is on and when its submenu opens
    /// ([`EXPIRY_HOVER_DELAY`] after it came; the shell's timer sends
    /// [`Message::ExpiryDue`]).
    pub expiry_hover: Option<(usize, Instant)>,
    /// The custom status modal, while it is open.
    pub custom_status: Option<custom_status::Form>,
    /// The own activity line's menu (Game activity spec §9.3) is open above the line, at
    /// these bounds (window coordinates).
    pub activity_menu: Option<Rectangle>,
}

impl State {
    /// Folds the menus away, as the popout closes.
    fn fold(&mut self) {
        self.status_menu = false;
        self.expiry = None;
        self.expiry_hover = None;
    }

    /// When the hovered status row's submenu is due to open, for the shell's timer; `None`
    /// when none waits.
    #[must_use]
    pub fn expiry_due(&self) -> Option<Instant> {
        self.expiry_hover.map(|(_, due)| due)
    }

    /// Escape: closes the custom status modal; `true` if it was open.
    pub fn close_modal(&mut self) -> bool {
        self.custom_status.take().is_some()
    }
}

/// What the user did on the user area or in the popout.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    /// The user area's avatar and name were clicked, at these bounds: open the popout, or
    /// close it when it is open (`usePopout` toggles).
    Open(Rectangle),
    /// A click outside it.
    Close,
    /// The status button was hovered or clicked (`true`), or another action row was hovered.
    StatusMenu(bool),
    /// The pointer came onto a status row: its expiry submenu opens after
    /// [`EXPIRY_HOVER_DELAY`] (`None`, or Online, closes the open one at once).
    Expiry(Option<usize>),
    /// The pointer left this status row before its submenu opened.
    ExpiryLeft(usize),
    /// The hovered row's delay is up: its submenu opens.
    ExpiryDue,
    /// A status row was clicked: that status until changed.
    SetStatus(usize),
    /// An expiry of a status row's submenu was clicked.
    SetStatusFor {
        row: usize,
        option: usize,
    },
    /// "Set a custom status", or the custom status shown on the card.
    CustomStatus,
    EditProfile,
    /// "Switch accounts": Settings → Accounts (multi-instance plan Task 22).
    SwitchAccounts,
    CopyUserId,
    /// "Copy build info" (developer mode): the tray's build line (Settings plan Task 20).
    CopyBuildInfo,
    /// The game activity notice's "Set up": answered, and Settings → Privacy & safety.
    GameNoticeSetUp,
    /// Its "No thanks": answered; the popout stays open.
    GameNoticeDismiss,
    /// The own activity line was clicked, at these bounds: open its menu, or close it when
    /// it is open (Game activity spec §9.3).
    ActivityMenu(Rectangle),
    /// A click outside the activity menu.
    CloseActivityMenu,
    /// An entry of the activity menu was clicked.
    Activity(ActivityItem),
    /// "Copy voice diagnostics" (developer mode, #1226): the runtime gathers `--debug-info`'s
    /// text and the store copies it.
    CopyVoiceDiagnostics,
}

/// Applies `message` and says what the store is told.
pub fn update(state: &mut State, message: Message, app: &App) -> Vec<UserAction> {
    match message {
        Message::Open(bounds) => {
            state.fold();
            // The two never show together: the popout folds the activity menu away.
            state.activity_menu = None;
            if app.presence.popout_open {
                return vec![UserAction::CloseStatusPopout];
            }
            state.anchor = Some(bounds);
            vec![UserAction::OpenStatusPopout]
        }
        Message::Close => {
            state.fold();
            vec![UserAction::CloseStatusPopout]
        }
        Message::StatusMenu(open) => {
            state.status_menu = open;
            if !open {
                state.expiry = None;
                state.expiry_hover = None;
            }
            Vec::new()
        }
        Message::Expiry(row) => {
            let popout = flaxative_core::selectors::status_popout(app);
            let row = row.filter(|row| {
                popout
                    .rows
                    .get(*row)
                    .is_some_and(|row| !row.expiry.is_empty())
            });
            match row {
                // Its submenu is open already.
                Some(row) if state.expiry == Some(row) => state.expiry_hover = None,
                // `hoverDelay={200}`: the open one stays until this one opens.
                Some(row) => {
                    state.expiry_hover = Some((row, Instant::now() + EXPIRY_HOVER_DELAY));
                }
                None => {
                    state.expiry = None;
                    state.expiry_hover = None;
                }
            }
            Vec::new()
        }
        Message::ExpiryLeft(row) => {
            if state
                .expiry_hover
                .is_some_and(|(hovered, _)| hovered == row)
            {
                state.expiry_hover = None;
            }
            Vec::new()
        }
        Message::ExpiryDue => {
            if let Some((row, _)) = state.expiry_hover.take()
                && state.status_menu
            {
                state.expiry = Some(row);
            }
            Vec::new()
        }
        Message::SetStatus(row) => {
            let popout = flaxative_core::selectors::status_popout(app);
            match popout.rows.get(row) {
                Some(row) => close_with(state, row.action.clone()),
                None => Vec::new(),
            }
        }
        Message::SetStatusFor { row, option } => {
            let popout = flaxative_core::selectors::status_popout(app);
            match popout.rows.get(row).and_then(|row| row.expiry.get(option)) {
                Some(option) => close_with(state, option.action.clone()),
                None => Vec::new(),
            }
        }
        Message::CustomStatus => {
            state.fold();
            state.custom_status = Some(custom_status::Form::open(app));
            vec![UserAction::CloseStatusPopout]
        }
        Message::EditProfile => close_with(
            state,
            UserAction::OpenSettings(Some(SettingsTab::MyProfile)),
        ),
        // `openManageAccounts`: the popout closes, the accounts' list opens.
        Message::SwitchAccounts => {
            close_with(state, UserAction::OpenSettings(Some(SettingsTab::Accounts)))
        }
        Message::GameNoticeSetUp => {
            state.fold();
            vec![
                UserAction::CloseStatusPopout,
                UserAction::Games(GamesAction::DismissNotice),
                UserAction::OpenSettings(Some(SettingsTab::PrivacySafety)),
            ]
        }
        Message::GameNoticeDismiss => vec![UserAction::Games(GamesAction::DismissNotice)],
        // `handleCopyUserId` leaves the popout open.
        Message::CopyUserId => app
            .session
            .user()
            .map(|me| UserAction::CopyId(IdKind::User, me.id))
            .into_iter()
            .collect(),
        // `handleCopyBuildInfo`: the build line the tray copies; the popout stays open.
        Message::CopyBuildInfo => vec![UserAction::Shell(flaxative_core::ShellAction::Tray(
            flaxative_core::shell::TrayAction::CopyBuildInfo,
        ))],
        // `handleCopyStats`: the popout stays open; the store toasts once it is copied.
        Message::CopyVoiceDiagnostics => vec![UserAction::Settings(
            flaxative_core::settings::SettingsAction::CopyVoiceDiagnostics,
        )],
        Message::ActivityMenu(bounds) => {
            state.activity_menu = match state.activity_menu {
                Some(_) => None,
                None => Some(bounds),
            };
            // Opening the menu closes the popout.
            if state.activity_menu.is_some() && app.presence.popout_open {
                state.fold();
                return vec![UserAction::CloseStatusPopout];
            }
            Vec::new()
        }
        Message::CloseActivityMenu => {
            state.activity_menu = None;
            Vec::new()
        }
        Message::Activity(item) => {
            state.activity_menu = None;
            activity_action(app, item).into_iter().collect()
        }
    }
}

/// Closes the popout, then `action` (`handleSelect` and `PopoutCommands.close()`).
fn close_with(state: &mut State, action: UserAction) -> Vec<UserAction> {
    state.fold();
    vec![UserAction::CloseStatusPopout, action]
}

/// What the open popout shows.
#[derive(Clone, Debug)]
pub struct PopoutModel {
    pub user_id: Snowflake,
    /// `getNickname(user, null)`.
    pub name: String,
    pub username: String,
    pub avatar: flaxative_core::Avatar,
    /// The card's border and banner (`getUserAccentColor`).
    pub accent: Color,
    /// The status the indicator and the button show.
    pub status: UserStatus,
    pub status_label: String,
    /// The custom status, or `None` for the placeholder.
    pub custom_status: Option<CustomStatusView>,
    pub set_custom_status: &'static str,
    pub edit_profile: &'static str,
    /// "Switch accounts", after the status button (multi-instance plan Task 22).
    pub switch_accounts: &'static str,
    pub copy_user_id: &'static str,
    /// "Copy build info", in developer mode only (`UserAreaPopout.tsx:603-617`, Settings plan
    /// Task 20), when the build is known.
    pub copy_build_info: bool,
    /// "Copy voice diagnostics", in developer mode only (`UserAreaPopout.tsx:619-631`), with
    /// its hint while in a call (`VoiceRuntime.connected`): `Some(hint)`.
    pub copy_voice_diagnostics: Option<Option<&'static str>>,
    /// The status menu's rows (`STATUS_ORDER`).
    pub rows: Vec<StatusRow>,
    pub status_menu: bool,
    pub expiry: Option<usize>,
    /// The game activity notice, while it is to be shown.
    pub game_notice: Option<GameNotice>,
}

/// The game activity notice of the card (Game activity spec §9.2 "First run").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GameNotice {
    pub title: &'static str,
    pub set_up: &'static str,
    pub no_thanks: &'static str,
}

/// The notice, while it is to be shown: the settings are loaded, it was never answered,
/// detection is off and the server has game activity.
#[must_use]
pub fn game_notice(app: &App) -> Option<GameNotice> {
    let games = &app.machine.settings.as_ref()?.games;
    let show = !games.notice_seen && !games.detect && app.session.presence_activities;
    show.then_some(GameNotice {
        title: GAME_NOTICE_TITLE,
        set_up: GAME_NOTICE_SET_UP,
        no_thanks: GAME_NOTICE_NO_THANKS,
    })
}

/// The popout, while the store has it open and the user is logged in.
#[must_use]
pub fn model(app: &App, state: &State) -> Option<PopoutModel> {
    let StatusPopoutModel {
        open,
        current,
        custom_status,
        rows,
    } = flaxative_core::selectors::status_popout(app);
    if !open {
        return None;
    }
    let me = app.session.user()?;
    let accent = app.users.get(me.id).map_or(
        flaxative_core::selectors::profile::DEFAULT_ACCENT_COLOR,
        |user| flaxative_core::selectors::profile::accent_color(user, None),
    );
    Some(PopoutModel {
        user_id: me.id,
        name: display_name(app, me.id, None),
        username: me.username.clone(),
        avatar: media::user_avatar(app, me.id, None),
        accent: rgb(accent),
        status_label: flaxative_core::presence::status_label(&current).to_owned(),
        status: current,
        custom_status,
        set_custom_status: SET_CUSTOM_STATUS,
        edit_profile: EDIT_PROFILE,
        switch_accounts: SWITCH_ACCOUNTS,
        copy_user_id: COPY_USER_ID,
        copy_build_info: app.user_settings.developer_mode() && app.machine.update.build().is_some(),
        copy_voice_diagnostics: app.user_settings.developer_mode().then(|| {
            matches!(
                app.voice.connection,
                flaxative_core::voice::VoiceConnection::Connected { .. }
            )
            .then_some(IN_A_CALL)
        }),
        rows,
        status_menu: state.status_menu,
        expiry: state.expiry,
        game_notice: game_notice(app),
    })
}

fn rgb(color: u32) -> Color {
    palette::server_color(color)
}

/// The custom status of `user_id` a row shows under their name; `None` when they have none
/// or it has ended (`flaxative_core::presence::custom_status`).
#[must_use]
pub fn line(app: &App, user_id: Snowflake) -> Option<CustomStatusView> {
    flaxative_core::presence::custom_status(app, user_id)
}

/// The instance's endpoints, for the emoji images.
#[must_use]
pub fn endpoints(app: &App) -> Option<&Endpoints> {
    match &app.session.auth {
        flaxative_core::Auth::LoggedIn { endpoints, .. } => Some(endpoints),
        _ => None,
    }
}

/// The URLs of the custom status emoji the main screen shows: the user's, the member list's
/// and the DM rows' (still images; Twemoji for a Unicode emoji).
#[must_use]
pub fn wanted(app: &App, users: impl IntoIterator<Item = Snowflake>) -> Vec<url::Url> {
    let Some(endpoints) = endpoints(app) else {
        return Vec::new();
    };
    users
        .into_iter()
        .filter_map(|user| line(app, user)?.emoji)
        .filter_map(|emoji| emoji::url(&to_widget_emoji(&emoji), endpoints, LINE_EMOJI, false))
        .collect()
}

/// The URLs of the emoji of `statuses` as a row's line shows them (still images): the member
/// list's rows, whose custom status is their own list entry's (#1537).
#[must_use]
pub fn wanted_of<'a>(
    app: &App,
    statuses: impl IntoIterator<Item = &'a CustomStatusView>,
) -> Vec<url::Url> {
    let Some(endpoints) = endpoints(app) else {
        return Vec::new();
    };
    statuses
        .into_iter()
        .filter_map(|status| status.emoji.as_ref())
        .filter_map(|emoji| emoji::url(&to_widget_emoji(emoji), endpoints, LINE_EMOJI, false))
        .collect()
}

/// `text` as it fits in `room` on one line at `size` (weight 500): whole, or cut and ended
/// with an ellipsis (`white-space: nowrap; text-overflow: ellipsis`).
#[must_use]
pub fn ellipsize(text: &str, room: f32, size: f32) -> String {
    ellipsize_in(text, room, size, FONT_SANS_MEDIUM)
}

/// [`ellipsize`] in `font`.
#[must_use]
pub fn ellipsize_in(text: &str, room: f32, size: f32, font: Font) -> String {
    let width = |text: &str| measure_text(text, font, size);
    if width(text) <= room {
        return text.to_owned();
    }
    let ends: Vec<usize> = text
        .char_indices()
        .map(|(index, _)| index)
        .skip(1)
        .chain([text.len()])
        .collect();
    let cut = |end: usize| format!("{}{ELLIPSIS}", text[..end].trim_end());
    // The longest prefix that fits with the ellipsis: the width only grows with the prefix.
    let fits = ends.partition_point(|&end| width(&cut(end)) <= room);
    match fits {
        0 => ELLIPSIS.to_string(),
        fits => cut(ends[fits - 1]),
    }
}

/// `name` cut with an ellipsis to `room` ([`fitted`]) at `size` in `font` on a `line_height`
/// line, in `color`; cut, with the whole name as its tooltip.
pub(super) fn fitted_label<'a, M: 'a>(
    name: &str,
    room: f32,
    size: f32,
    line_height: f32,
    font: Font,
    color: impl Fn(&Theme) -> Color + 'a,
) -> Element<'a, M> {
    let shown = fitted(name, room, size, font);
    let cut = shown != name;
    let label = text(shown)
        .size(size)
        .line_height(Pixels(line_height))
        .font(font)
        .wrapping(Wrapping::None)
        .style(move |theme: &Theme| text::Style {
            color: Some(color(theme)),
        });
    if cut {
        tooltip_for(label, name, Position::Top).into()
    } else {
        label.into()
    }
}

/// `text` cut to `width` at `size` in `font` ([`ellipsize_in`]), remembered per text, width,
/// size and font: the lists are laid out again on every tick, and measuring shapes the text. A
/// few hundred entries at most (it starts over past that).
fn fitted(text: &str, width: f32, size: f32, font: Font) -> String {
    use std::cell::RefCell;
    use std::collections::HashMap;
    const MAX_ENTRIES: usize = 256;
    type Key = (String, u32, u32, Font, u64);
    thread_local! {
        static FITTED: RefCell<HashMap<Key, String>> = RefCell::new(HashMap::new());
    }
    let fonts = user_fonts::generation();
    let key = (
        text.to_owned(),
        width.to_bits(),
        size.to_bits(),
        font,
        fonts,
    );
    if let Some(shown) = FITTED.with(|fitted| fitted.borrow().get(&key).cloned()) {
        return shown;
    }
    let shown = ellipsize_in(text, width.max(0.0), size, font);
    FITTED.with(|fitted| {
        let mut fitted = fitted.borrow_mut();
        if fitted.len() >= MAX_ENTRIES {
            fitted.clear();
        }
        fitted.insert(key, shown.clone());
    });
    shown
}

/// An emoji `size` large: its image when loaded, else the system glyph (Unicode) or an empty
/// box (custom), as `widgets::emoji` does.
pub fn emoji_glyph<'a, M: 'a>(
    emoji: &EmojiRef,
    size: f32,
    images: Option<EmojiImages<'_>>,
) -> Element<'a, M> {
    let widget_emoji = to_widget_emoji(emoji);
    match images {
        Some(images) => emoji::view(&widget_emoji, size, &images, false),
        None => match emoji {
            EmojiRef::Unicode(surrogates) => text(surrogates.clone())
                .size(size * 0.8)
                .line_height(Pixels(size))
                .into(),
            EmojiRef::Custom { .. } => space().width(size).height(size).into(),
        },
    }
}

/// The emoji images of the main screen.
#[must_use]
pub fn images<'a>(
    media: &'a media::State,
    endpoints: Option<&'a Endpoints>,
) -> Option<EmojiImages<'a>> {
    endpoints.map(|endpoints| EmojiImages {
        images: &media.images,
        endpoints,
        elapsed: media.elapsed,
    })
}

/// The custom status line under a name: the emoji, then the text cut to the room left
/// (`CustomStatusDisplay` `constrained`; the whole text in a tooltip when cut), at
/// [`LINE_SIZE`] in `color`.
pub fn line_view<'a, M: 'a>(
    status: &CustomStatusView,
    images: Option<EmojiImages<'_>>,
    color: impl Fn(&Theme) -> Color + Copy + 'a,
) -> Element<'a, M> {
    line_view_sized(
        status,
        images,
        LINE_SIZE,
        LINE_HEIGHT,
        FONT_SANS_MEDIUM,
        color,
    )
}

/// [`line_view`] at `size` with `line_height` in `font` (the profile popout's line, Daily use 38).
pub fn line_view_sized<'a, M: 'a>(
    status: &CustomStatusView,
    images: Option<EmojiImages<'_>>,
    size: f32,
    line_height: f32,
    font: Font,
    color: impl Fn(&Theme) -> Color + Copy + 'a,
) -> Element<'a, M> {
    let emoji_size = size * 1.125;
    let emoji_gap = size * 0.25;
    let emoji = status.emoji.as_ref().map(|emoji| {
        container(emoji_glyph::<M>(emoji, emoji_size, images)).padding(Padding {
            right: if status.text.is_some() {
                emoji_gap
            } else {
                0.0
            },
            ..Padding::ZERO
        })
    });
    let text_part = status.text.clone().map(move |label| {
        responsive(move |bounds| fitted_label(&label, bounds.width, size, line_height, font, color))
    });
    let row = row![]
        .push(emoji)
        .push(text_part.map(|part| container(part).width(Fill).height(line_height)))
        .align_y(Center)
        .height(line_height.max(emoji_size));
    container(row).width(Fill).clip(true).into()
}

/// The user area's line under the name (`UserArea.tsx:296-318`): the custom status, in
/// `.userStatus` (`--text-primary-muted` at 85 %).
pub fn user_area_line<'a, M: 'a>(
    status: &CustomStatusView,
    images: Option<EmojiImages<'_>>,
) -> Element<'a, M> {
    line_view(status, images, |theme: &Theme| {
        theme.colors().text_primary_muted.scale_alpha(LINE_ALPHA)
    })
}

/// `base` with the popout of `model` open above the user area; `wrap` makes its messages
/// `base`'s.
pub fn over<'a, M: Clone + 'a>(
    base: Element<'a, M>,
    model: &PopoutModel,
    state: &State,
    media: &'a media::State,
    endpoints: Option<&'a Endpoints>,
    wrap: impl Fn(Message) -> M + 'a,
) -> Element<'a, M> {
    let anchor = state.anchor.unwrap_or(Rectangle {
        x: 0.0,
        y: f32::MAX / 4.0,
        width: 0.0,
        height: 0.0,
    });
    let close = wrap(Message::Close);
    popout::view_at(
        base,
        view(model, media, endpoints).map(wrap),
        anchor,
        popout::Placement::TopStart,
        close,
    )
}

/// The card with the status menu and the expiry submenu beside it; the menus line up with
/// the card's bottom, where the window's edge shifts the original's too.
pub fn view<'a>(
    model: &PopoutModel,
    media: &'a media::State,
    endpoints: Option<&'a Endpoints>,
) -> Element<'a, Message> {
    let mut layers = row![card(model, media, endpoints)].align_y(Bottom);
    if model.status_menu {
        layers = layers
            .push(space().width(STATUS_MENU_GAP))
            .push(status_menu(model));
        if let Some(row) = model
            .expiry
            .and_then(|row| model.rows.get(row).map(|r| (row, r)))
        {
            layers = layers
                .push(space().width(EXPIRY_GAP))
                .push(expiry_menu(row.0, row.1));
        }
    }
    layers.into()
}

/// The profile card.
fn card<'a>(
    model: &PopoutModel,
    media: &'a media::State,
    endpoints: Option<&'a Endpoints>,
) -> Element<'a, Message> {
    let accent = model.accent;
    let banner = container(space().width(Fill).height(BANNER_HEIGHT)).style(move |_: &Theme| {
        container::Style {
            background: Some(accent.into()),
            ..container::Style::default()
        }
    });
    let source = media.avatar(&model.avatar, Animate::Playing);
    let face = container(avatar::view_on(
        source,
        AVATAR,
        Some(model.status.clone()),
        crate::theme::view_color(|colors| colors.background_primary),
    ))
    .padding(AVATAR_RING)
    .style(|theme: &Theme| container::Style {
        background: Some(theme.colors().background_primary.into()),
        border: border::rounded(AVATAR / 2.0 + AVATAR_RING),
        ..container::Style::default()
    });
    let ring = AVATAR + 2.0 * AVATAR_RING;
    let header = stack![
        column![banner, space().height(ring / 2.0)],
        container(face).padding(Padding {
            top: BANNER_HEIGHT - ring / 2.0,
            left: AVATAR_LEFT,
            ..Padding::ZERO
        }),
    ];

    let name = text(model.name.clone())
        .size(NAME_SIZE)
        .line_height(Pixels(NAME_LINE_HEIGHT))
        .font(FONT_SANS_SEMIBOLD)
        .wrapping(Wrapping::None)
        .style(|theme: &Theme| text::Style {
            color: Some(theme.colors().text_primary),
        });
    let username = text(model.username.clone())
        .size(TAG_SIZE)
        .line_height(Pixels(TAG_LINE_HEIGHT))
        .wrapping(Wrapping::None)
        .style(|theme: &Theme| text::Style {
            color: Some(theme.colors().text_primary_muted),
        });
    let custom: Element<'a, Message> = match &model.custom_status {
        Some(status) => button(line_view_sized(
            status,
            images(media, endpoints),
            CARD_STATUS_SIZE,
            CARD_STATUS_LINE_HEIGHT,
            crate::theme::fonts::FONT_SANS,
            |theme: &Theme| theme.colors().text_primary,
        ))
        .padding(0)
        .width(Fill)
        .on_press(Message::CustomStatus)
        .style(|_: &Theme, _| button::Style::default())
        .into(),
        None => button(
            row![
                svg(icons::svg(IconName::SmileyRegular))
                    .width(PLACEHOLDER_ICON)
                    .height(PLACEHOLDER_ICON)
                    .style(|theme: &Theme, _| svg::Style {
                        color: Some(theme.colors().text_tertiary),
                    }),
                text(model.set_custom_status)
                    .size(PLACEHOLDER_SIZE)
                    .line_height(Pixels(PLACEHOLDER_LINE_HEIGHT))
                    .wrapping(Wrapping::None)
                    .style(|theme: &Theme| text::Style {
                        color: Some(theme.colors().text_tertiary),
                    }),
            ]
            .spacing(PLACEHOLDER_SIZE * 0.25)
            .align_y(Center),
        )
        .padding(0)
        .on_press(Message::CustomStatus)
        .style(|_: &Theme, _| button::Style::default())
        .into(),
    };
    let content = container(column![name, username, custom].spacing(CONTENT_GAP))
        .width(Fill)
        .padding(Padding {
            top: 0.0,
            right: CONTENT_PADDING,
            bottom: 0.0,
            left: CONTENT_PADDING,
        });

    let status_button = action_row(
        status_indicator(&model.status, INDICATOR),
        model.status_label.clone(),
        true,
        Message::StatusMenu(!model.status_menu),
        Some(Message::StatusMenu(true)),
    );
    // `UsersThreeIcon weight="bold"`, with the caret of its submenu (`chevron`).
    let switch_accounts = action_row(
        icon(IconName::UsersThreeBold),
        model.switch_accounts.to_owned(),
        true,
        Message::SwitchAccounts,
        Some(Message::StatusMenu(false)),
    );
    let copy = action_row(
        icon(IconName::IdentificationBadgeBold),
        model.copy_user_id.to_owned(),
        false,
        Message::CopyUserId,
        Some(Message::StatusMenu(false)),
    );
    let build_info = model.copy_build_info.then(|| {
        column![
            divider(),
            action_row(
                icon(IconName::Info),
                COPY_BUILD_INFO.to_owned(),
                false,
                Message::CopyBuildInfo,
                Some(Message::StatusMenu(false)),
            ),
        ]
    });
    let voice_diagnostics = model.copy_voice_diagnostics.map(|hint| {
        column![
            divider(),
            action_row_with_hint(
                icon(IconName::TrendUp),
                COPY_VOICE_DIAGNOSTICS.to_owned(),
                hint,
                Message::CopyVoiceDiagnostics,
                Some(Message::StatusMenu(false)),
            ),
        ]
    });
    let group = container(
        column![status_button, divider(), switch_accounts, divider(), copy]
            .push(build_info)
            .push(voice_diagnostics),
    )
    .width(Fill)
    .clip(true)
    .style(|theme: &Theme| container::Style {
        background: Some(theme.colors().background_secondary_alt.into()),
        border: border::rounded(GROUP_RADIUS),
        ..container::Style::default()
    });
    let edit = button(
        container(
            row![
                svg(icons::svg(IconName::PencilBold))
                    .width(ACTION_ICON)
                    .height(ACTION_ICON)
                    .style(|theme: &Theme, _| svg::Style {
                        color: Some(theme.colors().text_on_brand_primary),
                    }),
                text(model.edit_profile)
                    .size(TAG_SIZE)
                    .line_height(Pixels(TAG_LINE_HEIGHT))
                    .font(FONT_SANS_MEDIUM),
            ]
            .spacing(8.0)
            .align_y(Center),
        )
        .center_x(Fill),
    )
    .width(Fill)
    .height(crate::widgets::button::HEIGHT)
    .padding(Padding {
        top: 9.0,
        bottom: 9.0,
        ..Padding::ZERO
    })
    .on_press(Message::EditProfile)
    .style(crate::theme::palette::button::primary);
    let footer = container(
        column![]
            .push(model.game_notice.map(notice_view))
            .push(group)
            .push(edit)
            .spacing(FOOTER_GAP),
    )
    .width(Fill)
    .padding(FOOTER_PADDING);

    let body = column![header, content, footer].spacing(FOOTER_GAP);
    let card = container(body)
        .width(WIDTH)
        .padding(BORDER)
        .clip(true)
        .style(move |theme: &Theme| container::Style {
            background: Some(theme.colors().background_primary.into()),
            border: border::rounded(RADIUS).width(BORDER).color(accent),
            ..container::Style::default()
        });
    // The pointer over the card's other parts leaves the menus as they are.
    mouse_area(card).into()
}

fn icon<'a>(name: IconName) -> Element<'a, Message> {
    svg(icons::svg(name))
        .width(ACTION_ICON)
        .height(ACTION_ICON)
        .style(|theme: &Theme, _| svg::Style {
            color: Some(theme.colors().text_secondary),
        })
        .into()
}

/// The game activity notice: its line over "Set up" and "No thanks", in an action group's
/// box.
fn notice_view<'a>(notice: GameNotice) -> Element<'a, Message> {
    let title = row![
        svg(icons::svg(IconName::GameController))
            .width(ACTION_ICON)
            .height(ACTION_ICON)
            .style(|theme: &Theme, _| svg::Style {
                color: Some(theme.colors().text_secondary),
            }),
        text(notice.title)
            .size(ACTION_LABEL_SIZE)
            .line_height(Pixels(ACTION_LABEL_LINE_HEIGHT))
            .font(FONT_SANS_MEDIUM)
            .width(Fill)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_primary),
            }),
    ]
    .spacing(ACTION_GAP)
    .align_y(Center);
    let buttons = row![
        crate::widgets::button::primary(notice.set_up)
            .width(Fill)
            .on_press(Message::GameNoticeSetUp),
        crate::widgets::button::secondary(notice.no_thanks)
            .width(Fill)
            .on_press(Message::GameNoticeDismiss),
    ]
    .spacing(ACTION_GAP);
    container(column![title, buttons].spacing(ACTION_GAP))
        .width(Fill)
        .padding(ACTION_PADDING)
        .style(|theme: &Theme| container::Style {
            background: Some(theme.colors().background_secondary_alt.into()),
            border: border::rounded(GROUP_RADIUS),
            ..container::Style::default()
        })
        .into()
}

/// `.actionDivider`.
fn divider<'a>() -> Element<'a, Message> {
    container(
        container(space().width(Fill).height(1.0)).style(|theme: &Theme| container::Style {
            background: Some(
                theme
                    .colors()
                    .background_header_secondary
                    .scale_alpha(DIVIDER_OPACITY)
                    .into(),
            ),
            ..container::Style::default()
        }),
    )
    .padding(Padding {
        left: DIVIDER_INSET,
        right: DIVIDER_INSET,
        ..Padding::ZERO
    })
    .into()
}

/// An `ActionButton`: the icon in its 1.375 rem box, the label, the caret when `chevron`.
fn action_row<'a>(
    leading: Element<'a, Message>,
    label: String,
    chevron: bool,
    on_press: Message,
    on_enter: Option<Message>,
) -> Element<'a, Message> {
    action_button(leading, label, None, chevron, on_press, on_enter)
}

/// An `ActionButton` with its `hint` under the label (`.actionHint`, `--text-tertiary`).
fn action_row_with_hint<'a>(
    leading: Element<'a, Message>,
    label: String,
    hint: Option<&'static str>,
    on_press: Message,
    on_enter: Option<Message>,
) -> Element<'a, Message> {
    action_button(leading, label, hint, false, on_press, on_enter)
}

fn action_button<'a>(
    leading: Element<'a, Message>,
    label: String,
    hint: Option<&'static str>,
    chevron: bool,
    on_press: Message,
    on_enter: Option<Message>,
) -> Element<'a, Message> {
    let label = text(label)
        .size(ACTION_LABEL_SIZE)
        .line_height(Pixels(ACTION_LABEL_LINE_HEIGHT))
        .font(FONT_SANS_MEDIUM)
        .wrapping(Wrapping::None)
        .width(Fill)
        .style(|theme: &Theme| text::Style {
            color: Some(theme.colors().text_primary),
        });
    let label: Element<'a, Message> = match hint {
        Some(hint) => column![
            label,
            text(hint)
                .size(ACTION_HINT_SIZE)
                .line_height(Pixels(ACTION_HINT_LINE_HEIGHT))
                .wrapping(Wrapping::None)
                .style(|theme: &Theme| text::Style {
                    color: Some(theme.colors().text_tertiary),
                }),
        ]
        .spacing(ACTION_HINT_GAP)
        .width(Fill)
        .into(),
        None => label.into(),
    };
    let caret = chevron.then(|| {
        svg(icons::svg(IconName::CaretRight))
            .width(CARET)
            .height(CARET)
            .style(|theme: &Theme, _| svg::Style {
                color: Some(theme.colors().text_tertiary),
            })
    });
    let content = row![container(leading).center(ACTION_ICON_BOX), label,]
        .push(caret)
        .spacing(ACTION_GAP)
        .align_y(Center);
    let row = button(content)
        .width(Fill)
        .padding(ACTION_PADDING)
        .on_press(on_press)
        .style(|theme: &Theme, status| button::Style {
            background: matches!(status, button::Status::Hovered | button::Status::Pressed)
                .then(|| theme.colors().background_modifier_hover.into()),
            text_color: theme.colors().text_primary,
            ..button::Style::default()
        });
    match on_enter {
        Some(message) => mouse_area(row).on_enter(message).into(),
        None => row.into(),
    }
}

/// `ContextMenu.module.css` `.submenuPopover`: the card of the status and expiry menus.
fn menu_card<'a>(rows: Column<'a, Message, Theme>, width: f32) -> Element<'a, Message> {
    container(rows.spacing(2.0))
        .width(width)
        .padding(MENU_PADDING)
        .style(|theme: &Theme| {
            let colors = theme.colors();
            container::Style {
                background: Some(colors.background_primary.into()),
                border: border::rounded(MENU_RADIUS)
                    .width(1.0)
                    .color(colors.background_modifier_accent),
                ..container::Style::default()
            }
        })
        .into()
}

fn menu_item_style(theme: &Theme, status: button::Status, highlighted: bool) -> button::Style {
    let colors = theme.colors();
    let hovered =
        highlighted || matches!(status, button::Status::Hovered | button::Status::Pressed);
    button::Style {
        background: hovered.then(|| colors.background_modifier_hover.into()),
        text_color: colors.text_primary,
        border: border::rounded(ITEM_RADIUS),
        ..button::Style::default()
    }
}

/// The status menu (`StatusMenu`).
fn status_menu<'a>(model: &PopoutModel) -> Element<'a, Message> {
    let rows = model
        .rows
        .iter()
        .enumerate()
        .fold(Column::<Message, Theme>::new(), |rows, (index, status)| {
            rows.push(status_item(index, status, model.expiry == Some(index)))
        });
    mouse_area(menu_card(rows, STATUS_MENU_WIDTH)).into()
}

/// A row of the status menu: indicator, label over its description, caret.
fn status_item<'a>(index: usize, row: &StatusRow, open: bool) -> Element<'a, Message> {
    let label = text(row.label.clone())
        .size(ITEM_LABEL_SIZE)
        .line_height(Pixels(ITEM_LABEL_LINE_HEIGHT))
        .font(FONT_SANS_MEDIUM);
    let description = row.description.map(|description| {
        text(description)
            .size(HINT_SIZE)
            .line_height(Pixels(HINT_LINE_HEIGHT))
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_tertiary),
            })
    });
    let indicator = container(status_indicator(&row.status, INDICATOR))
        .center_x(STATUS_ICON_BOX)
        .height(STATUS_ICON_BOX)
        .center_y(STATUS_ICON_BOX)
        .padding(Padding {
            top: 1.0,
            ..Padding::ZERO
        });
    let caret = (!row.expiry.is_empty()).then(|| {
        container(
            svg(icons::svg(IconName::CaretRight))
                .width(CARET)
                .height(CARET)
                .style(|theme: &Theme, _| svg::Style {
                    color: Some(theme.colors().text_secondary),
                }),
        )
        .padding(Padding {
            top: 2.0,
            ..Padding::ZERO
        })
    });
    let content = row![indicator, column![label].push(description).width(Fill),]
        .push(caret)
        .spacing(ITEM_GAP);
    let item = button(content)
        .width(Fill)
        .padding(ITEM_PADDING)
        .on_press(Message::SetStatus(index))
        .style(move |theme: &Theme, status| menu_item_style(theme, status, open));
    let item = container(item).height(Length::Shrink).width(Fill);
    mouse_area(item)
        .on_enter(Message::Expiry(Some(index)))
        .on_exit(Message::ExpiryLeft(index))
        .into()
}

/// The expiry submenu of status row `index`.
fn expiry_menu<'a>(index: usize, row: &StatusRow) -> Element<'a, Message> {
    let rows = row.expiry.iter().enumerate().fold(
        Column::<Message, Theme>::new(),
        |rows, (option, expiry)| {
            rows.push(
                button(
                    text(expiry.label.clone())
                        .size(ITEM_LABEL_SIZE)
                        .line_height(Pixels(ITEM_LABEL_LINE_HEIGHT))
                        .font(FONT_SANS_MEDIUM)
                        .wrapping(Wrapping::None),
                )
                .width(Fill)
                .height(ITEM_HEIGHT)
                .padding(ITEM_PADDING)
                .on_press(Message::SetStatusFor { row: index, option })
                .style(|theme: &Theme, status| menu_item_style(theme, status, false)),
            )
        },
    );
    mouse_area(menu_card(rows, EXPIRY_WIDTH)).into()
}

/// `StatusIndicator`: a `size` mark in the status colour: online a disc, idle a crescent,
/// do not disturb a disc with a bar, invisible and offline a ring. The cut-outs are in
/// `--background-primary`, the popout's surface.
pub fn status_indicator<'a, M: 'a>(status: &UserStatus, size: f32) -> Element<'a, M> {
    let cut = crate::theme::view_color(|colors| colors.background_primary);
    avatar::status_mark(status, size, cut)
}

// --- Game activity (Game activity plan, Task 12; spec §9.1, §9.3) ---------------------------

/// The word before a game's name: "Playing Example Quest", the profile card's title.
pub const PLAYING: &str = "Playing";
/// The activity menu's entries (spec §9.3).
pub const STOP_SHOWING_GAMES: &str = "Stop showing games";
pub const GAME_ACTIVITY_SETTINGS: &str = "Game activity settings";
/// The controller icon's edge at the end of a row (the custom status keeps the line).
pub const GAME_ICON: f32 = 16.0;
/// The activity menu's width.
const ACTIVITY_MENU_WIDTH: f32 = 220.0;

/// "Playing <name>".
#[must_use]
pub fn playing(name: &str) -> String {
    format!("{PLAYING} {name}")
}

/// What `user_id` is shown playing, as others see it: another user's from the presences
/// the gateway reported (`presence::activity_of`, none while they show as offline); the
/// user's own only while it is broadcast (`rules::broadcast`), so that the own rows and
/// profile show what the others see. Never read from a custom status.
#[must_use]
pub fn activity(app: &App, user_id: Snowflake) -> Option<ActivityView> {
    if app.session.user().is_some_and(|me| me.id == user_id) {
        return match rules::broadcast(app, app.notif_settings.now()) {
            // The own icon comes from the own lookup (game icons client plan Task 3): the
            // instance's answer for the app id this broadcast carries.
            Broadcast::Show(activity) => Some(ActivityView {
                icon: activity
                    .steam_app_id
                    .and_then(|app_id| own_icon(app, app_id)),
                name: activity.name,
                started_at: activity.started_at,
            }),
            Broadcast::Not(_) => None,
        };
    }
    flaxative_core::presence::activity_of(app, user_id)
}

/// What a one-line row (member list, 1:1 DM, friends) shows under the name when the user
/// has a custom status or a game (spec §9.1, Q2): the custom status keeps the line and a
/// controller icon at the row's end names the game; without one, the game takes the line.
/// Its `Debug` names no game.
#[derive(Clone, PartialEq)]
pub enum RowLine {
    /// The custom status, drawn as today; `game` adds the controller icon at the row's
    /// trailing edge with the tooltip "Playing <game>".
    Custom {
        status: CustomStatusView,
        game: Option<String>,
    },
    /// No custom status: the controller icon and "Playing <game>" on the line.
    Playing(String),
}

impl std::fmt::Debug for RowLine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Custom { status, game } => f
                .debug_struct("Custom")
                .field("status", status)
                .field("game", &game.is_some())
                .finish(),
            Self::Playing(_) => f.write_str("Playing"),
        }
    }
}

impl RowLine {
    /// The line from what the user has: `None` without either (today's row).
    #[must_use]
    pub fn of(custom: Option<CustomStatusView>, game: Option<ActivityView>) -> Option<Self> {
        match (custom, game) {
            (Some(status), game) => Some(Self::Custom {
                status,
                game: game.map(|game| game.name),
            }),
            (None, Some(game)) => Some(Self::Playing(game.name)),
            (None, None) => None,
        }
    }

    /// The text of a game line ("Playing <game>"); `None` for a custom status, which is
    /// drawn by [`line_view`].
    #[must_use]
    pub fn text(&self) -> Option<String> {
        match self {
            Self::Playing(name) => Some(playing(name)),
            Self::Custom { .. } => None,
        }
    }

    /// The tooltip of the controller icon at the row's end; `None` when there is no icon.
    #[must_use]
    pub fn tooltip(&self) -> Option<String> {
        match self {
            Self::Custom {
                game: Some(name), ..
            } => Some(playing(name)),
            _ => None,
        }
    }
}

/// The member list row's line of `user_id`.
#[must_use]
pub fn row_line(app: &App, user_id: Snowflake) -> Option<RowLine> {
    RowLine::of(line(app, user_id), activity(app, user_id))
}

/// The DM row's line of `channel_id`: a 1:1 DM's other user's; a group DM shows none, as
/// today.
#[must_use]
pub fn dm_line(app: &App, channel_id: Snowflake) -> Option<RowLine> {
    let channel = app.channels.by_id.get(&channel_id)?;
    if channel.r#type != fluxer_proto::ChannelType::Dm {
        return None;
    }
    row_line(app, channel.recipients.first()?.id)
}

/// The friends row's line: a friend's (the pending requests keep their text). `None` keeps
/// the row's own text (the status label).
#[must_use]
pub fn friend_line(app: &App, row: &FriendRowModel) -> Option<RowLine> {
    let friend = flaxative_core::social::relationship(app, row.user)
        .is_some_and(|relationship| relationship.r#type == RelationshipType::Friend);
    if !friend {
        return None;
    }
    let custom = match &row.subtext {
        FriendSubtext::CustomStatus(status) => Some(status.clone()),
        FriendSubtext::Text(_) => None,
    };
    RowLine::of(custom, activity(app, row.user))
}

/// The game line under a name: the controller icon, then "Playing <game>" cut to the room
/// left, at [`LINE_SIZE`] in `color` (the custom status line's place and size).
pub fn playing_line_view<'a, M: 'a>(
    label: String,
    size: f32,
    line_height: f32,
    color: impl Fn(&Theme) -> Color + Copy + 'a,
) -> Element<'a, M> {
    game_line_view(
        move |room| ellipsize(&label, room, size),
        size,
        line_height,
        color,
    )
}

/// The controller icon, then the text `fit` makes for the room left.
fn game_line_view<'a, M: 'a>(
    fit: impl Fn(f32) -> String + 'a,
    size: f32,
    line_height: f32,
    color: impl Fn(&Theme) -> Color + Copy + 'a,
) -> Element<'a, M> {
    let glyph = size * 1.125;
    let icon = svg(icons::svg(IconName::GameController))
        .width(glyph)
        .height(glyph)
        .style(move |theme: &Theme, _| svg::Style {
            color: Some(color(theme)),
        });
    let label = responsive(move |bounds| {
        text(fit(bounds.width))
            .size(size)
            .line_height(Pixels(line_height))
            .font(FONT_SANS_MEDIUM)
            .wrapping(Wrapping::None)
            .style(move |theme: &Theme| text::Style {
                color: Some(color(theme)),
            })
            .into()
    });
    let row = row![
        container(icon).padding(Padding {
            right: size * 0.25,
            ..Padding::ZERO
        }),
        container(label).width(Fill).height(line_height)
    ]
    .align_y(Center)
    .height(line_height.max(glyph));
    container(row).width(Fill).clip(true).into()
}

/// A row's line in `color`: the custom status ([`line_view`]) or the game line.
pub fn row_line_view<'a, M: 'a>(
    line: &RowLine,
    images: Option<EmojiImages<'_>>,
    color: impl Fn(&Theme) -> Color + Copy + 'a,
) -> Element<'a, M> {
    match line {
        RowLine::Custom { status, .. } => line_view(status, images, color),
        RowLine::Playing(name) => playing_line_view(playing(name), LINE_SIZE, LINE_HEIGHT, color),
    }
}

/// The controller icon at a row's trailing edge when the custom status keeps the line, with
/// "Playing <game>" as its tooltip; `None` otherwise.
pub fn row_game_icon<'a, M: 'a>(
    line: Option<&RowLine>,
    color: impl Fn(&Theme) -> Color + 'a,
) -> Option<Element<'a, M>> {
    let tooltip = line?.tooltip()?;
    let icon = svg(icons::svg(IconName::GameController))
        .width(GAME_ICON)
        .height(GAME_ICON)
        .style(move |theme: &Theme, _| svg::Style {
            color: Some(color(theme)),
        });
    Some(tooltip_for(icon, &tooltip, Position::Top).into())
}

/// An entry of the own activity line's menu (spec §9.3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActivityItem {
    /// "Don't show <game>": hides the game.
    DontShow,
    /// "Stop showing games": turns "Show what I'm playing to others" off.
    StopShowing,
    /// "Stream <game>": quick share (shown only when quick share offers it).
    Stream,
    /// "Game activity settings".
    Settings,
}

/// The own activity line's menu, with each entry's label: "Don't show <game>" unless it is
/// hidden already, "Stop showing games" while sharing is on, "Stream <game>" while quick
/// share offers it (`rules::quick_share`: in voice, Game activity spec §9.3), "Game activity
/// settings". Empty without a game.
#[must_use]
pub fn activity_menu(app: &App) -> Vec<(ActivityItem, String)> {
    let Some(running) = rules::current(app) else {
        return Vec::new();
    };
    let Some(settings) = app
        .machine
        .settings
        .as_ref()
        .map(|settings| &settings.games)
    else {
        return Vec::new();
    };
    let name = flaxative_core::presence::own_activity(app, app.notif_settings.now())
        .map_or_else(|| running.game.name.clone(), |own| own.name);
    let mut items = Vec::new();
    if !settings.hidden.contains(&running.game.key) {
        items.push((ActivityItem::DontShow, format!("Don't show {name}")));
    }
    if settings.share {
        items.push((ActivityItem::StopShowing, STOP_SHOWING_GAMES.to_owned()));
    }
    if let Some(share) = rules::quick_share(app) {
        items.push((
            ActivityItem::Stream,
            super::screenshare::stream_game_label(&share.name),
        ));
    }
    items.push((ActivityItem::Settings, GAME_ACTIVITY_SETTINGS.to_owned()));
    items
}

/// What an entry of the activity menu asks of the store.
fn activity_action(app: &App, item: ActivityItem) -> Option<UserAction> {
    match item {
        ActivityItem::DontShow => rules::current(app)
            .map(|running| UserAction::Games(GamesAction::Hide(running.game.key.clone()))),
        ActivityItem::StopShowing => Some(UserAction::Games(GamesAction::Set(
            GamesSettingChange::Share(false),
        ))),
        ActivityItem::Stream => Some(UserAction::QuickShareGame),
        ActivityItem::Settings => Some(UserAction::OpenSettings(Some(SettingsTab::PrivacySafety))),
    }
}

/// `base` with the activity menu open above the own line, while `state` says so and there
/// is a game.
pub fn activity_menu_over<'a, M: Clone + 'a>(
    base: Element<'a, M>,
    app: &App,
    state: &State,
    wrap: impl Fn(Message) -> M + 'a,
) -> Element<'a, M> {
    // Closed, a stack all the same (#552).
    let Some(anchor) = state.activity_menu else {
        return crate::widgets::covered::alone(base);
    };
    let items = activity_menu(app);
    if items.is_empty() {
        return crate::widgets::covered::alone(base);
    }
    let rows = items
        .into_iter()
        .fold(Column::<Message, Theme>::new(), |rows, (item, label)| {
            rows.push(
                button(
                    text(label)
                        .size(ITEM_LABEL_SIZE)
                        .line_height(Pixels(ITEM_LABEL_LINE_HEIGHT))
                        .font(FONT_SANS_MEDIUM)
                        .wrapping(Wrapping::None),
                )
                .width(Fill)
                .height(ITEM_HEIGHT)
                .padding(ITEM_PADDING)
                .on_press(Message::Activity(item))
                .style(|theme: &Theme, status| menu_item_style(theme, status, false)),
            )
        });
    let close = wrap(Message::CloseActivityMenu);
    popout::view_at(
        base,
        menu_card(rows, ACTIVITY_MENU_WIDTH).map(wrap),
        anchor,
        popout::Placement::TopStart,
        close,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ellipsis_alone_when_nothing_fits() {
        assert_eq!(ellipsize("abc", 0.0, LINE_SIZE), "…");
        assert_eq!(ellipsize("", 0.0, LINE_SIZE), "");
    }

    #[test]
    fn line_emoji_sizes_follow_the_text() {
        assert!((LINE_EMOJI - 12.375).abs() < f32::EPSILON);
    }
}
