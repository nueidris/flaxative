//! What the Themes, Appearance, Language and Accessibility pages show, and what the views
//! those pages change read: the message list's display, the theme drawn, the time
//! settings, the animation table (Settings spec §6.3, §7, §10).
//!
//! Everything reads the account's settings as shown (`app.user_settings.queue`: the
//! server's copy with the writes on their way) and this machine's tables. What the system
//! says (its colour scheme, its reduced-motion setting) is an argument: the UI learns it.
//!
//! What the window draws (the theme, the zoom, the message list's display) and what the
//! Themes and Appearance pages show of it are the appearance account's instead
//! ([`appearance`]; multi-instance plan, decision 11): under a client that is the first
//! account in rail order, whichever account is shown.

use fluxer_proto::prefs::AccessibilityValues;
use fluxer_proto::{Theme, TimeFormat, TimestampFormat, UserSettings};
use time::macros::datetime;
use time::{OffsetDateTime, UtcOffset};

use crate::App;
use crate::settings::accessibility::{self, Motion, MotionInputs, StickerAnimation};
use crate::settings::appearance::{self, SystemScheme};
use crate::settings::local::{AccessibilityLocal, AppFontKind, AppearanceLocal};
use crate::time::TimeSettings;
use crate::time::format;
// Settings plan Task 17.
use crate::settings::{data_requests, privacy};
use fluxer_proto::{FriendSourceFlags, GroupDmAddFlags, IncomingCallFlags, Snowflake, Timestamp};

fn account(app: &App) -> Option<&UserSettings> {
    app.user_settings.queue.settings()
}

fn appearance_local(app: &App) -> AppearanceLocal {
    app.machine
        .settings
        .as_ref()
        .map(|settings| *settings.appearance)
        .unwrap_or_default()
}

/// The typeface preference belongs to the device, not the appearance account.
#[must_use]
pub fn app_font(app: &App) -> AppFontKind {
    appearance_local(app).app_font
}

/// What the window draws (multi-instance plan, decision 11): the appearance account's
/// values as the client resolved them ([`Machine::appearance`](crate::Machine::appearance)),
/// or, while nothing resolved them (a store on its own, the first account being added), the
/// store's own ([`own_appearance`]). With one account the two are the same.
#[must_use]
pub fn appearance(app: &App) -> appearance::Resolved {
    if app.machine.appearance.account.is_some() {
        app.machine.appearance.values
    } else {
        own_appearance(app)
    }
}

/// What the store's own settings and this machine's `[appearance]` table resolve to.
#[must_use]
pub fn own_appearance(app: &App) -> appearance::Resolved {
    appearance::resolved(&app.user_settings.queue, &appearance_local(app))
}

/// The owned accessibility members, clamped, as the original reads them; the defaults
/// while the account's synced preferences are missing or unreadable.
#[must_use]
pub fn accessibility(app: &App) -> AccessibilityValues {
    accessibility::values(
        app.user_settings
            .queue
            .prefs()
            .map(|prefs| &prefs.accessibility),
    )
}

/// The account's `time_format` and `timestamp_format`, for [`format`].
#[must_use]
pub fn time_settings(app: &App) -> TimeSettings {
    TimeSettings::of(account(app))
}

/// The theme chosen: the appearance account's while syncing, else this machine's.
#[must_use]
pub fn theme_choice(app: &App) -> Theme {
    appearance(app).theme
}

/// The theme drawn, never [`Theme::System`].
#[must_use]
pub fn effective_theme(app: &App, system: SystemScheme) -> Theme {
    appearance::effective(theme_choice(app), system)
}

/// What the message list's layout reads (spec §7.1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MessageDisplay {
    /// Dense (`message_display_compact`) rather than Comfy.
    pub compact: bool,
    /// The space between message groups of the mode shown, in px.
    pub group_spacing: f32,
    /// The chat font size, in px, clamped to 8–48 (not snapped: the chat draws what the
    /// account holds, as the original).
    pub font_size: f32,
    /// Message rows draw avatars.
    pub show_avatars: bool,
}

