//! The user settings (Settings spec §5): the account's settings written through one queue,
//! the machine-local tables, and the ports the pages build on.
//!
//! - [`queue`]: every change of the account's settings and of the synced preferences'
//!   accessibility and privacy blocks goes through [`SettingsQueue`] (spec §5.3): applied
//!   at once, one request in flight, merged, spaced 500 ms, a refusal restoring exactly its
//!   members.
//! - [`local`]: the `[appearance]`, `[accessibility]`, `[chat]` and `[streamer]` tables of
//!   `settings.toml` (spec §5.4), in [`LocalSettings`](crate::LocalSettings).
//! - The requests of the account and privacy pages (spec §8, §9) are
//!   [`ApiRequest`](crate::ApiRequest) variants, their answers [`ApiResult`] variants; the
//!   ones the identity check guards belong to its third owner, the account
//!   ([`admin::sudo`](crate::admin::sudo)), whose outcomes land in
//!   [`UserSettingsState::sudo_outcomes`]. What only the runtime can do (the authenticator
//!   secret, dropping the sudo token) is [`Effect::Settings`](crate::Effect::Settings).
//!
//! - [`appearance`] and [`accessibility`] (Settings plan Task 10, spec §6.3, §7, §10): the
//!   theme, zoom, font size, group spacing, avatars, reduced motion, animation, DM preview
//!   and voice-row rules; [`SettingsAction::Appearance`] turns a page's change into the
//!   writes above, applied after its event on the appearance account (multi-instance plan,
//!   decision 11). The time and date texts are
//!   [`time::format`](crate::time::format).
//!
//! Settings plan Task 5 lands these ports; the page rules are later tasks' (10, 13, 17, 21),
//! which add their modules and their [`SettingsAction`] variants here.
//!
//! - [`account`] and [`security`] (Settings plan Task 13, spec §8): the password change, the
//!   recovery kit, disable and delete; devices, two-factor authentication, backup codes,
//!   passkeys and authorized apps. [`SettingsAction::Account`] and [`SettingsAction::Security`]
//!   drive them; their state is [`UserSettingsState::account`] and
//!   [`UserSettingsState::security`].
//!
//! No personal data in `Debug`: what a page sends that names a person, a device or a secret
//! travels in [`Private`] or in a type of `fluxer-proto` whose `Debug` is its name only.

pub mod accessibility;
pub mod account;
pub mod appearance;
pub mod local;
pub mod queue;
// Settings plan Task 17.
pub mod data_requests;
pub mod privacy;
pub mod security;
// Settings plan Task 21.
pub mod streamer;
// #1169.
pub(crate) mod echoes;
// #1226.
pub mod diagnostics;

use std::fmt;

use fluxer_proto::Theme;
use fluxer_proto::models::UserSettingsPatch;
use fluxer_proto::prefs::KeybindEdit;

use crate::admin::Admin;
use crate::admin::sudo::AccountOutcome;
use crate::effect::Effects;
use crate::event::{CoreEvent, UserAction};
use crate::machine::MachineRequest;

pub use account::{AccountAction, AccountState, Typed};
pub use appearance::{AppearanceAction, SystemScheme};
pub use local::{
    AccessibilityLocal, AppearanceLocal, ChatLocal, LocalChange, Narration, Popout, PopoutSizes,
    ReadAloudKey, ReadAloudLocal, StreamerKey, StreamerLocal,
};
pub use queue::{PickerOutcome, PickerParts, PrefsBase, PrefsChange, PrefsMember, SettingsQueue};
pub use security::{SecurityAction, SecurityState};

/// A value that names a person, a device or a secret: compared and cloned as itself, its
/// `Debug` is `Private(..)` (Settings plan Global Constraints, spec §13.1).
#[derive(Clone, Default, PartialEq, Eq, Hash)]
pub struct Private<T>(pub T);

impl<T> fmt::Debug for Private<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Private(..)")
    }
}

