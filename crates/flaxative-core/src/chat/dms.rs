//! DMs and group DMs (Text chat spec §3.7, §6.2 "DMs").
//!
//! - `CreateDm { recipients }`: one recipient opens the DM with them (the open one is
//!   selected without asking), several make a group DM, at most the instance's
//!   `max_group_dm_recipients` − 1 others. The new channel is selected when it arrives.
//! - Recipients are added up to the cap (`getGroupDmRemainingSlots`), removed by the owner;
//!   `CHANNEL_RECIPIENT_ADD|REMOVE` and the answers update the channel.
//! - Closing a DM or leaving a group removes the channel once the server agrees.
//! - "Leave group" (`useLeaveGroup.tsx`, Daily use 15) asks first with
//!   [`Confirm::LeaveGroup`] (no Shift bypass), whose "Leave silently" switch comes back
//!   in the confirmed action; it sends `DELETE /channels/{id}?silent=true` (the flag only
//!   when set; "Delete my messages" needs sudo and is not built, spec §13), then toasts
//!   "Left group", or shows "Couldn't leave group".
//! - "Close DM" from a menu (Daily use 18) asks first with [`Confirm::CloseDm`] (no Shift
//!   bypass, `CloseDMConfirmation.tsx`), then toasts "DM closed"; the DM list's X sends it
//!   confirmed, as the original's closes at once. "Message" / "Open DM" with a blocked user
//!   asks first with [`Confirm::OpenBlockedDm`] ([`hold_blocked_dm`]). Their texts are
//!   [`confirm_text`], their accepting actions [`confirm_accept`].
//! - "Pin DM" / "Unpin DM" (Daily use 18): `PUT`/`DELETE /users/@me/channels/{id}/pin`; the
//!   pinned DMs come from `READY` (`pinned_dms`) and the answers; a toast says "Pinned DM",
//!   a failure shows "Something went wrong" / "Failed to pin DM" (`DMMenuData.tsx:330-355`).
//! - A group's name (≤ 100 characters, blank clears it) and icon go out with
//!   `PATCH /channels/{id}`. The icon is checked as the original's `useEditGroupForm.tsx`
//!   (Daily use 22a, #317; [`check_group_dm_icon`]): at most the instance's
//!   `avatar_max_size` ([`group_icon_max_size`]), a static image format, not animated (no
//!   GIF, no APNG), each refusal with the original's title and message
//!   ([`IconRefusal::title`], [`IconRefusal::message`]); the UI crops it or sends it as
//!   picked ("Skip"); the runtime sends it as a data URI ([`ApiRequest::EditGroupDmIcon`]).
//!   The answer toasts "Group updated".
//! - The friend picker lists the friends among the relationships, which live in
//!   [`social`](crate::social) (Daily use 11b) and are read through
//!   [`Social::relationship`](crate::social::Social::relationship).
//!
//! Changes to other domains (selecting a channel, removing or updating one) are queued as
//! events and applied by [`App::apply`](crate::App::apply) after this one
//! (`Dms::take_follow_ups`).

use std::collections::{BTreeSet, HashMap};

use fluxer_proto::limits;
use fluxer_proto::models::{CreateGroupDmRequest, EditChannelRequest, RelationshipType};
use fluxer_proto::{Channel, ChannelType, GatewayEvent, Snowflake};

use super::actions::Confirm;
use super::port::{FileDialog, FilePurpose, FileRef, FilesPicked};
use super::state::ChatLimits;
use super::{ChatCtx, Effects};
use crate::app::App;
use crate::effect::{ApiRequest, Effect};
use crate::error::CoreError;
use crate::event::{ApiResult, CoreEvent, UserAction};
use crate::ids::EffectId;
use crate::session::Session;
use crate::social::{self, ConfirmText, RelationshipError};

/// The longest group DM name the original's form accepts (`maxLength` 100).
pub const GROUP_NAME_MAX_CHARS: usize = 100;

/// The toast after leaving a group (`useLeaveGroup.tsx`).
pub const LEFT_GROUP: &str = "Left group";

/// The toast after closing a DM from its confirm (`CloseDMConfirmation.tsx`).
pub const DM_CLOSED: &str = "DM closed";

/// The largest group icon: the avatar limit (`AVATAR_MAX_SIZE`, 10 MiB, of the fork's
/// `packages/constants/src/AssetFormatPolicy.ts`).
pub const GROUP_ICON_MAX_SIZE: u64 = 10 * 1024 * 1024;

