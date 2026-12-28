//! [`Scope`] and [`scope`]: whether an event concerns the machine or one account
//! (multi-instance spec §5.2, "Writing machine state"; plan Task 10).
//!
//! A machine event never enters an account's [`App::apply_account`](crate::App::apply_account):
//! [`Client::apply`](crate::Client::apply) hands it to [`machine::reduce`](crate::machine::reduce)
//! once. Every other event is the account's. In phase A1 `machine::reduce` still runs the
//! host account's whole reducer chain, so the reducers are not split yet; see
//! [`effect_scope`] for how its effects are tagged.
//!
//! The match on [`UserAction`] has no catch-all arm: a new action does not compile until it
//! is sorted here.

use crate::effect::Effect;
use crate::event::{CoreEvent, UserAction};
use crate::persist::PersistOp;
use crate::settings::{SettingsAction, SettingsCommand};
use crate::shell::ShellAction;

/// Who an event concerns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    /// This computer: audio, capture, the updater, the shell, the overlay, games, the window,
    /// the machine's settings.
    Machine,
    /// One account: its gateway, its REST answers, its timers, its views' actions.
    Account,
}

/// Whether `event` concerns the machine or one account.
///
/// Machine scope: the audio engine, capture, the camera devices, the updater, idle, the
/// shell, the overlay, games, streaming privacy and the system's UTC offset; and the user
/// actions of Appearance, Voice & Video, Keybinds, the notification sounds and the update
/// settings, the sidebar's width, the window's focus and visibility, mute and deafen, the
/// devices, push-to-talk, the microphone test, the desktop notifications switch, the status
/// API, the system's reduced motion and the machine-local settings. Everything else is the
/// account's.
#[must_use]
pub fn scope(event: &CoreEvent) -> Scope {
    match event {
        CoreEvent::Audio(_)
        | CoreEvent::Capture(_)
        | CoreEvent::Camera(_)
        | CoreEvent::Update(_)
        | CoreEvent::Idle(_)
        | CoreEvent::Shell(_)
        | CoreEvent::Overlay(_)
        | CoreEvent::Games(_)
        | CoreEvent::Streamer(_)
        | CoreEvent::Speech(_)
        | CoreEvent::SystemUtcOffset { .. } => Scope::Machine,
        CoreEvent::User(action) => user_scope(action),
        CoreEvent::Gateway(_)
        | CoreEvent::GatewayState(_)
        | CoreEvent::Api(_)
        | CoreEvent::Timer(_)
        | CoreEvent::EffectFailed { .. }
        | CoreEvent::Persisted(_)
        | CoreEvent::GatewayError(_)
        | CoreEvent::Voice(_)
        | CoreEvent::Upload(_)
        | CoreEvent::Files(_)
        | CoreEvent::Media(_)
        | CoreEvent::SudoToken { .. }
        | CoreEvent::MediaSave(_)
        | CoreEvent::RequestProgress { .. }
        | CoreEvent::VoiceNote(_) => Scope::Account,
    }
}