/// The user settings' state, [`App::user_settings`](crate::App::user_settings).
#[derive(Clone, Debug, Default)]
pub struct UserSettingsState {
    /// The account's settings as this client shows them, and the writes on their way.
    pub queue: SettingsQueue,
    /// How the identity check ended for the account's requests, on the last event (spec
    /// §8.1): the machines of Task 13 read them; replaced on every event.
    pub sudo_outcomes: Vec<AccountOutcome>,
    /// The events a page's rule leads to (the Privacy page's writes), applied after its
    /// event.
    follow_ups: Vec<CoreEvent>,
    /// The [`SettingsAction::Appearance`] picks of the last event, which leave the store as
    /// [`MachineRequest::AppearanceWrite`] (multi-instance plan, Task 23).
    appearance_picks: Vec<appearance::AppearanceAction>,
    /// The Privacy page: the question of a "Direct messages" switch, the voice-activity
    /// switch (Settings plan Task 17).
    pub privacy: privacy::PrivacyState,
    /// The latest export and the data-request wizard (Settings plan Task 17).
    pub data_requests: data_requests::DataRequests,
    /// The account machines (Settings plan Task 13, spec §8.2, §8.3, §8.6).
    pub account: AccountState,
    /// The security machines (Settings plan Task 13, spec §8.4, §8.5, §8.7).
    pub security: SecurityState,
    /// "Copy voice diagnostics" while the runtime gathers the text (#1226).
    pub diagnostics: diagnostics::DiagnosticsState,
}

impl UserSettingsState {
    /// The theme the account holds, as shown (a change on its way included).
    #[must_use]
    pub fn account_theme(&self) -> Theme {
        self.queue
            .settings()
            .map(fluxer_proto::UserSettings::theme)
            .unwrap_or_default()
    }

    /// "Developer mode" (Settings spec §12, row 70): the account's `developer_mode` as
    /// shown, a change on its way included; off before `READY` and when the account says
    /// nothing. While it is on, the navigation lists the Developer group's two tabs and the
    /// user-area popout and participant menu carry their copy items.
    #[must_use]
    pub fn developer_mode(&self) -> bool {
        self.queue
            .settings()
            .is_some_and(fluxer_proto::UserSettings::developer_mode)
    }

    /// The events the last one leads to, for [`App::apply`](crate::App::apply) to apply
    /// after it.
    pub(crate) fn take_follow_ups(&mut self) -> Vec<CoreEvent> {
        std::mem::take(&mut self.follow_ups)
    }

    /// The appearance picks of the last event, as the machine requests that carry them to
    /// the appearance account ([`MachineRequest::AppearanceWrite`]).
    pub(crate) fn take_appearance_requests(&mut self) -> Vec<MachineRequest> {
        std::mem::take(&mut self.appearance_picks)
            .into_iter()
            .map(MachineRequest::AppearanceWrite)
            .collect()
    }
}

/// Something done on a settings page, carried by
/// [`UserAction::Settings`](crate::UserAction::Settings). Later tasks append
/// their pages' actions (append-only).
#[derive(Clone, Debug, PartialEq)]
pub enum SettingsAction {
    /// Change members of the account's settings (spec §5.3): shown at once, sent through
    /// the queue. Its `synced_preferences` members are ignored: the synced preferences
    /// change through [`WritePrefs`](Self::WritePrefs).
    Write(Box<UserSettingsPatch>),
    /// Change members of the synced preferences' accessibility and privacy blocks: shown at
    /// once, sent through the queue as one `synced_preferences` member built at send time.
    WritePrefs(Vec<PrefsChange>),
    /// Add/remove a visible channel shortcut through the account's synced-preferences queue.
    EditFavoriteChannel(fluxer_proto::prefs::FavoriteChannelEdit),
    /// Edit a stable Favorite category in the latest synced state.
    EditFavoriteCategory(fluxer_proto::prefs::FavoriteCategoryEdit),
    /// Set one existing category's collapse state.
    SetFavoriteCategoryCollapsed(fluxer_proto::prefs::FavoriteCategoryCollapse),
    /// Move an accessible existing Favorite channel to a category.
    MoveFavoriteChannel(fluxer_proto::prefs::FavoriteChannelCategoryEdit),
    /// Reorder a Favorite channel relative to a stable sibling channel ID.
    ReorderFavoriteChannel(fluxer_proto::prefs::FavoriteChannelReorderEdit),
    /// Hide muted channels in the dedicated Favorites workspace.
    SetFavoriteHideMutedChannels(bool),
    /// Change a machine-local setting (spec §5.4): written to `settings.toml` at once.
    Local(LocalChange),
    /// A change of the Themes and Appearance pages that a rule turns into the writes above
    /// (Settings plan Task 10): applied after this event, through the same queue and table.
    Appearance(AppearanceAction),
    /// A change of the Privacy page that a rule turns into a [`Write`](Self::Write), or its
    /// questions (Settings plan Task 17).
    Privacy(privacy::PrivacyAction),
    /// The export and the data-request wizard (Settings plan Task 17).
    DataRequest(data_requests::DataRequestAction),
    /// The Account page and its modals (Settings plan Task 13).
    Account(AccountAction),
    /// The Security section, Devices and Authorized apps (Settings plan Task 13).
    Security(SecurityAction),
    /// Streaming privacy beyond its switches: the bar's "Turn off" (Settings plan Task 21).
    Streamer(streamer::StreamerAction),
    /// "Copy voice diagnostics" in the user-area popout, in developer mode (#1226).
    CopyVoiceDiagnostics,
    /// Change one record of the account's synced shortcuts, through the queue. Nothing is sent
    /// when the record is not there or already is as asked. The local shortcuts do not change.
    EditSyncedKeybind(Box<KeybindEdit>),
}