/// The media types a group icon may have: the original's raster formats without the
/// animated ones (`RASTER_FULL` minus GIF and APNG, `AssetFormatPolicy.ts`).
pub const GROUP_ICON_TYPES: [&str; 8] = [
    "image/png",
    "image/jpeg",
    "image/webp",
    "image/avif",
    "image/heic",
    "image/heif",
    "image/jxl",
    "image/svg+xml",
];

/// DM state beyond the channels themselves.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Dms {
    /// The "Select friends" modal, when open.
    pub picker: Option<FriendPicker>,
    /// Group DM edits on their way, by request.
    pub edits: HashMap<EffectId, Snowflake>,
    /// The DM or group DM being created; it is selected when it arrives.
    pub creating: Option<EffectId>,
    /// DMs being closed (or groups left), by request.
    pub closing: HashMap<EffectId, Snowflake>,
    /// Recipients being added or removed, by request: `(channel, user)`.
    pub recipients: HashMap<EffectId, (Snowflake, Snowflake)>,
    /// The icon picked for a group's settings, not saved yet.
    pub icon: Option<GroupIconPick>,
    /// Why the last request was not made, for the modals.
    pub refusal: Option<DmRefusal>,
    /// The last request the server refused, for the error modal.
    pub error: Option<CoreError>,
    /// Groups being left with "Leave group", by request.
    pub leaving: HashMap<EffectId, Snowflake>,
    /// The last toast put up ("Left group", "DM closed"), kept until the next.
    pub toast: Option<String>,
    /// How many toasts were put up: each event that sets the toast counts one, the same
    /// text again included (`App::run`). The screen shows the toast when this changes
    /// (#1552).
    pub toasts: u64,
    /// "Couldn't leave group", until `CloseConfirm`.
    pub leave_error: Option<RelationshipError>,
    /// The pinned DMs and group DMs, in order (`READY.pinned_dms`, then the answers).
    pub pinned: Vec<Snowflake>,
    /// Pin requests on their way: `(channel, pin)`.
    pinning: HashMap<EffectId, (Snowflake, bool)>,
    /// "Failed to pin DM" and the like, until `CloseConfirm`.
    pub pin_error: Option<RelationshipError>,
    /// DMs being closed from their confirm, which toast "DM closed" once closed.
    closing_confirmed: Vec<Snowflake>,
    follow_ups: Vec<FollowUp>,
}

/// The "Select friends" modal: a new group DM, or adding to `channel_id`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FriendPicker {
    pub channel_id: Option<Snowflake>,
    pub query: String,
    pub selected: Vec<Snowflake>,
}

/// An image picked for a group DM's icon.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupIconPick {
    pub channel_id: Snowflake,
    pub file: FileRef,
}

/// Why a DM request was not made.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DmRefusal {
    /// More people than a group DM holds: `max` more fit (others than the user in a new
    /// group, free places in an existing one).
    TooManyRecipients { max: u32 },
    /// The group icon cannot be used.
    Icon(IconRefusal),
}

/// Why a file cannot be a group icon.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum IconRefusal {
    /// Not an image of a supported format ("Unsupported icon format").
    Unsupported,
    /// Over the limit, in bytes ("Icon file is too large").
    TooLarge { max: u64 },
    /// An animated image, GIF or APNG ("Animated icons are not supported"; Daily use 22a).
    Animated,
}

impl IconRefusal {
    /// The title of the original's error modal (`EditGroupModal.tsx:45-64`).
    #[must_use]
    pub fn title(self) -> &'static str {
        match self {
            Self::Unsupported => "Unsupported icon format",
            Self::TooLarge { .. } => "Icon file is too large",
            Self::Animated => "Animated icons are not supported",
        }
    }

    /// The message of the original's error modal (`EditGroupModal.tsx:20-27`,
    /// `AssetFormatCopy.ts:10-13`).
    #[must_use]
    pub fn message(self) -> String {
        match self {
            Self::Unsupported => "Unsupported file type.".to_owned(),
            Self::TooLarge { max } => format!(
                "Icon file is too large. Choose a file smaller than {}.",
                file_size(max)
            ),
            Self::Animated => "Animated icons are not supported. Use a static image.".to_owned(),
        }
    }
}