/// Whose effect `effect` is when a machine event made it: in phase A1 a machine event still
/// runs through its host account's reducers ([`reduce`](crate::machine::reduce())), so its
/// effects are sorted by what carries them out. An account's own runtime carries out its API
/// requests, its gateway (op 3, op 4, identify), its uploads, its timers, its persistence
/// (token, cache, account half of the settings, navigation), its authenticator secret and its
/// sudo token: [`Scope::Account`], the host's key. A timer a machine reducer starts in phase
/// A1 carries the host's key too: its [`CoreEvent::Timer`] comes back to the host, whose
/// chain is where that reducer runs. Everything else (voice, audio, capture, camera, the
/// window, the shell, the overlay, games, media players, the updater, notifications, the
/// machine's settings, the status token and the diagnostics text) is the machine's.
/// The matches have no catch-all arm: a new effect does not compile until it is sorted here.
#[must_use]
pub fn effect_scope(effect: &Effect) -> Scope {
    match effect {
        Effect::Api { .. }
        | Effect::ConnectGateway { .. }
        | Effect::DisconnectGateway
        | Effect::SendGateway(_)
        | Effect::Upload(_)
        | Effect::VoiceNote(_)
        | Effect::Schedule { .. } => Scope::Account,
        Effect::Persist(op) => match op {
            PersistOp::SaveToken(_)
            | PersistOp::ClearToken
            | PersistOp::SaveAccountLocal(_)
            | PersistOp::CacheMessages { .. }
            | PersistOp::CacheReady(_)
            | PersistOp::Navigation(_)
            | PersistOp::RekeyToken { .. } => Scope::Account,
            PersistOp::SaveMachineSettings(_)
            | PersistOp::RegenerateStatusToken
            | PersistOp::SaveAccounts(_) => Scope::Machine,
        },
        // The image caches are the machine's (the UI's and the platform's).
        Effect::Notify(_)
        | Effect::ForgetMedia(_)
        | Effect::OpenUrl(_)
        | Effect::Voice(_)
        | Effect::Audio(_)
        | Effect::Capture(_)
        | Effect::Clipboard(_)
        | Effect::OpenFileDialog(_)
        | Effect::Media(_)
        | Effect::Update(_)
        | Effect::Window(_)
        | Effect::Shell(_)
        | Effect::Camera(_)
        | Effect::Overlay(_)
        | Effect::Games(_)
        | Effect::Streamer(_)
        | Effect::Speech(_) => Scope::Machine,
        // The authenticator secret and the sudo token are the account's runtime's
        // (`account_rt.rs`); the diagnostics text is the desktop's.
        Effect::Settings(command) => match command {
            SettingsCommand::PrepareTotpSecret { .. }
            | SettingsCommand::ForgetTotpSecret
            | SettingsCommand::DropSudoToken => Scope::Account,
            SettingsCommand::CollectDiagnostics => Scope::Machine,
        },
    }
}