/// The visible guild channel this Favorites edit names. Menus, rendering and queued
/// actions use the same membership and channel-type permission gate.
#[must_use]
pub fn favorite_channel_allowed(
    app: &crate::App,
    edit: &fluxer_proto::prefs::FavoriteChannelEdit,
) -> bool {
    favorite_channel(app, &edit.channel_id, &edit.guild_id).is_some()
}

/// Resolve only currently accessible, supported guild channels. No fetch or speculative shortcut.
#[must_use]
pub fn favorite_channel<'a>(
    app: &'a crate::App,
    channel_id: &str,
    guild_id: &str,
) -> Option<&'a fluxer_proto::Channel> {
    use fluxer_proto::ChannelType;
    let channel = app.channels.by_id.get(&channel_id.parse().ok()?)?;
    let me = app.session.user()?.id;
    let record = app.guilds.by_id.get(&channel.guild_id?)?;
    if record.unavailable || (record.guild.owner_id != me && !record.members.contains_key(&me)) {
        return None;
    }
    (channel.id.to_string() == channel_id
        && channel.guild_id?.to_string() == guild_id
        && matches!(
            channel.r#type,
            ChannelType::GuildText
                | ChannelType::GuildAnnouncement
                | ChannelType::GuildVoice
                | ChannelType::GuildLink
                | ChannelType::GuildForum
                | ChannelType::GuildMedia
        )
        && crate::selectors::sidebar::can_view(app, channel))
    .then_some(channel)
}

/// Whether a rendered desired membership change still differs from current state.
#[must_use]
pub fn favorite_channel_change(app: &crate::App, edit: &fluxer_proto::prefs::FavoriteChannelEdit) -> bool {
    favorite_channel_allowed(app, edit) && app.user_settings.queue.prefs().is_some_and(|current| {
        current.favorites.channels.iter().any(|entry| {
            entry.channel_id == edit.channel_id && entry.guild_id == edit.guild_id
        }) != edit.favorite
    })
}

/// Toggle the current account's membership of an accessible channel, through the same
/// ordered write used by the channel menu. None when settings or access are unavailable.
#[must_use]
pub fn favorite_channel_toggle(
    app: &crate::App,
    channel_id: fluxer_proto::Snowflake,
) -> Option<fluxer_proto::prefs::FavoriteChannelEdit> {
    let channel = app.channels.by_id.get(&channel_id)?;
    let channel_id = channel_id.to_string();
    let guild_id = channel.guild_id?.to_string();
    favorite_channel(app, &channel_id, &guild_id)?;
    let current = app.user_settings.queue.prefs()?;
    let favorite = !current
        .favorites
        .channels
        .iter()
        .any(|entry| entry.channel_id == channel_id && entry.guild_id == guild_id);
    Some(fluxer_proto::prefs::FavoriteChannelEdit {
        channel_id,
        guild_id,
        favorite,
    })
}