/// The title of the error modal when the runtime cannot decode the picked image
/// (`EditGroupModal.tsx:62-64`); its message is [`INVALID_IMAGE_MESSAGE`].
pub const INVALID_IMAGE: &str = "Invalid image";
/// `INVALID_IMAGE_TRY_ANOTHER_DESCRIPTOR`.
pub const INVALID_IMAGE_MESSAGE: &str = "That image is invalid. Try another one.";
/// The toast once a group's name or icon is saved (`useEditGroupForm.tsx`).
pub const GROUP_UPDATED: &str = "Group updated";

/// `formatFileSize` in English: 1024-based units, at most one decimal, narrow unit names.
pub(crate) fn file_size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "kB", "MB", "GB"];
    let mut unit = 0;
    let mut divisor: u64 = 1;
    while unit < UNITS.len() - 1 && bytes / divisor >= 1024 {
        divisor *= 1024;
        unit += 1;
    }
    let tenths = (u128::from(bytes) * 10 + u128::from(divisor) / 2) / u128::from(divisor);
    let number = if tenths % 10 == 0 {
        (tenths / 10).to_string()
    } else {
        format!("{}.{}", tenths / 10, tenths % 10)
    };
    format!("{number}{}", UNITS[unit])
}

/// The largest group icon: the instance's `avatar_max_size` (`GlobalLimits.getAvatarMaxSize`),
/// [`GROUP_ICON_MAX_SIZE`] when it sets none.
#[must_use]
pub fn group_icon_max_size(app: &App) -> u64 {
    icon_limit(&app.session)
}

pub(crate) fn icon_limit(session: &Session) -> u64 {
    session
        .limits
        .as_deref()
        .and_then(|config| {
            limits::resolve(
                config,
                "avatar_max_size",
                &session.traits(),
                &BTreeSet::new(),
            )
        })
        .filter(|value| value.is_finite() && *value >= 1.0)
        .map_or(GROUP_ICON_MAX_SIZE, |value| {
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "finite and at least 1; `as` saturates at u64::MAX"
            )]
            let bytes = value as u64;
            bytes
        })
}

/// Whether `file` may be a group DM's icon, in the original's order
/// (`useEditGroupForm.tsx:83-113`): the size against `max` first, then the format, then
/// whether it moves (GIF and APNG; the store holds no file content, so a static GIF is
/// refused too, as the original's picker never offers one).
///
/// # Errors
///
/// The [`IconRefusal`] the original's error modal shows.
pub fn check_group_dm_icon(file: &FileRef, max: u64) -> Result<(), IconRefusal> {
    if file.size > max {
        return Err(IconRefusal::TooLarge { max });
    }
    let content_type = media_type(file);
    if matches!(content_type.as_str(), "image/gif" | "image/apng") {
        return Err(IconRefusal::Animated);
    }
    if !GROUP_ICON_TYPES.contains(&content_type.as_str()) {
        return Err(IconRefusal::Unsupported);
    }
    Ok(())
}

fn media_type(file: &FileRef) -> String {
    file.content_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase()
}

/// A change for another domain, turned into an event by `Dms::take_follow_ups`.
#[derive(Clone, Debug, PartialEq)]
#[expect(
    clippy::large_enum_variant,
    reason = "at most a few at a time, drained after each run and moved into a `CoreEvent`"
)]
enum FollowUp {
    Select(Snowflake),
    Gateway(GatewayEvent),
}

/// Whether `file` may be a group icon.
///
/// # Errors
///
/// [`IconRefusal::Unsupported`] for anything but a static image type of
/// [`GROUP_ICON_TYPES`], [`IconRefusal::TooLarge`] over [`GROUP_ICON_MAX_SIZE`].
pub fn check_group_icon(file: &FileRef) -> Result<(), IconRefusal> {
    let content_type = media_type(file);
    if !GROUP_ICON_TYPES.contains(&content_type.as_str()) {
        return Err(IconRefusal::Unsupported);
    }
    if file.size > GROUP_ICON_MAX_SIZE {
        return Err(IconRefusal::TooLarge {
            max: GROUP_ICON_MAX_SIZE,
        });
    }
    Ok(())
}

/// The most members a group DM has, the user included (`max_group_dm_recipients`).
pub(crate) fn group_cap(session: &Session) -> u32 {
    let fallback = ChatLimits::default().max_group_dm_recipients;
    session
        .limits
        .as_deref()
        .and_then(|config| {
            limits::resolve(
                config,
                "max_group_dm_recipients",
                &session.traits(),
                &BTreeSet::new(),
            )
        })
        .filter(|value| value.is_finite() && *value >= 0.0)
        .map_or(fallback, |value| {
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "finite, non-negative and clamped to the u32 range"
            )]
            let value = value.floor().min(f64::from(u32::MAX)) as u32;
            value
        })
}