/// The message list's display settings: the appearance account's ([`appearance`]).
#[must_use]
pub fn message_display(app: &App) -> MessageDisplay {
    let values = appearance(app);
    let compact = values.compact;
    let spacing = if compact {
        values.compact_message_group_spacing
    } else {
        values.message_group_spacing
    };
    // Clamped to 0–64 and 8–48: nothing is lost in `f32` that a layout could show.
    #[expect(clippy::cast_possible_truncation, reason = "clamped to small values")]
    let (group_spacing, font_size) = (spacing as f32, values.font_size as f32);
    MessageDisplay {
        compact,
        group_spacing,
        font_size,
        show_avatars: !compact || values.show_user_avatars_in_compact_mode,
    }
}

/// The Themes and Appearance pages' values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AppearancePage {
    /// The swatch shown as chosen.
    pub theme: Theme,
    /// "Sync theme across devices".
    pub theme_sync: bool,
    /// "App zoom level", in percent.
    pub zoom: u16,
    /// "Chat font size"'s stop.
    pub font_size: u8,
    /// "Space between message groups"'s stop, for the mode shown.
    pub group_spacing: u8,
    /// The mode's default stop: the slider's reset and its middle label.
    pub group_spacing_default: u8,
    /// Dense rather than Comfy.
    pub compact: bool,
    /// "Hide user avatars": `Some` in Dense only, where the switch is shown.
    pub hide_avatars: Option<bool>,
    /// "Show unread indicator on muted channels".
    pub show_faded_unread_on_muted_channels: bool,
}

/// The Themes and Appearance pages: what the window draws is the appearance account's
/// ([`appearance`]), which the pages' picks write; "Show unread indicator on muted channels"
/// is the account shown's.
#[must_use]
pub fn appearance_page(app: &App) -> AppearancePage {
    let local = appearance_local(app);
    let drawn = appearance(app);
    let compact = drawn.compact;
    let spacing = if compact {
        drawn.compact_message_group_spacing
    } else {
        drawn.message_group_spacing
    };
    AppearancePage {
        theme: drawn.theme,
        theme_sync: local.theme_sync,
        zoom: local.zoom,
        font_size: appearance::font_size_stop(drawn.font_size),
        group_spacing: appearance::group_spacing_stop(spacing),
        group_spacing_default: appearance::group_spacing_stop(appearance::default_group_spacing(
            compact,
        )),
        compact,
        hide_avatars: compact.then_some(!drawn.show_user_avatars_in_compact_mode),
        show_faded_unread_on_muted_channels: accessibility(app).show_faded_unread_on_muted_channels,
    }
}

/// A radio of the Language page's time and date sections.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FormatChoice<T> {
    pub value: T,
    /// The original's name of the choice.
    pub label: &'static str,
    /// The sample line under it.
    pub sample: String,
}

/// `FORMAT_SAMPLE_DATE` (`LanguageTab.tsx:187`): 24 November 2026, 14:30, shown as it is
/// (the original builds it in local time).
const FORMAT_SAMPLE: OffsetDateTime = datetime!(2026-11-24 14:30:00 UTC);

/// "Regional format: {format}" (`LanguageTab.tsx:58`): the sample line of Auto.
fn regional(format: &str) -> String {
    format!("Regional format: {format}")
}

/// The time format radios with their samples (`LanguageTab.tsx:485-506`): Auto's follows the
/// date format chosen (ISO 8601 makes it twenty-four-hour).
#[must_use]
pub fn time_format_choices(app: &App) -> Vec<FormatChoice<TimeFormat>> {
    let current = time_settings(app);
    let sample = |time_format| {
        format::time(
            FORMAT_SAMPLE,
            UtcOffset::UTC,
            TimeSettings {
                time_format,
                ..current
            },
        )
    };
    vec![
        FormatChoice {
            value: TimeFormat::Auto,
            label: "Auto",
            sample: regional(&sample(TimeFormat::Auto)),
        },
        FormatChoice {
            value: TimeFormat::TwelveHour,
            label: "12-hour",
            sample: sample(TimeFormat::TwelveHour),
        },
        FormatChoice {
            value: TimeFormat::TwentyFourHour,
            label: "24-hour",
            sample: sample(TimeFormat::TwentyFourHour),
        },
    ]
}