/// The write of the "Developer mode" switch (`AdvancedClientDeveloperControls.tsx:16`):
/// the account's `developer_mode`, through the queue.
#[must_use]
pub fn developer_mode_change(on: bool) -> SettingsAction {
    SettingsAction::Write(Box::new(UserSettingsPatch {
        developer_mode: Some(on),
        ..UserSettingsPatch::default()
    }))
}

/// The settings reducer. Runs after the identity check, whose account outcomes it takes.
pub(crate) fn reduce(
    state: &mut UserSettingsState,
    event: &CoreEvent,
    admin: &mut Admin,
    effects: &mut Effects<'_>,
) {
    state.sudo_outcomes = admin.sudo.take_account_outcomes();
    // The writes of an appearance pick are the appearance account's (multi-instance plan,
    // decision 11): the pick leaves the store as a machine request, resolved where that
    // account is known (`machine::apply_request`, `Client::apply_requests`).
    if let CoreEvent::User(UserAction::Settings(SettingsAction::Appearance(action))) = event {
        state.appearance_picks.push(*action);
    }
    state.queue.reduce(event, &mut admin.toast, effects);
    let developer_mode = state.developer_mode();
    diagnostics::reduce(
        &mut state.diagnostics,
        event,
        developer_mode,
        &mut admin.toast,
        effects,
    );
}

/// The Privacy page's rules and the data requests (Settings plan Task 17), after
/// [`reduce`], whose account outcomes they read. Their writes are applied after the event.
pub(crate) fn reduce_privacy(
    state: &mut UserSettingsState,
    event: &CoreEvent,
    guilds: &crate::Guilds,
    me: Option<&fluxer_proto::UserPrivate>,
    ui: &crate::UiState,
    admin: &mut Admin,
    effects: &mut Effects<'_>,
) {
    let ctx = privacy::PrivacyCtx { guilds, me };
    privacy::reduce(state, event, &ctx, &mut admin.toast, effects);
    let page_open = data_requests::page_open(ui, event);
    data_requests::reduce(state, event, page_open, admin, effects);
}

/// What [`Effect::Settings`](crate::Effect::Settings) asks the runtime for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SettingsCommand {
    /// Generate an authenticator secret (20 random bytes, Base32 without padding,
    /// `app/auth/utils/AuthMfaUtils.ts:5-31`) and keep it for
    /// [`ApiRequest::EnableTotp`](crate::ApiRequest::EnableTotp); answer with
    /// [`ApiResult::TotpSecretPrepared`](crate::ApiResult::TotpSecretPrepared), the
    /// `otpauth://totp/<issuer>:<account>?secret=…&issuer=<issuer>` text.
    PrepareTotpSecret {
        /// The instance's product name.
        issuer: String,
        /// The username.
        account: Private<String>,
    },
    /// Forget the prepared secret: the set-up modal closed.
    ForgetTotpSecret,
    /// Drop the sudo token: the account's methods changed (two-factor turned on or off,
    /// `app/auth/commands/MfaCommands.ts:106`).
    DropSudoToken,
    /// Gather the text `--debug-info` prints, exactly as it prints it, and answer with
    /// [`ApiResult::DiagnosticsCollected`](crate::ApiResult::DiagnosticsCollected)
    /// ("Copy voice diagnostics", #1226).
    CollectDiagnostics,
}

#[cfg(test)]
mod tests {
    use fluxer_proto::{GatewayEvent, LoginResponse, ReadyPayload, WellKnown};
    use secrecy::{ExposeSecret, SecretString};
    use url::Url;
    use uuid::Uuid;

    use super::*;
    use crate::admin::sudo::{self, SudoOutcome};
    use crate::admin::{AdminAction, SudoAction, SudoAnswer};
    use crate::effect::{ApiRequest, Effect};
    use crate::error::CoreError;
    use crate::event::{ApiResult, UserAction};
    use crate::ids::EffectId;
    use crate::persist::{LocalSettings, PersistResult};
    use crate::{App, CoreConfig};

    const WELL_KNOWN: &str = include_str!("../../../../fixtures/rest/well_known.json");
    const LOGIN_OK: &str = include_str!("../../../../fixtures/rest/login_ok.json");
    const READY: &str = include_str!("../../../../fixtures/gateway/ready.json");