/// How many more people fit: in a new group (`None`) the cap less the user
/// (`getMaxGroupDmOtherRecipients`), in `channel` the cap less its members
/// (`getGroupDmRemainingSlots`).
pub(crate) fn remaining_slots(cap: u32, channel: Option<&Channel>) -> u32 {
    match channel {
        None => cap.saturating_sub(1),
        Some(channel) => {
            let members = u32::try_from(channel.recipients.len())
                .unwrap_or(u32::MAX)
                .saturating_add(1);
            cap.saturating_sub(members)
        }
    }
}

pub(crate) fn is_group(channel: &Channel) -> bool {
    channel.guild_id.is_none() && channel.r#type == ChannelType::GroupDm
}

pub(crate) fn is_private(channel: &Channel) -> bool {
    channel.guild_id.is_none()
        && matches!(
            channel.r#type,
            ChannelType::Dm | ChannelType::GroupDm | ChannelType::DmPersonalNotes
        )
}

/// A group name as it goes out: trimmed, cut to [`GROUP_NAME_MAX_CHARS`], `None` when blank.
fn group_name(name: &str) -> Option<String> {
    let name: String = name.trim().chars().take(GROUP_NAME_MAX_CHARS).collect();
    let name = name.trim_end();
    (!name.is_empty()).then(|| name.to_owned())
}

impl Dms {
    pub(crate) fn reduce(
        &mut self,
        confirm: &mut Option<Confirm>,
        event: &CoreEvent,
        ctx: &ChatCtx<'_>,
        effects: &mut Effects<'_>,
    ) {
        match event {
            CoreEvent::User(UserAction::LeaveGroup {
                channel_id,
                silent,
                confirmed,
            }) => self.leave_group(*channel_id, *silent, *confirmed, confirm, ctx, effects),
            // The error dialog closes like a confirm.
            CoreEvent::User(UserAction::CloseConfirm) => {
                self.leave_error = None;
                self.pin_error = None;
            }
            CoreEvent::User(UserAction::CloseDm {
                channel_id,
                confirmed,
            }) => self.close(*channel_id, *confirmed, confirm, ctx, effects),
            CoreEvent::User(UserAction::PinDm { channel_id, pin }) => {
                self.pin(*channel_id, *pin, ctx, effects);
            }
            CoreEvent::User(action) => self.on_user(action, ctx, effects),
            CoreEvent::Gateway(event) => self.on_gateway(event),
            CoreEvent::Api(result) => self.on_result(result, ctx),
            CoreEvent::Files(picked) => self.on_files(picked, ctx),
            CoreEvent::EffectFailed { id, error } => self.on_failure(*id, error, ctx),
            _ => {}
        }
    }

    /// The events this reducer's last run calls for, in order: selecting a channel, and
    /// the channel changes a request's answer makes.
    pub(crate) fn take_follow_ups(&mut self) -> Vec<CoreEvent> {
        self.follow_ups
            .drain(..)
            .flat_map(|follow_up| match follow_up {
                FollowUp::Select(channel_id) => vec![
                    CoreEvent::User(UserAction::SelectGuild(None)),
                    CoreEvent::User(UserAction::SelectChannel(channel_id)),
                ],
                FollowUp::Gateway(event) => vec![CoreEvent::Gateway(event)],
            })
            .collect()
    }

    fn on_user(&mut self, action: &UserAction, ctx: &ChatCtx<'_>, effects: &mut Effects<'_>) {
        match action {
            UserAction::CreateDm { recipients } => self.create(recipients, ctx, effects),
            UserAction::AddRecipients { channel_id, users } => {
                self.add_recipients(*channel_id, users, ctx, effects);
            }
            UserAction::RemoveRecipient {
                channel_id,
                user_id,
            } => self.remove_recipient(*channel_id, *user_id, ctx, effects),
            UserAction::EditGroupDm {
                channel_id,
                name,
                icon,
            } => self.edit(*channel_id, name.as_deref(), icon.as_ref(), ctx, effects),
            UserAction::OpenFileDialog(dialog @ FileDialog::GroupIcon { channel_id }) => {
                if ctx.channels.by_id.get(channel_id).is_some_and(is_group) {
                    effects.push(Effect::OpenFileDialog(dialog.clone()));
                }
            }
            UserAction::OpenFriendPicker(channel_id) => {
                self.picker = Some(FriendPicker {
                    channel_id: *channel_id,
                    ..FriendPicker::default()
                });
                self.refusal = None;
            }
            UserAction::ToggleFriendPick(user_id) => self.toggle_pick(*user_id, ctx),
            UserAction::CloseFriendPicker => self.picker = None,
            _ => {}
        }
    }