/// The date format radios with their samples (`LanguageTab.tsx:507-536`): each choice's
/// date and time, with the time format chosen.
#[must_use]
pub fn date_format_choices(app: &App) -> Vec<FormatChoice<TimestampFormat>> {
    let current = time_settings(app);
    let sample = |timestamp_format| {
        format::date_time(
            FORMAT_SAMPLE,
            UtcOffset::UTC,
            TimeSettings {
                timestamp_format,
                ..current
            },
        )
    };
    vec![
        FormatChoice {
            value: TimestampFormat::Auto,
            label: "Auto",
            sample: regional(&sample(TimestampFormat::Auto)),
        },
        FormatChoice {
            value: TimestampFormat::Iso8601,
            label: "ISO 8601",
            sample: sample(TimestampFormat::Iso8601),
        },
        FormatChoice {
            value: TimestampFormat::DayMonthYear,
            label: "Day first",
            sample: sample(TimestampFormat::DayMonthYear),
        },
        FormatChoice {
            value: TimestampFormat::MonthDayYear,
            label: "Month first",
            sample: sample(TimestampFormat::MonthDayYear),
        },
    ]
}

/// Reduced motion as the Accessibility page shows it; `system` is the platform's setting,
/// `None` when it does not answer.
#[must_use]
pub fn reduced_motion(app: &App, system: Option<bool>) -> accessibility::ReducedMotion {
    accessibility::reduced_motion(&accessibility_local(app), system)
}

/// Effective wheel animation for every native scrollable, including virtual chat.
#[must_use]
pub fn smooth_scrolling(app: &App, system: Option<bool>) -> bool {
    accessibility::smooth_scrolling(&accessibility_local(app), system)
}

/// What every animated emoji, GIF and sticker follows (spec §10.2): the account's three
/// switches under the reduced-motion table.
#[must_use]
pub fn motion(app: &App, system: Option<bool>) -> Motion {
    accessibility::motion(motion_inputs(app, system))
}

/// The animation table's inputs, for the switches' writes
/// ([`accessibility::animate_emoji_request`] and the two after it).
#[must_use]
pub fn motion_inputs(app: &App, system: Option<bool>) -> MotionInputs {
    motion_inputs_of(account(app), accessibility_local(app), system)
}

/// [`motion_inputs`] from the account's settings as shown and the `[accessibility]` table.
fn motion_inputs_of(
    account: Option<&UserSettings>,
    local: AccessibilityLocal,
    system: Option<bool>,
) -> MotionInputs {
    MotionInputs {
        reduced_motion: accessibility::reduced_motion(&local, system).active,
        animate_emoji: account.is_none_or(UserSettings::animate_emoji),
        gif_auto_play: account.is_none_or(UserSettings::gif_auto_play),
        animate_stickers: account.map_or(StickerAnimation::Always, |settings| {
            StickerAnimation::from_wire(settings.animate_stickers())
        }),
        keep_emoji: local.keep_animated_emoji,
        keep_gif: local.keep_gif_auto_play,
        keep_stickers: local.keep_sticker_animation,
    }
}

/// Whether the GIFVs in view play by themselves, by the rule of [`motion`] and "Stay fully
/// interactive when unfocused" (#1228), from the store's parts: the store's video players
/// follow it while it reduces (`app.machine.ui.system_reduced_motion` is the system's answer).
pub(crate) fn gifv_policy(
    queue: &crate::settings::SettingsQueue,
    local: Option<&crate::machine::settings::MachineSettings>,
    system: Option<bool>,
) -> crate::chat::video::GifvPolicy {
    let local = local
        .map(|settings| *settings.accessibility)
        .unwrap_or_default();
    crate::chat::video::GifvPolicy {
        auto_play: accessibility::motion(motion_inputs_of(queue.settings(), local, system))
            .gif_auto_play,
        unfocused: accessibility::values(queue.prefs().map(|prefs| &prefs.accessibility))
            .stay_interactive_when_unfocused,
    }
}

/// The `[accessibility]` table, for the page's switches.
#[must_use]
pub fn accessibility_local(app: &App) -> AccessibilityLocal {
    app.machine
        .settings
        .as_ref()
        .map(|settings| *settings.accessibility)
        .unwrap_or_default()
}