    fn app() -> App {
        let mut app = App::new(CoreConfig::new(
            Url::parse("https://fluxer.forked.io").expect("instance URL"),
        ));
        app.apply(CoreEvent::Persisted(PersistResult::Loaded {
            token: None,
            settings: LocalSettings::new(Uuid::nil(), String::new()),
            cached_ready: None,
        }));
        let well_known: WellKnown = serde_json::from_str(WELL_KNOWN).expect("well_known");
        let login: LoginResponse = serde_json::from_str(LOGIN_OK).expect("login_ok");
        app.apply(CoreEvent::User(UserAction::SubmitLogin {
            login: "someone@example.com".to_owned(),
            password: SecretString::from("made up"),
        }));
        app.apply(CoreEvent::Api(ApiResult::Discover(well_known)));
        app.apply(CoreEvent::Api(ApiResult::Login(login)));
        let frame: serde_json::Value = serde_json::from_str(READY).expect("ready fixture");
        let ready: ReadyPayload = serde_json::from_value(frame["d"].clone()).expect("ready");
        app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready))));
        app
    }

    /// Sends `req` through the identity check as an account machine would (Task 13 gives
    /// them their actions); ids far above the store's own.
    fn send(app: &mut App, next: &mut u64, req: ApiRequest) -> EffectId {
        let mut effects = Effects::new(next);
        let id = sudo::send(&mut app.admin.sudo, &mut effects, req);
        assert_eq!(effects.finish().len(), 1);
        id
    }

    fn sudo_required() -> CoreError {
        CoreError::Http {
            status: 403,
            code: Some(fluxer_proto::errors::SUDO_MODE_REQUIRED.to_owned()),
            message: "Sudo mode required".to_owned(),
        }
    }

    fn wrong_password() -> CoreError {
        CoreError::Http {
            status: 400,
            code: Some(fluxer_proto::errors::validation::INVALID_PASSWORD.to_owned()),
            message: "Invalid password".to_owned(),
        }
    }

    fn submit(app: &mut App, password: &str) -> Vec<Effect> {
        app.apply(CoreEvent::User(UserAction::Admin(AdminAction::Sudo(
            SudoAction::Submit(SudoAnswer::Password(SecretString::from(
                password.to_owned(),
            ))),
        ))))
    }

    fn resent(effects: &[Effect]) -> (EffectId, &ApiRequest) {
        effects
            .iter()
            .find_map(|effect| match effect {
                Effect::Api { id, req } => Some((*id, req)),
                _ => None,
            })
            .expect("sent again")
    }

    fn change_password() -> ApiRequest {
        ApiRequest::ChangePassword {
            new_password: SecretString::from("EXAMPLE-NEW-PASSWORD"),
            sudo: None,
        }
    }

    #[test]
    fn sudo_owner_account_resumes_and_releases() {
        let mut app = app();
        let mut next = 1_000_000;

        // Held, asked for, sent again with the answer, done.
        let id = send(&mut app, &mut next, change_password());
        app.apply(CoreEvent::EffectFailed {
            id,
            error: sudo_required(),
        });
        let prompt = app.admin.sudo.prompt.as_ref().expect("the check asks");
        assert!(matches!(
            *prompt.request,
            ApiRequest::ChangePassword { sudo: None, .. }
        ));
        assert!(
            app.user_settings.sudo_outcomes.is_empty(),
            "still on its way"
        );
        let effects = submit(&mut app, "EXAMPLE-PASSWORD");
        let (_, req) = resent(&effects);
        match req {
            ApiRequest::ChangePassword {
                new_password,
                sudo: Some(SudoAnswer::Password(answer)),
            } => {
                assert_eq!(new_password.expose_secret(), "EXAMPLE-NEW-PASSWORD");
                assert_eq!(answer.expose_secret(), "EXAMPLE-PASSWORD");
            }
            other => panic!("not the held request with the answer: {other:?}"),
        }
        assert!(
            app.user_settings.sudo_outcomes.is_empty(),
            "resumed, not ended"
        );
        app.apply(CoreEvent::Api(ApiResult::PasswordChanged));
        assert!(
            app.admin.sudo.prompt.is_none(),
            "the answer's success closes the modal"
        );
        let outcomes = &app.user_settings.sudo_outcomes;
        assert_eq!(outcomes.len(), 1);
        assert_eq!(outcomes[0].outcome, SudoOutcome::Done);
        assert!(
            matches!(
                outcomes[0].request,
                ApiRequest::ChangePassword { sudo: None, .. }
            ),
            "kept without the answer"
        );
        // Taken once: the next event has none.
        app.apply(CoreEvent::Api(ApiResult::SessionsLoggedOut));
        assert!(app.user_settings.sudo_outcomes.is_empty());

        // Held, then cancelled: released quietly.
        let id = send(
            &mut app,
            &mut next,
            ApiRequest::DisableAccount { sudo: None },
        );
        app.apply(CoreEvent::EffectFailed {
            id,
            error: sudo_required(),
        });
        app.apply(CoreEvent::User(UserAction::Admin(AdminAction::Sudo(
            SudoAction::Cancel,
        ))));
        let outcomes = &app.user_settings.sudo_outcomes;
        assert_eq!(outcomes.len(), 1);
        assert_eq!(outcomes[0].outcome, SudoOutcome::Abandoned);
        assert!(matches!(
            outcomes[0].request,
            ApiRequest::DisableAccount { .. }
        ));

        // Held, then the answer refused too many times: released with the refusal.
        let id = send(
            &mut app,
            &mut next,
            ApiRequest::DeletePasskey {
                id: Private("passkey-1".to_owned()),
                sudo: None,
            },
        );
        app.apply(CoreEvent::EffectFailed {
            id,
            error: sudo_required(),
        });
        for attempt in 0..=sudo::MAX_REPROMPTS {
            let effects = submit(&mut app, "wrong");
            let (id, _) = resent(&effects);
            app.apply(CoreEvent::EffectFailed {
                id,
                error: wrong_password(),
            });
            if attempt < sudo::MAX_REPROMPTS {
                assert!(app.user_settings.sudo_outcomes.is_empty(), "asked again");
            }
        }
        let outcomes = &app.user_settings.sudo_outcomes;
        assert_eq!(outcomes.len(), 1);
        assert_eq!(outcomes[0].outcome, SudoOutcome::Failed(wrong_password()));
        assert!(app.admin.sudo.prompt.is_none());

        // Another refusal than the identity check's: the owner learns it at once.
        let id = send(
            &mut app,
            &mut next,
            ApiRequest::DeleteAccount { sudo: None },
        );
        let owns = CoreError::Http {
            status: 400,
            code: Some("USER_OWNS_GUILDS".to_owned()),
            message: "You own communities".to_owned(),
        };
        app.apply(CoreEvent::EffectFailed {
            id,
            error: owns.clone(),
        });
        let outcomes = &app.user_settings.sudo_outcomes;
        assert_eq!(outcomes.len(), 1);
        assert_eq!(outcomes[0].outcome, SudoOutcome::Failed(owns));
    }

    #[test]
    fn private_values_debug_as_their_name() {
        let hashes = Private(vec!["EXAMPLE-ID-HASH".to_owned()]);
        assert_eq!(format!("{hashes:?}"), "Private(..)");
        let req = ApiRequest::RenamePasskey {
            id: Private("EXAMPLE-PASSKEY-ID".to_owned()),
            name: Private("EXAMPLE-PASSKEY-NAME".to_owned()),
            sudo: None,
        };
        let text = format!("{req:?}");
        assert!(!text.contains("EXAMPLE"), "{text}");
        let req = ApiRequest::ChangePassword {
            new_password: SecretString::from("EXAMPLE-NEW-PASSWORD"),
            sudo: Some(SudoAnswer::Password(SecretString::from("EXAMPLE-PASSWORD"))),
        };
        let text = format!("{req:?}");
        assert!(!text.contains("EXAMPLE"), "{text}");
        let command = SettingsCommand::PrepareTotpSecret {
            issuer: "Fluxer".to_owned(),
            account: Private("EXAMPLE-USERNAME".to_owned()),
        };
        assert!(!format!("{command:?}").contains("EXAMPLE"));
        let base = queue::PrefsBase(vec![1, 2, 3]);
        assert_eq!(format!("{base:?}"), "PrefsBase(3 bytes)");
    }
}