    /// "Close DM": asks first unless `confirmed` (no Shift bypass), then closes.
    fn close(
        &mut self,
        channel_id: Snowflake,
        confirmed: bool,
        confirm: &mut Option<Confirm>,
        ctx: &ChatCtx<'_>,
        effects: &mut Effects<'_>,
    ) {
        let known = ctx.channels.by_id.get(&channel_id).is_some_and(is_private);
        if !known {
            return;
        }
        if !confirmed {
            *confirm = Some(Confirm::CloseDm { channel_id });
            return;
        }
        let asked =
            matches!(confirm, Some(Confirm::CloseDm { channel_id: open }) if *open == channel_id);
        if asked {
            *confirm = None;
        }
        if self.closing.values().any(|closing| *closing == channel_id) {
            return;
        }
        if asked && !self.closing_confirmed.contains(&channel_id) {
            self.closing_confirmed.push(channel_id);
        }
        let id = effects.api(ApiRequest::CloseChannel { channel_id });
        self.closing.insert(id, channel_id);
    }

    /// "Pin DM" / "Unpin DM".
    fn pin(
        &mut self,
        channel_id: Snowflake,
        pin: bool,
        ctx: &ChatCtx<'_>,
        effects: &mut Effects<'_>,
    ) {
        if !ctx.channels.by_id.get(&channel_id).is_some_and(is_private)
            || self
                .pinning
                .values()
                .any(|(pinning, _)| *pinning == channel_id)
        {
            return;
        }
        let id = effects.api(ApiRequest::PinDm { channel_id, pin });
        self.pinning.insert(id, (channel_id, pin));
    }

    /// "Leave group": asks first unless `confirmed` (no Shift bypass), then leaves.
    fn leave_group(
        &mut self,
        channel_id: Snowflake,
        silent: bool,
        confirmed: bool,
        confirm: &mut Option<Confirm>,
        ctx: &ChatCtx<'_>,
        effects: &mut Effects<'_>,
    ) {
        if !ctx.channels.by_id.get(&channel_id).is_some_and(is_group) {
            return;
        }
        if !confirmed {
            *confirm = Some(Confirm::LeaveGroup { channel_id });
            return;
        }
        if matches!(confirm, Some(Confirm::LeaveGroup { channel_id: asked }) if *asked == channel_id)
        {
            *confirm = None;
        }
        if self.leaving.values().any(|leaving| *leaving == channel_id) {
            return;
        }
        self.leave_error = None;
        let id = effects.api(ApiRequest::LeaveGroupDm {
            channel_id,
            silent,
            delete_messages: false,
        });
        self.leaving.insert(id, channel_id);
    }

    fn create(&mut self, recipients: &[Snowflake], ctx: &ChatCtx<'_>, effects: &mut Effects<'_>) {
        let mut others: Vec<Snowflake> = Vec::with_capacity(recipients.len());
        for user in recipients {
            if *user != ctx.me.id && !others.contains(user) {
                others.push(*user);
            }
        }
        self.refusal = None;
        match others.as_slice() {
            [] => {}
            [user] => {
                self.picker = None;
                // The DM that is open already (as the profile's "Message").
                let open = ctx.channels.by_id.values().find(|channel| {
                    channel.guild_id.is_none()
                        && channel.r#type == ChannelType::Dm
                        && channel.recipients.iter().any(|r| r.id == *user)
                });
                if let Some(channel) = open {
                    self.follow_ups.push(FollowUp::Select(channel.id));
                } else {
                    let id = effects.api(ApiRequest::OpenDm {
                        recipient_id: *user,
                    });
                    self.creating = Some(id);
                }
            }
            _ => {
                let max = remaining_slots(group_cap(ctx.session), None);
                if others.len() > max as usize {
                    self.refusal = Some(DmRefusal::TooManyRecipients { max });
                    return;
                }
                self.picker = None;
                let id = effects.api(ApiRequest::CreateGroupDm(CreateGroupDmRequest {
                    recipients: others,
                }));
                self.creating = Some(id);
            }
        }
    }