// Settings → Privacy (Settings plan Task 17; spec §9).

/// The "Friend requests" switches.
#[must_use]
pub fn friend_requests(app: &App) -> privacy::FriendRequests {
    privacy::friend_requests(account(app).map_or_else(
        || FriendSourceFlags::server_default(privacy::ADULT_UNKNOWN),
        |settings| settings.friend_source_flags(privacy::ADULT_UNKNOWN),
    ))
}

/// The "Incoming calls" section.
#[must_use]
pub fn incoming_calls(app: &App) -> privacy::CallsRow {
    privacy::calls(account(app).map_or(
        IncomingCallFlags::SERVER_DEFAULT,
        UserSettings::incoming_call_flags,
    ))
}

/// The "Group chats" section.
#[must_use]
pub fn group_invites(app: &App) -> privacy::GroupsRow {
    privacy::groups(account(app).map_or(
        GroupDmAddFlags::SERVER_DEFAULT,
        UserSettings::group_dm_add_permission_flags,
    ))
}

/// The "Direct messages" switches and their open question.
#[must_use]
pub fn direct_messages(app: &App) -> privacy::DirectMessagesRow<'_> {
    privacy::direct_messages(&app.user_settings.privacy, account(app))
}

/// The voice-activity switch at `now`.
#[must_use]
pub fn voice_activity(app: &App, now: Timestamp) -> privacy::VoiceActivityRow {
    privacy::voice_activity(
        &app.user_settings.privacy,
        account(app),
        app.session.user(),
        now,
    )
}

/// The export's status line and buttons at `now`.
#[must_use]
pub fn data_export(app: &App, now: Timestamp) -> data_requests::ExportRow {
    app.user_settings.data_requests.export_row(now)
}

/// The open data-request wizard.
#[must_use]
pub fn data_request_wizard(app: &App) -> Option<&data_requests::Wizard> {
    app.user_settings.data_requests.wizard.as_ref()
}

/// The communities of the wizard's communities step, by name (`DataRequestModal.tsx`,
/// `guildList`).
#[must_use]
pub fn data_request_guilds(app: &App) -> Vec<(Snowflake, &str)> {
    let mut guilds: Vec<(Snowflake, &str)> = app
        .guilds
        .by_id
        .values()
        .map(|record| (record.guild.id, record.guild.name.as_str()))
        .collect();
    guilds.sort_by(|a, b| a.1.cmp(b.1).then(a.0.cmp(&b.0)));
    guilds
}

// The Account page, the Security section and Devices (Settings plan Task 13, spec §8).

/// The recovery kit row's button without a kit (`RecoveryKitSettings.tsx:105`), also the
/// alert's (`:128`).
pub const CREATE_RECOVERY_KIT: &str = "Create recovery kit";

/// What the Account page shows of the sign-in rows (`AccountTab.tsx`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountPage {
    /// People sign in with a username here: no email row, the password changes by one
    /// request, the recovery kit exists.
    pub username_sign_in: bool,
    /// The address, for the masked row with "Reveal": only on an email-identity instance and
    /// when the account has one.
    pub email: Option<String>,
    /// "Last changed: …"; `None` is "never".
    pub password_last_changed_at: Option<fluxer_proto::Timestamp>,
    /// "Change password" is offered (username instance).
    pub can_change_password: bool,
    /// The sentence in place of the button (email instance).
    pub password_sentence: Option<&'static str>,
    /// The recovery kit row (username instance).
    pub kit: Option<KitRow>,
    /// "Save a recovery kit" is shown: the account has none and "Not now" was not pressed.
    pub kit_reminder: bool,
}

/// The recovery kit row (`RecoveryKitRow`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KitRow {
    /// "You don't have a recovery kit yet".
    pub missing: bool,
    /// "Created: …".
    pub created_at: Option<fluxer_proto::Timestamp>,
    /// "Create recovery kit" or "Create a new kit".
    pub button: &'static str,
    pub creating: bool,
}