/// The scope of a user action: see [`scope`].
fn user_scope(action: &UserAction) -> Scope {
    match action {
        UserAction::SidebarResized(..)
        | UserAction::WindowFocus(..)
        | UserAction::WindowVisible(..)
        | UserAction::RegenerateStatusToken
        | UserAction::SetStatusApiEnabled(..)
        | UserAction::SetNotificationsEnabled(..)
        | UserAction::ToggleSelfMute
        | UserAction::ToggleSelfDeaf
        | UserAction::SetVoiceSetting(..)
        | UserAction::RefreshAudioSources
        | UserAction::SetInputDevice(..)
        | UserAction::SetOutputDevice(..)
        | UserAction::SetStreamOutputDevice(..)
        | UserAction::PttKey { .. }
        | UserAction::StartMicTest
        | UserAction::StopMicTest
        | UserAction::Update(..)
        | UserAction::SystemReducedMotion(..)
        | UserAction::SetShowMemberNameStyles(..)
        | UserAction::SetShowCommunityTags(..)
        | UserAction::ReadAloud(..) => Scope::Machine,
        UserAction::Settings(settings) => match settings {
            SettingsAction::Local(_) | SettingsAction::Appearance(_) => Scope::Machine,
            SettingsAction::Write(_)
            | SettingsAction::WritePrefs(_)
            | SettingsAction::EditFavoriteChannel(_)
            | SettingsAction::EditFavoriteCategory(_)
            | SettingsAction::SetFavoriteCategoryCollapsed(_)
            | SettingsAction::MoveFavoriteChannel(_)
            | SettingsAction::ReorderFavoriteChannel(_)
            | SettingsAction::SetFavoriteHideMutedChannels(_)
            | SettingsAction::Privacy(_)
            | SettingsAction::DataRequest(_)
            | SettingsAction::Account(_)
            | SettingsAction::Security(_)
            | SettingsAction::Streamer(_)
            | SettingsAction::CopyVoiceDiagnostics
            | SettingsAction::EditSyncedKeybind(_) => Scope::Account,
        },
        UserAction::Shell(shell) => match shell {
            ShellAction::Keybind(_) | ShellAction::NotificationPrefs(_) => Scope::Machine,
            ShellAction::SetSetting(_)
            | ShellAction::Tray(_)
            | ShellAction::Window(_)
            | ShellAction::CustomTheme(_)
            | ShellAction::Link(_)
            | ShellAction::Task(_)
            | ShellAction::SystemShortcuts(_) => Scope::Account,
        },
        UserAction::SetInstance(..)
        | UserAction::SubmitLogin { .. }
        | UserAction::SubmitTotp { .. }
        | UserAction::OpenRegistration
        | UserAction::OpenRegistrationLink(_)
        | UserAction::CloseRegistration
        | UserAction::SubmitRegistration(_)
        | UserAction::RegistrationNames { .. }
        | UserAction::Recovery(_)
        | UserAction::BrowserSignIn(_)
        | UserAction::Identify(_)
        | UserAction::Logout
        | UserAction::SelectGuild(..)
        | UserAction::OpenGuild(..)
        | UserAction::SelectChannel(..)
        | UserAction::ScrolledToOldest(..)
        | UserAction::DraftChanged { .. }
        | UserAction::SendDraft(..)
        | UserAction::RetrySend { .. }
        | UserAction::MarkRead(..)
        | UserAction::ToggleMemberList
        | UserAction::OpenSettings(..)
        | UserAction::CloseSettings
        | UserAction::OpenUrl(..)
        | UserAction::JoinVoice { .. }
        | UserAction::LeaveVoice
        | UserAction::RetryVoice
        | UserAction::ConfirmVoiceConnection(..)
        | UserAction::DismissVoiceError
        | UserAction::SetUserVolume { .. }
        | UserAction::SetLocalMute { .. }
        | UserAction::WatchStream(..)
        | UserAction::AddStream(..)
        | UserAction::StopWatching(..)
        | UserAction::StopWatchingAll
        | UserAction::OpenStreamDetails(..)
        | UserAction::CloseStreamDetails
        | UserAction::SetStreamVolume { .. }
        | UserAction::SetStreamMuted { .. }
        | UserAction::RequestStreamPreview(..)
        | UserAction::OpenScreenSharePicker { .. }
        | UserAction::CloseScreenSharePicker
        | UserAction::OpenDevicePicker { .. }
        | UserAction::PreviewShareDevice(..)
        | UserAction::StartScreenShare(..)
        | UserAction::ChangeScreenShareSource(..)
        | UserAction::StopScreenShare
        | UserAction::SetMuteStreamAudio(..)
        | UserAction::StartCall(..)
        | UserAction::AcceptCall(..)
        | UserAction::DeclineCall(..)
        | UserAction::EndCall(..)
        | UserAction::OpenSoundboard
        | UserAction::LoadGuildSounds(..)
        | UserAction::PlaySound { .. }
        | UserAction::ToggleFavouriteSound(..)
        | UserAction::UploadSound { .. }
        | UserAction::RenameSound { .. }
        | UserAction::EditSound { .. }
        | UserAction::PreviewSound { .. }
        | UserAction::PreviewLocalSound { .. }
        | UserAction::StopPreview
        | UserAction::DeleteSound { .. }
        | UserAction::SetSoundboardMute { .. }
        | UserAction::LoadEntranceSounds
        | UserAction::SetEntranceSound { .. }
        | UserAction::UploadEntranceSound { .. }
        | UserAction::RenameEntranceSound { .. }
        | UserAction::DeleteEntranceSound(..)
        | UserAction::PreviewEntranceSound(..)
        | UserAction::SetEntranceListenerMute { .. }
        | UserAction::SetEntranceListenerVolume { .. }
        | UserAction::ServerMute { .. }
        | UserAction::ServerDeafen { .. }
        | UserAction::DisconnectUser { .. }
        | UserAction::MoveUser { .. }
        | UserAction::OpenProfile { .. }
        | UserAction::CloseProfile
        | UserAction::MessageUser { .. }
        | UserAction::ComposerEdited { .. }
        | UserAction::DraftEdited { .. }
        | UserAction::ComposerAutocomplete(..)
        | UserAction::ComposerEscape(..)
        | UserAction::StartReply { .. }
        | UserAction::ToggleReplyMention(..)
        | UserAction::CancelReply(..)
        | UserAction::StartEdit { .. }
        | UserAction::EditLastMessage(..)
        | UserAction::SaveEdit(..)
        | UserAction::CancelEdit(..)
        | UserAction::ConfirmEveryone(..)
        | UserAction::ConfirmAuthToken
        | UserAction::ConfirmReplyMention
        | UserAction::AddFiles { .. }
        | UserAction::OpenFileDialog(..)
        | UserAction::RemoveAttachment { .. }
        | UserAction::MoveAttachment { .. }
        | UserAction::SetAttachmentSpoiler { .. }
        | UserAction::EditAttachment { .. }
        | UserAction::PasteLongText { .. }
        | UserAction::DismissUploadRefusal
        | UserAction::CancelUpload { .. }
        | UserAction::ToggleReaction { .. }
        | UserAction::RemoveReaction { .. }
        | UserAction::RemoveAllReactions { .. }
        | UserAction::OpenReactors { .. }
        | UserAction::LoadMoreReactors
        | UserAction::OpenReactionTooltip { .. }
        | UserAction::SendPoll { .. }
        | UserAction::VotePoll { .. }
        | UserAction::EndPoll { .. }
        | UserAction::OpenPollVoters { .. }
        | UserAction::LoadMorePollVoters
        | UserAction::ClosePollVoters
        | UserAction::PickEmoji { .. }
        | UserAction::PickSticker { .. }
        | UserAction::PickMeme { .. }
        | UserAction::PickGif { .. }
        | UserAction::ToggleFavoriteEmoji(..)
        | UserAction::ToggleEmojiSection(..)
        | UserAction::ToggleStickerSection(..)
        | UserAction::ToggleFavoriteGif(..)
        | UserAction::SetSkinTone(..)
        | UserAction::GifSearch(..)
        | UserAction::OpenGifView(..)
        | UserAction::DeleteMessage { .. }
        | UserAction::PinMessage { .. }
        | UserAction::SuppressEmbeds { .. }
        | UserAction::MarkUnread { .. }
        | UserAction::CopyMessage(..)
        | UserAction::ToggleBookmark { .. }
        | UserAction::RefreshBookmark { .. }
        | UserAction::Forward { .. }
        | UserAction::JumpToMessage { .. }
        | UserAction::JumpToPresent(..)
        | UserAction::ViewportAtBottom { .. }
        | UserAction::OpenPins(..)
        | UserAction::ClosePins
        | UserAction::LoadMorePins
        | UserAction::Search(..)
        | UserAction::OpenInbox(..)
        | UserAction::CloseInbox
        | UserAction::CloseConfirm
        | UserAction::OpenThread(..)
        | UserAction::CloseThread
        | UserAction::CreateThread { .. }
        | UserAction::SetThreadStarterFiles { .. }
        | UserAction::Favorites(..)
        | UserAction::LoadMoreInbox
        | UserAction::RemoveRecentMention(..)
        | UserAction::CreateDm { .. }
        | UserAction::EditGroupDm { .. }
        | UserAction::AddRecipients { .. }
        | UserAction::RemoveRecipient { .. }
        | UserAction::CloseDm { .. }
        | UserAction::OpenFriendPicker(..)
        | UserAction::ToggleFriendPick(..)
        | UserAction::CloseFriendPicker
        | UserAction::SetChatSetting(..)
        | UserAction::PlayAttachment { .. }
        | UserAction::PauseAttachment
        | UserAction::StopAttachment
        | UserAction::SaveAttachment { .. }
        | UserAction::LoadTextPreview { .. }
        | UserAction::ToggleTextPreview(..)
        | UserAction::CopyTextPreview(..)
        | UserAction::ToggleTextPreviewWrap
        | UserAction::OpenMedia { .. }
        | UserAction::OpenEmbedMedia { .. }
        | UserAction::CloseMedia
        | UserAction::PlayVideo(..)
        | UserAction::PauseVideo(..)
        | UserAction::SeekVideo { .. }
        | UserAction::SeekVideoBy { .. }
        | UserAction::SeekVideoPercent { .. }
        | UserAction::SetMediaVolume(..)
        | UserAction::ToggleMediaMute
        | UserAction::CycleVideoRate(..)
        | UserAction::ToggleVideoFullscreen(..)
        | UserAction::CloseVideo(..)
        | UserAction::GifvView { .. }
        | UserAction::OpenThreadFull(..)
        | UserAction::OpenThreadBrowser(..)
        | UserAction::CloseThreadBrowser
        | UserAction::ThreadBrowser(..)
        | UserAction::EditThread { .. }
        | UserAction::DeleteThread { .. }
        | UserAction::JoinThread(..)
        | UserAction::LeaveThread { .. }
        | UserAction::RemoveThreadMember { .. }
        | UserAction::SetThreadNotifications { .. }
        | UserAction::ThreadMembers(..)
        | UserAction::MuteThread { .. }
        | UserAction::Forum(..)
        | UserAction::Crosspost { .. }
        | UserAction::DismissCrosspostNudge { .. }
        | UserAction::FollowChannel { .. }
        | UserAction::OpenExternal { .. }
        | UserAction::ConfirmExternal { .. }
        | UserAction::CancelExternal
        | UserAction::PurgeNotes { .. }
        | UserAction::Mute(..)
        | UserAction::Unmute(..)
        | UserAction::SetGuildNotifications { .. }
        | UserAction::SetHideMutedChannels { .. }
        | UserAction::MarkCategoryRead(..)
        | UserAction::MarkGuildRead(..)
        | UserAction::SetStatus { .. }
        | UserAction::SetCustomStatus(..)
        | UserAction::OpenStatusPopout
        | UserAction::CloseStatusPopout
        | UserAction::Friend { .. }
        | UserAction::OpenFriends(..)
        | UserAction::FriendsSearch(..)
        | UserAction::Invite(..)
        | UserAction::AddGuild(..)
        | UserAction::ChannelCreate(..)
        | UserAction::LeaveGuild { .. }
        | UserAction::LeaveGroup { .. }
        | UserAction::PinDm { .. }
        | UserAction::CopyId(..)
        | UserAction::CopyUsername(..)
        | UserAction::OpenRecordDebug(..)
        | UserAction::CloseRecordDebug
        | UserAction::CopyChannelLink(..)
        | UserAction::CopyLinkChannelUrl(..)
        | UserAction::CopyEmojiUrl(..)
        | UserAction::OpenNotificationSettings { .. }
        | UserAction::OpenFollowChannel { .. }
        | UserAction::ToggleCategory { .. }
        | UserAction::CollapseAllCategories { .. }
        | UserAction::SetDefaultHideMutedChannels { .. }
        | UserAction::Switcher(..)
        | UserAction::Navigate(..)
        | UserAction::Report(..)
        | UserAction::OpenProfileModal { .. }
        | UserAction::AddNote { .. }
        | UserAction::CloseProfileModal
        | UserAction::ShowGlobalProfile(_)
        | UserAction::HoverProfile { .. }
        | UserAction::SaveNote { .. }
        | UserAction::DeleteAttachment { .. }
        | UserAction::FavoriteAttachment { .. }
        | UserAction::CopyAttachmentImage { .. }
        | UserAction::ForwardAttachment { .. }
        | UserAction::MentionUser { .. }
        | UserAction::NotificationClicked { .. }
        | UserAction::SeekAttachment { .. }
        | UserAction::CycleAttachmentRate { .. }
        | UserAction::DismissModerationFailure
        | UserAction::RevealBlockedGroup { .. }
        | UserAction::Admin(..)
        | UserAction::Camera(..)
        | UserAction::Overlay(..)
        | UserAction::Profile(..)
        | UserAction::FetchProfile { .. }
        | UserAction::Games(..)
        | UserAction::QuickShareGame
        | UserAction::CopyMediaLink { .. }
        | UserAction::HoverChannelRow { .. }
        | UserAction::OpenCosmeticsPicker(..)
        | UserAction::SaveCosmetics { .. }
        | UserAction::CosmeticsEverywhere(..)
        | UserAction::UploadNameplate { .. }
        | UserAction::RenameNameplate { .. }
        | UserAction::DeleteNameplate { .. }
        | UserAction::ResetMemberCosmetics { .. }
        | UserAction::BlockNameplateHere { .. }
        | UserAction::SetNameplateBlocklist { .. }
        | UserAction::DismissCosmeticsErrors { .. }
        | UserAction::LoadPersonalNameplates
        | UserAction::LoadMyGuildCosmetics { .. }
        | UserAction::UploadPersonalNameplate { .. }
        | UserAction::ReplacePersonalNameplate { .. }
        | UserAction::DeletePersonalNameplate { .. }
        | UserAction::GuildTags(..)
        | UserAction::VoiceNote(..)
        | UserAction::OpenCommunityProfile(..)
        | UserAction::MemberListViewport { .. } => Scope::Account,
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::ids::TimerId;

    #[test]
    fn favorite_reorder_is_account_scoped() {
        let event = CoreEvent::User(UserAction::Settings(
            crate::settings::SettingsAction::ReorderFavoriteChannel(
                fluxer_proto::prefs::FavoriteChannelReorderEdit {
                    channel_id: "channel".into(),
                    guild_id: "guild".into(),
                    category_id: Some("work".into()),
                    before_channel_id: None,
                },
            ),
        ));
        assert_eq!(scope(&event), Scope::Account);
        assert_eq!(
            scope(&CoreEvent::User(UserAction::Settings(
                crate::settings::SettingsAction::SetFavoriteHideMutedChannels(true),
            ))),
            Scope::Account
        );
    }

    #[test]
    fn effects_of_an_accounts_runtime_carry_its_key() {
        let account = [
            Effect::Schedule {
                id: TimerId(1),
                after: Duration::from_secs(1),
            },
            Effect::DisconnectGateway,
            Effect::Persist(PersistOp::ClearToken),
            Effect::Persist(PersistOp::RekeyToken {
                user_id: fluxer_proto::Snowflake(1),
            }),
            Effect::Settings(SettingsCommand::DropSudoToken),
            Effect::Settings(SettingsCommand::ForgetTotpSecret),
            // Whether the instance has the soundboard is the account's instance's (#1407):
            // its probe goes out on that account's link, with its token, to its origin.
            Effect::Api {
                id: crate::ids::EffectId(1),
                req: crate::effect::ApiRequest::ProbeSoundboard { probe: 1 },
            },
        ];
        for effect in &account {
            assert_eq!(effect_scope(effect), Scope::Account, "{effect:?}");
        }
        let machine = [
            Effect::Persist(PersistOp::RegenerateStatusToken),
            Effect::Persist(PersistOp::SaveAccounts(
                crate::machine::settings::AccountsStored::default(),
            )),
            Effect::Settings(SettingsCommand::CollectDiagnostics),
        ];
        for effect in &machine {
            assert_eq!(effect_scope(effect), Scope::Machine, "{effect:?}");
        }
    }

    /// The probe's answer and its failure come back to the account that asked (#1407): an
    /// account's events, never the machine's.
    #[test]
    fn soundboard_probe_answers_are_the_accounts() {
        let answer = CoreEvent::Api(crate::event::ApiResult::SoundboardProbe {
            probe: 1,
            sounds: Vec::new(),
        });
        assert_eq!(scope(&answer), Scope::Account);
        let failed = CoreEvent::EffectFailed {
            id: crate::ids::EffectId(1),
            error: crate::CoreError::Http {
                status: 404,
                code: Some("NOT_FOUND".to_owned()),
                message: String::new(),
            },
        };
        assert_eq!(scope(&failed), Scope::Account);
    }
}