    fn add_recipients(
        &mut self,
        channel_id: Snowflake,
        users: &[Snowflake],
        ctx: &ChatCtx<'_>,
        effects: &mut Effects<'_>,
    ) {
        let Some(channel) = ctx.channels.by_id.get(&channel_id).filter(|c| is_group(c)) else {
            return;
        };
        self.refusal = None;
        let max = remaining_slots(group_cap(ctx.session), Some(channel)) as usize;
        let mut wanted: Vec<Snowflake> = Vec::with_capacity(users.len());
        for user in users {
            let member = *user == ctx.me.id || channel.recipients.iter().any(|r| r.id == *user);
            if !member && !wanted.contains(user) {
                wanted.push(*user);
            }
        }
        if wanted.len() > max {
            self.refusal = Some(DmRefusal::TooManyRecipients {
                max: u32::try_from(max).unwrap_or(u32::MAX),
            });
            wanted.truncate(max);
        }
        for user_id in wanted {
            let id = effects.api(ApiRequest::AddRecipient {
                channel_id,
                user_id,
            });
            self.recipients.insert(id, (channel_id, user_id));
        }
        self.picker = None;
    }

    fn remove_recipient(
        &mut self,
        channel_id: Snowflake,
        user_id: Snowflake,
        ctx: &ChatCtx<'_>,
        effects: &mut Effects<'_>,
    ) {
        let Some(channel) = ctx.channels.by_id.get(&channel_id).filter(|c| is_group(c)) else {
            return;
        };
        // Only the owner removes others; leaving is `CloseDm` (`LeaveGroup` from Daily use 15).
        if channel.owner_id != Some(ctx.me.id) || user_id == ctx.me.id {
            return;
        }
        let id = effects.api(ApiRequest::RemoveRecipient {
            channel_id,
            user_id,
        });
        self.recipients.insert(id, (channel_id, user_id));
    }

    fn edit(
        &mut self,
        channel_id: Snowflake,
        name: Option<&str>,
        icon: Option<&Option<FileRef>>,
        ctx: &ChatCtx<'_>,
        effects: &mut Effects<'_>,
    ) {
        let Some(channel) = ctx.channels.by_id.get(&channel_id).filter(|c| is_group(c)) else {
            return;
        };
        self.refusal = None;
        // The original always sends the name (`useEditGroupForm.tsx:178`).
        let name = match name {
            Some(name) => group_name(name),
            None => channel.name.as_deref().and_then(group_name),
        };
        let id = match icon {
            Some(Some(file)) => {
                if let Err(refusal) = check_group_dm_icon(file, icon_limit(ctx.session)) {
                    self.refusal = Some(DmRefusal::Icon(refusal));
                    return;
                }
                effects.api(ApiRequest::EditGroupDmIcon {
                    channel_id,
                    name,
                    icon: file.clone(),
                })
            }
            Some(None) => effects.api(ApiRequest::EditChannel {
                channel_id,
                request: EditChannelRequest {
                    name,
                    icon: Some(None),
                },
            }),
            None => effects.api(ApiRequest::EditChannel {
                channel_id,
                request: EditChannelRequest { name, icon: None },
            }),
        };
        if self
            .icon
            .as_ref()
            .is_some_and(|pick| pick.channel_id == channel_id)
        {
            self.icon = None;
        }
        self.edits.insert(id, channel_id);
    }