/// The Account page's sign-in rows; `None` while logged out.
#[must_use]
pub fn account_page(app: &App) -> Option<AccountPage> {
    let user = app.session.user()?;
    let username_sign_in = app.session.username_sign_in;
    let state = &app.user_settings.account;
    let status = state.kit.as_ref();
    let missing = status.is_some_and(|status| !status.has_recovery_kit);
    Some(AccountPage {
        username_sign_in,
        email: (!username_sign_in).then(|| user.email.clone()).flatten(),
        password_last_changed_at: user.password_last_changed_at,
        can_change_password: username_sign_in,
        password_sentence: (!username_sign_in)
            .then_some(crate::settings::account::CHANGE_PASSWORD_IN_WEB_APP),
        kit: username_sign_in.then(|| KitRow {
            missing,
            created_at: status.and_then(|status| status.created_at),
            button: if missing {
                CREATE_RECOVERY_KIT
            } else {
                crate::settings::account::NEW_KIT_CONFIRM
            },
            creating: state.kit_creating,
        }),
        kit_reminder: username_sign_in && missing && !state.kit_reminder_dismissed,
    })
}

/// The Security section's two-factor rows (`SecurityTab.tsx`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SecurityPage {
    /// The authenticator app is on: "Turn off" in place of "Set up".
    pub totp_on: bool,
    /// Passkeys are a second factor of the account (`hasPasskeyMfa`, `SecurityTab.tsx:154`:
    /// `authenticator_types` has WebAuthn). Turned on in the web app only (D2).
    pub passkey_mfa: bool,
    /// Any second factor, the authenticator app or passkeys (`hasAnyMfa`,
    /// `SecurityTab.tsx:155`): the backup codes row (`SecurityTab.tsx:376`).
    pub any_mfa: bool,
    /// The only passkey listed is a second factor (`isLastPasskeyWithMfa`,
    /// `SecurityTab.tsx:236`): deleting it warns.
    pub last_passkey_mfa: bool,
    /// The passkeys, as listed (`id`, `name`: private).
    pub passkeys: Vec<fluxer_proto::models::Passkey>,
    pub passkeys_loading: bool,
    pub passkeys_failed: bool,
}

/// The Security section; `None` while logged out.
#[must_use]
pub fn security_page(app: &App) -> Option<SecurityPage> {
    app.session.user()?;
    let security = &app.user_settings.security;
    let ctx = account_ctx(app);
    let totp_on = crate::settings::security::totp_on(&ctx);
    let passkey_mfa = crate::settings::security::passkey_mfa(&ctx);
    let passkeys = security.passkeys.value.clone().unwrap_or_default();
    Some(SecurityPage {
        totp_on,
        passkey_mfa,
        any_mfa: totp_on || passkey_mfa,
        last_passkey_mfa: passkey_mfa && passkeys.len() == 1,
        passkeys,
        passkeys_loading: security.passkeys.loading(),
        passkeys_failed: security.passkeys.failed,
    })
}

/// The Devices page (`DevicesTab.tsx`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DevicesPage {
    /// "Current device".
    pub current: Option<fluxer_proto::models::AuthSession>,
    /// "Other devices", as the server lists them.
    pub others: Vec<fluxer_proto::models::AuthSession>,
    /// How many are ticked: "Sign out N devices" when not zero.
    pub selected: usize,
    /// "Sign out all other devices": two others or more.
    pub sign_out_all: bool,
    pub loading: bool,
    pub failed: bool,
}

/// The Devices page.
#[must_use]
pub fn devices_page(app: &App) -> DevicesPage {
    let security = &app.user_settings.security;
    let sessions = security.sessions.value.as_deref().unwrap_or_default();
    let others: Vec<_> = sessions
        .iter()
        .filter(|session| !session.current)
        .cloned()
        .collect();
    DevicesPage {
        current: sessions.iter().find(|session| session.current).cloned(),
        sign_out_all: others.len() >= 2,
        others,
        selected: security.selected_sessions.len(),
        loading: security.sessions.loading(),
        failed: security.sessions.failed,
    }
}

fn account_ctx(app: &App) -> crate::settings::account::AccountCtx<'_> {
    crate::settings::account::AccountCtx {
        session: &app.session,
        guilds: &app.guilds,
        last_settings_tab: app.ui.last_settings_tab,
    }
}
