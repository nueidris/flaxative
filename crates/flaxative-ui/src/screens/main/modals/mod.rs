//! Modals of the main screen that belong to the text chat (Text chat spec §9.2, §9.6): a
//! card in the middle of the window over a dimmed backdrop that closes it, as is Escape.
//!
//! - [`reactors`]: who reacted with each emoji of a message (`MessageReactionsModal.tsx`).
//! - [`poll_create`]: "Create a poll" of the composer's plus menu (`CreatePollModal.tsx`).
//! - [`poll_voters`]: who voted for each answer of a poll (`PollVotersModal.tsx`).
//! - [`attachment_edit`]: a file of the upload tray's name, alt text and spoiler
//!   (`AttachmentEditModal.tsx`).
//! - [`upload_errors`]: why files were not added (`FileSizeTooLargeModal.tsx`,
//!   `TooManyAttachmentsModal.tsx`, `AttachmentPermissionDeniedModal.tsx`).
//! - [`external_link`]: "You are about to leave …" before an external link opens
//!   (`ExternalLinkWarningModal.tsx`, Text chat 43).
//! - [`invite_accept`]: the invite accept modal and its error modal
//!   (`InviteAcceptModal.tsx`, Daily use 34a).
//! - [`drop_overlay`]: where files dragged over the window go (`UploadDropModal.tsx`); not a
//!   modal in the iced sense: it takes no input, the drop is the window's.
//! - [`notification_settings`]: a guild's "Notification settings"
//!   (`GuildNotificationSettingsModal.tsx`, Daily use 30), opened from the guild and channel
//!   menus.
//! - [`invite`]: the invite modal of a channel, with "Invite link settings"
//!   (`InviteModal.tsx`, Daily use 34b), opened from the channel and guild menus.
//! - [`add_guild`]: the guild rail's add button and "Create or join a community"
//!   (`AddGuildButton.tsx`, `AddGuildModal.tsx`, Daily use 34b).
//! - [`channel_create`]: "Create channel" and "Create category" (`ChannelCreateModal.tsx`,
//!   `CategoryCreateModal.tsx`, #663), opened from the guild and channel list menus and a
//!   category's "+".
//! - [`duplicate_channel`]: "Duplicate channel" of the channel menu
//!   (`ChannelDuplicateModal.tsx`, Server administration 29).
//! - [`update`]: the updater's restart confirmation, error and manual download modals
//!   (`UpdaterModalCommands.tsx`, Text chat 73).
//! - [`add_saved_media`]: "Add to saved media" from an attachment's star
//!   (`AddFavoriteMemeModal.tsx`, Daily use 37a).
//! - [`friend_nickname`]: "Change friend nickname" of the user and DM menus
//!   (`ChangeFriendNicknameModal.tsx`, Daily use 31).
//! - [`voice_connection_confirm`]: "Voice connection confirmation", a join while the user is
//!   in the channel on another device (`VoiceConnectionConfirmModal.tsx`, #1539).
//! - [`voice_refusal`]: why a voice join was refused ("Voice channel full" and the other
//!   generic error modals, Daily use 36); it also draws the moderation failure modals.
//! - [`report`]: "Report message", the server's report flow (`ReportFlowModal.tsx`, Daily
//!   use 39).
//! - [`custom_status`]: "Set your status" of the status popout (`CustomStatusModal.tsx`,
//!   Daily use 32).
//! - [`nickname`], [`timeout`], [`ban`]: "Change nickname", "Timeout" and "Ban member" of
//!   the member menus (`BaseChangeNicknameModal.tsx`, `TimeoutMemberModal.tsx`,
//!   `BanMemberModal.tsx`; Server administration 27), drawn by the menus' view.
//! - [`ban_details`]: "Ban details" of a banned user (`BanDetailsModal.tsx`, Server
//!   administration 24), over the community settings' Bans tab.
//! - [`sudo`]: "Verify it's you", the identity check (`SudoVerificationModal.tsx`, Server
//!   administration 33), drawn by the application shell over every screen.
//! - [`transfer_ownership`]: "Transfer community ownership" of the member menu
//!   (`TransferOwnershipModal.tsx`, Server administration 33).
//! - [`hide_own_camera`]: "Hide your own camera?" when "Show my own camera" of the call's
//!   "More options" is turned off (`HideOwnCameraConfirmModal.tsx`, Camera plan Task 16),
//!   drawn with that menu.
//! - [`community_profile`]: "Edit community profile" of the guild menu (member cosmetics plan
//!   Task 30; no original sheet yet): the community's name banner and name font, with
//!   `cosmetics_picker`.
//! - [`add_game`]: "Add a game" of Settings → Privacy & safety → Game activity (Game activity
//!   plan, Task 13; no original), drawn over the settings.

pub mod add_game;
pub mod add_guild;
pub mod add_saved_media;
pub mod attachment_edit;
pub mod ban;
pub mod ban_details;
pub mod channel_create;
pub mod community_profile;
pub mod custom_status;
pub mod drop_overlay;
pub mod duplicate_channel;
pub mod external_link;
pub mod friend_nickname;
pub mod hide_own_camera;
pub mod invite;
pub mod invite_accept;
pub mod leave;
pub mod nickname;
pub mod notification_settings;
pub mod poll_create;
pub mod poll_voters;
pub mod reactors;
pub mod record_debug;
pub mod report;
pub mod sudo;
pub mod timeout;
pub mod transfer_ownership;
pub mod update;
pub mod upload_errors;
pub mod voice_connection_confirm;
pub mod voice_refusal;