    fn toggle_pick(&mut self, user_id: Snowflake, ctx: &ChatCtx<'_>) {
        let friend = ctx
            .social
            .relationship(user_id)
            .is_some_and(|relationship| relationship.r#type == RelationshipType::Friend);
        let Some(picker) = self.picker.as_mut() else {
            return;
        };
        if let Some(index) = picker.selected.iter().position(|id| *id == user_id) {
            picker.selected.remove(index);
            return;
        }
        let channel = picker
            .channel_id
            .and_then(|channel_id| ctx.channels.by_id.get(&channel_id));
        let max = remaining_slots(group_cap(ctx.session), channel) as usize;
        if friend && picker.selected.len() < max {
            picker.selected.push(user_id);
        }
    }

    fn on_gateway(&mut self, event: &GatewayEvent) {
        match event {
            GatewayEvent::Ready(ready) => self.pinned.clone_from(&ready.pinned_dms),
            GatewayEvent::ChannelDelete(channel)
                if self
                    .icon
                    .as_ref()
                    .is_some_and(|pick| pick.channel_id == channel.id) =>
            {
                self.icon = None;
            }
            _ => {}
        }
    }

    fn on_result(&mut self, result: &ApiResult, ctx: &ChatCtx<'_>) {
        match result {
            // The profiles add the channel to the store; one created here is selected too.
            ApiResult::DmOpened(channel) => {
                if self.creating.take().is_some() {
                    self.error = None;
                    self.follow_ups.push(FollowUp::Select(channel.id));
                }
            }
            ApiResult::ChannelEdited(channel) => {
                let edits = self.edits.len();
                self.edits.retain(|_, edited| *edited != channel.id);
                if self.edits.len() < edits {
                    self.toast = Some(GROUP_UPDATED.to_owned());
                }
                self.error = None;
                self.follow_ups
                    .push(FollowUp::Gateway(GatewayEvent::ChannelUpdate(
                        channel.clone(),
                    )));
            }
            ApiResult::DmPinned { channel_id, pinned } => {
                self.pinning.retain(|_, (pinning, _)| pinning != channel_id);
                self.pinned.retain(|id| id != channel_id);
                if *pinned {
                    self.pinned.push(*channel_id);
                }
                let group = ctx.channels.by_id.get(channel_id).is_some_and(is_group);
                self.toast = Some(
                    match (group, *pinned) {
                        (false, true) => "Pinned DM",
                        (false, false) => "Unpinned DM",
                        (true, true) => "Pinned group DM",
                        (true, false) => "Unpinned group DM",
                    }
                    .to_owned(),
                );
            }
            ApiResult::ChannelClosed { channel_id } => {
                self.closing.retain(|_, closing| closing != channel_id);
                let confirmed = self.closing_confirmed.len();
                self.closing_confirmed
                    .retain(|closing| closing != channel_id);
                if self.closing_confirmed.len() < confirmed {
                    self.toast = Some(DM_CLOSED.to_owned());
                }
                let left = self.leaving.len();
                self.leaving.retain(|_, leaving| leaving != channel_id);
                if self.leaving.len() < left {
                    self.toast = Some(LEFT_GROUP.to_owned());
                }
                self.error = None;
                if let Some(channel) = ctx.channels.by_id.get(channel_id) {
                    self.follow_ups
                        .push(FollowUp::Gateway(GatewayEvent::ChannelDelete(Box::new(
                            channel.clone(),
                        ))));
                }
            }
            ApiResult::RecipientAdded {
                channel_id,
                user_id,
            } => {
                self.recipients
                    .retain(|_, pending| *pending != (*channel_id, *user_id));
                // The gateway says so too; the user is needed to show them.
                if let Some(user) = ctx.users.get(*user_id) {
                    self.follow_ups
                        .push(FollowUp::Gateway(GatewayEvent::ChannelRecipientAdd {
                            channel_id: *channel_id,
                            user: user.clone(),
                        }));
                }
            }
            ApiResult::RecipientRemoved {
                channel_id,
                user_id,
            } => {
                self.recipients
                    .retain(|_, pending| *pending != (*channel_id, *user_id));
                let user = ctx
                    .channels
                    .by_id
                    .get(channel_id)
                    .and_then(|channel| channel.recipients.iter().find(|r| r.id == *user_id));
                if let Some(user) = user {
                    self.follow_ups
                        .push(FollowUp::Gateway(GatewayEvent::ChannelRecipientRemove {
                            channel_id: *channel_id,
                            user: user.clone(),
                        }));
                }
            }
            _ => {}
        }
    }

    fn on_files(&mut self, picked: &FilesPicked, ctx: &ChatCtx<'_>) {
        let FilePurpose::GroupIcon { channel_id } = picked.purpose else {
            return;
        };
        if !ctx.channels.by_id.get(&channel_id).is_some_and(is_group) {
            return;
        }
        let Some(file) = picked.files.first() else {
            return;
        };
        match check_group_dm_icon(file, icon_limit(ctx.session)) {
            Ok(()) => {
                self.refusal = None;
                self.icon = Some(GroupIconPick {
                    channel_id,
                    file: file.clone(),
                });
            }
            Err(refusal) => self.refusal = Some(DmRefusal::Icon(refusal)),
        }
    }

    fn on_failure(&mut self, id: EffectId, error: &CoreError, ctx: &ChatCtx<'_>) {
        if let Some((channel_id, pin)) = self.pinning.remove(&id) {
            let group = ctx.channels.by_id.get(&channel_id).is_some_and(is_group);
            let message = match (group, pin) {
                (false, true) => "Failed to pin DM",
                (false, false) => "Failed to unpin DM",
                (true, true) => "Failed to pin group DM",
                (true, false) => "Failed to unpin group DM",
            };
            self.pin_error = Some(RelationshipError::new("Something went wrong", message));
            return;
        }
        if self.leaving.remove(&id).is_some() {
            self.leave_error = Some(RelationshipError::new(
                "Couldn't leave group",
                "Try again in a moment.",
            ));
            return;
        }
        let creating = self.creating == Some(id);
        if creating {
            self.creating = None;
        }
        if let Some(channel_id) = self.closing.get(&id) {
            let channel_id = *channel_id;
            self.closing_confirmed
                .retain(|closing| *closing != channel_id);
        }
        let ours = creating
            || self.edits.remove(&id).is_some()
            || self.closing.remove(&id).is_some()
            || self.recipients.remove(&id).is_some();
        if ours {
            self.error = Some(error.clone());
        }
    }
}

/// Whether the DM or group DM `channel_id` is pinned.
#[must_use]
pub fn is_pinned(app: &App, channel_id: Snowflake) -> bool {
    app.chat.dms.pinned.contains(&channel_id)
}

/// "Message" / "Open DM" with a blocked user asks first (`MessageUserMenuItem.tsx:40-60`,
/// no Shift bypass): an unconfirmed `MessageUser` for a blocked user opens
/// [`Confirm::OpenBlockedDm`] and is held (`true`: the DM is not opened); a confirmed one
/// closes that confirm and goes on. Run before the profiles, which open the DM.
pub(crate) fn hold_blocked_dm(
    event: &CoreEvent,
    social: &social::Social,
    confirm: &mut Option<Confirm>,
) -> bool {
    let CoreEvent::User(UserAction::MessageUser { user_id, confirmed }) = event else {
        return false;
    };
    if *confirmed {
        if matches!(confirm, Some(Confirm::OpenBlockedDm { user_id: open }) if open == user_id) {
            *confirm = None;
        }
        return false;
    }
    let blocked = social
        .relationship(*user_id)
        .is_some_and(|relationship| relationship.r#type == RelationshipType::Blocked);
    if blocked {
        *confirm = Some(Confirm::OpenBlockedDm { user_id: *user_id });
    }
    blocked
}

/// The texts of "Close DM" (`CloseDMConfirmation.tsx`) and of "Open DM" with a blocked user
/// (`blockedDmConfirmModal`); `None` for the confirms of other tasks.
#[must_use]
pub fn confirm_text(app: &App, confirm: &Confirm) -> Option<ConfirmText> {
    let text = |title: &str, body: String, confirm: &str, danger: bool| ConfirmText {
        title: title.to_owned(),
        body,
        confirm: confirm.to_owned(),
        cancel: "Cancel".to_owned(),
        danger,
        switch: None,
    };
    match confirm {
        Confirm::CloseDm { channel_id } => {
            // `getNickname(recipient, null)`.
            let me = app.session.user().map(|user| user.id);
            let name = app
                .channels
                .by_id
                .get(channel_id)
                .and_then(|channel| {
                    channel
                        .recipients
                        .iter()
                        .find(|user| Some(user.id) != me)
                        .or_else(|| channel.recipients.first())
                })
                .map(|user| social::friend_name(app, user.id))
                .unwrap_or_default();
            Some(text(
                "Close DM",
                format!("Close your DM with {name}? You can reopen it anytime."),
                "Close DM",
                true,
            ))
        }
        Confirm::OpenBlockedDm { user_id } => Some(text(
            "Open DM",
            format!(
                "You blocked {}. You won't be able to send messages unless you unblock them.",
                social::friend_name(app, *user_id)
            ),
            "Open DM",
            false,
        )),
        _ => None,
    }
}

/// The action that accepts "Close DM" or "Open DM": the same action, confirmed. `None` for
/// the confirms of other tasks.
#[must_use]
pub fn confirm_accept(confirm: &Confirm) -> Option<UserAction> {
    match confirm {
        Confirm::CloseDm { channel_id } => Some(UserAction::CloseDm {
            channel_id: *channel_id,
            confirmed: true,
        }),
        Confirm::OpenBlockedDm { user_id } => Some(UserAction::MessageUser {
            user_id: *user_id,
            confirmed: true,
        }),
        _ => None,
    }
}
