//! Invites and guild membership (Daily use spec §3.6).
//!
//! The invites the messages link to (code → [`InviteState`], fetched once per code), the
//! accept modal, the invite modal of a channel, "Create or join a community", and leaving a
//! guild or a group.
//!
//! Daily use 16a fills the cache, the cards ([`cards`]) and the accept flow
//! ([`invite_accept_modal`]); Daily use 16b the invite modal ([`invite_modal`]), the
//! add-a-community modal ([`add_guild`]) and leaving a guild ([`can_leave_guild`]).
//!
//! The invite modal (`InviteModal.tsx`) creates an invite `{max_age: 604800, max_uses: 0,
//! temporary: false}` as it opens; "Create new link" replaces it with the settings chosen,
//! clamped to the server's limits. "Invite" next to a friend sends the link to their DM (the
//! DM is opened first when there is none) or to the group DM of the row. Which view the modal
//! shows (the friends or "Invite link settings") and the search text are the view's own
//! state: the model gives both views and [`InviteRecipient::matches`] filters the rows.
//!
//! A new community (`GuildCreateForm.tsx`) is `POST /guilds {name, icon?}` with a static
//! icon; once the answer is in and its `GUILD_CREATE` too, its `system_channel_id` opens.
//! Joining by link extracts the code with [`link_code`] (else takes the text as it is) and
//! runs the accept flow above. Leaving (`useLeaveGuild.tsx`) asks first with
//! [`Confirm::LeaveGuild`] (no Shift bypass, no "Delete my messages" switch: spec §13), is
//! hidden for the owner, and on success removes the guild at once, as the `GUILD_DELETE`
//! that follows would, which leaves for the DMs when it was selected.
//!
//! The accept flow is the original's `acceptAndTransitionToChannel`
//! (`feat/invite/commands/InviteCommands.tsx:219-289`):
//!
//! ```text
//! Accept(code) --not cached--> GET /invites/{code} --answer--+
//!      |                                                     |
//!      +--cached-----------------------------------------> group DM: POST, open the DM
//!                                                            member: open the channel
//!                                                            else:   POST, open the channel
//! ```
//!
//! "Open the channel" is the guild root when the invite's channel is a category or a link
//! channel. A guild with visits enabled joins too: the native client has no visits (spec
//! §13, §17 Q11). A failure shows the original's error modal ([`InviteError`]).

use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap, VecDeque};

use fluxer_proto::models::{
    ChannelInviteCreate, DocumentError, InviteMetadata, InviteResponse, InviteType,
    RelationshipType, TemplateCode, TemplateDocument, TemplateFetchError, UserPartial,
};
use fluxer_proto::{
    Channel, ChannelType, Endpoints, GatewayEvent, Guild, Permissions, Snowflake, errors,
};

use crate::app::App;
use crate::channels::Channels;
use crate::chat::dms::{GROUP_ICON_MAX_SIZE, IconRefusal, check_group_icon, file_size};
use crate::chat::{ClipboardWrite, Confirm, FileRef};
use crate::effect::{ApiRequest, Effect, Effects};
use crate::error::CoreError;
use crate::event::{
    AddGuildAction, AddGuildStep, ApiResult, CoreEvent, InviteAction, InviteSettings, UserAction,
};
use crate::guilds::Guilds;
use crate::ids::{EffectId, TimerId};
use crate::profiles::existing_dm;
use crate::selectors::members::display_name;
use crate::selectors::profile::PRODUCT_NAME;
use crate::selectors::sidebar::{channel_tree, dm_list, dm_name};
use crate::session::Session;
use crate::template_import::{
    ImportOutcome, LeftOut, OTHER_PLATFORM, PasteFallback, RATE_LIMIT_WAIT, RATE_LIMIT_WAIT_MAX,
    TemplateImport, fetch_error_text, invalid_link_text, parse_template_link, plan,
    template_document_url,
};

/// At most this many invite codes of a message get a card (`CodeLinkUtils.findCodeMatches`).
pub const MAX_CODES: usize = 10;

/// `GUILD_VISIT_AGE_RESTRICTED` (`ApiErrorCodes.ts:368`): the server refuses an adults-only
/// community to someone who may not see it. Not among `fluxer_proto::errors`' codes, which
/// list what the protocol tasks needed.
pub const GUILD_VISIT_AGE_RESTRICTED: &str = "GUILD_VISIT_AGE_RESTRICTED";

/// `ACCOUNT_LIMITED` (`ApiErrorCodes.ts:12`): the original's account-limited modal is not
/// built; the generic error shows instead.
const ACCOUNT_LIMITED: &str = "ACCOUNT_LIMITED";

/// `max_guilds` of the original's `DEFAULT_STOCK_LIMITS` (`packages/limits/src/
/// LimitDefaults.ts`).
const DEFAULT_MAX_GUILDS: u32 = 200;

/// The error card (`InviteEmbed.tsx`, `InviteNotFoundError`).
pub const UNKNOWN_INVITE_TITLE: &str = "Unknown invite";
pub const UNKNOWN_INVITE_HELP: &str = "Try asking for a new invite.";
/// The error card's disabled button.
pub const UNKNOWN_INVITE_BUTTON: &str = "Invite unavailable";
/// The accept modal of an invite that does not resolve (`InviteMessageDescriptors.ts`).
pub const INVITE_NOT_FOUND_TITLE: &str = "Invite not found";
pub const INVITE_NOT_FOUND_TEXT: &str = "This invite may have expired or been deleted.";

/// The longest invite the server accepts (`MAX_INVITE_AGE_SECONDS`), in seconds.
pub const MAX_INVITE_AGE_SECONDS: u32 = ChannelInviteCreate::MAX_AGE_SECONDS;
/// The most uses an invite may allow (`MAX_INVITE_USES`).
pub const MAX_INVITE_USES: u32 = ChannelInviteCreate::MAX_USES;
/// "Community name" takes 1–100 characters (`GuildCreateShared.tsx`).
pub const GUILD_NAME_MAX_CHARS: usize = 100;
/// "Invite link" of "Join community" takes at most 100 characters (`GuildJoinForm.tsx`).
pub const INVITE_LINK_MAX_CHARS: usize = 100;

/// The leave confirm (`useLeaveGuild.tsx`, `LeaveConfirmModal`): its title and button.
pub const LEAVE_COMMUNITY_TITLE: &str = "Leave community";
/// Its text.
pub const LEAVE_COMMUNITY_BODY: &str = "Leave this community? You won't see its messages anymore.";
/// Its secondary button.
pub const LEAVE_COMMUNITY_CANCEL: &str = "Cancel";
/// The toast after leaving.
pub const LEFT_COMMUNITY: &str = "Left community";
/// The toast after "Invite to community" (`dm_menu_data/shared.ts:5`).
pub const INVITE_SENT_FOR: &str = "Invite sent for";

const SOMETHING_WENT_WRONG: &str = "Something went wrong";

const UNNAMED_GROUP: &str = "Unnamed group";
const JOIN_COMMUNITY: &str = "Join community";
const GO_TO_COMMUNITY: &str = "Go to community";
const INVITES_DISABLED: &str = "Invites disabled";
const INVITES_PAUSED: &str = "Invites paused";
const JOIN_GROUP: &str = "Join group";
const ALREADY_JOINED: &str = "Already joined";
const JOIN_GROUP_DM: &str = "Join group DM";
const INVITED_TO_JOIN: &str = "You've been invited to join";
const INVITED_TO_GROUP_DM: &str = "You've been invited to join a group DM by";
const CARD_PAUSED: &str = "Invites are paused for this community.";
const MODAL_PAUSED: &str = "This community has paused invites. You can try again later.";

/// The guild features the invite card reads (`GuildConstants.ts:118-119`).
const FEATURE_INVITES_DISABLED: &str = "INVITES_DISABLED";
const FEATURE_RAID_DETECTED: &str = "RAID_DETECTED";

/// Invites and the modals around them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Invites {
    /// What is known of each invite code seen.
    pub cache: HashMap<String, InviteState>,
    /// The accept modal, when open.
    pub modal: Option<InviteModal>,
    /// The invite modal of a channel ("Invite people"), when open.
    pub create: Option<CreateInvite>,
    /// "Create or join a community", when open.
    pub add_guild: Option<AddGuild>,
    /// Why the last accept, invite send or leave failed, shown over everything until closed.
    pub error: Option<InviteError>,
    /// The last toast put up ("Left community", "Invite sent for …"), kept until the next.
    pub toast: Option<String>,
    /// How many toasts were put up: each event that sets the toast counts one, the same
    /// text again included (`App::run`). The screen shows the toast when this changes
    /// (#1552).
    pub toasts: u64,
    /// The `GET /invites/{code}` requests out, by effect.
    fetching: HashMap<EffectId, String>,
    /// The `POST /invites/{code}` requests out, by effect.
    accepting: HashMap<EffectId, String>,
    /// Codes to accept once their `GET` answers.
    accept_after_fetch: BTreeSet<String>,
    /// The `POST /guilds` out.
    creating_guild: Option<EffectId>,
    /// That `POST /guilds` carries a template (#1533): how many channels and roles the
    /// new community should have.
    importing: Option<(usize, usize)>,
    /// A community made from a template, until its `GUILD_CREATE` shows what it holds.
    verifying: Option<Verifying>,
    /// Template lookups wait for this timer after a 429, the modal closed or not.
    template_cooling: Option<TimerId>,
    /// The `GUILD_CREATE`s seen while a template import was out, the newest last, at most
    /// [`SEEN_CREATED_MAX`]: each guild with its channel and role counts (the new
    /// community's may come before the answer, and others may come after it).
    seen_created: VecDeque<(Snowflake, usize, usize)>,
    /// The guild just created and the channel to open, until its `GUILD_CREATE` is in.
    select_created: Option<(Snowflake, Option<Snowflake>)>,
    /// The `DELETE /users/@me/guilds/{id}` requests out, by effect.
    leaving: HashMap<EffectId, Snowflake>,
    /// Makes the nonces of the invite links sent unique.
    sequence: u64,
    /// Where to go once this event is reduced (`Invites::take_follow_ups`).
    follow_ups: Vec<Destination>,
    /// "Invite to community" sends on their way (Daily use 18).
    to_community: Vec<ToCommunity>,
}

/// One "Invite to community" on its way: the invite, then the DM, then the link
/// (`InviteMenuItems.tsx:64-111`).
#[derive(Clone, Debug, PartialEq, Eq)]
struct ToCommunity {
    channel_id: Snowflake,
    user_id: Snowflake,
    /// The guild's name, for the toast.
    guild_name: String,
    step: ToCommunityStep,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum ToCommunityStep {
    /// `POST /channels/{id}/invites`.
    Creating(EffectId),
    /// The link waits for the DM to open.
    OpeningDm { id: EffectId, link: String },
    /// The message with the link.
    Sending { id: EffectId, nonce: String },
}

/// A community made from a template, waiting for its `GUILD_CREATE`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Verifying {
    guild_id: Snowflake,
    channel_id: Option<Snowflake>,
    /// Channels and roles (`@everyone` included) it should have.
    expected: (usize, usize),
    /// When the check gives up and opens the community all the same.
    deadline: Option<TimerId>,
}

/// How many `GUILD_CREATE`s are kept while a template import is out.
const SEEN_CREATED_MAX: usize = 16;

/// How long the check of a community made from a template waits for it to arrive.
pub const VERIFY_WAIT: std::time::Duration = std::time::Duration::from_secs(15);

/// The toast when that wait ran out.
pub const VERIFY_TIMED_OUT: &str = crate::product_text!("The community was created, but ", " couldn't check that \
                                    everything in the template is in it.");

/// What is known of one invite code.
#[derive(Clone, Debug, PartialEq)]
pub enum InviteState {
    /// Asked for.
    Loading,
    Resolved(Box<InviteResponse>),
    /// The request failed: the invite is unknown or expired, or the server did not answer.
    Failed(CoreError),
}

/// The accept modal of one invite.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InviteModal {
    pub code: String,
}

/// The invite modal of a channel.
#[derive(Clone, Debug, PartialEq)]
pub struct CreateInvite {
    pub channel_id: Snowflake,
    /// "Invite link settings" of the link shown (or being created).
    pub settings: InviteSettings,
    /// The link shown; `None` until the first one is created.
    pub invite: Option<Box<InviteMetadata>>,
    /// The user may not invite to the channel: the original's "unavailable" modal.
    pub unavailable: bool,
    /// The `POST /channels/{id}/invites` out.
    creating: Option<EffectId>,
    /// The links on their way, by recipient (a user, or a group DM's channel).
    sending: HashMap<Snowflake, Sending>,
    /// The recipients the link went to: their button says "Sent".
    pub sent: BTreeSet<Snowflake>,
}

/// One invite link on its way to a recipient.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Sending {
    /// `POST /users/@me/channels` for the DM with this user, first.
    OpeningDm(EffectId),
    /// The message itself.
    Message { id: EffectId, nonce: String },
}

/// "Create or join a community".
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AddGuild {
    pub step: AddGuildStep,
    /// "Community name".
    pub name: String,
    /// The icon picked for a new community.
    pub icon: Option<FileRef>,
    /// Why the last icon picked was refused; cleared by the next pick.
    pub icon_error: Option<IconRefusal>,
    /// Why the server refused to create the community, under the name.
    pub error: Option<String>,
    /// "Invite link".
    pub invite_link: String,
    /// The code being joined from "Join community"; the modal closes once it is joined.
    pub joining: Option<String>,
    /// "Import Discord template" (#1533).
    pub import: TemplateImport,
}

impl AddGuild {
    /// The import's preview, the one a community is being made from.
    fn awaits_import(&self) -> bool {
        self.step == AddGuildStep::Import && self.import.plan.is_some()
    }
}

/// Why accepting an invite failed: one of the original's error modals
/// (`showGuildInviteAcceptFailure`, `InviteCommands.tsx:110-183`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InviteError {
    /// "Couldn't join community" / "Try again in a moment.": any other refusal.
    Failed,
    /// `USER_BANNED_FROM_GUILD`.
    Banned,
    /// `USER_IP_BANNED_FROM_GUILD`.
    IpBanned,
    /// `TEMPORARY_INVITE_REQUIRES_PRESENCE`.
    GatewayRequired,
    /// `GUILD_VISIT_AGE_RESTRICTED`.
    AdultsOnly,
    /// `INVITES_DISABLED` (`InvitesDisabledModal`); `raid` when the guild has
    /// `RAID_DETECTED`.
    InvitesDisabled { raid: bool },
    /// A 403 `FEATURE_TEMPORARILY_DISABLED` (`FeatureTemporarilyDisabledModal`).
    FeatureDisabled,
    /// `MAX_GUILD_MEMBERS` (`GuildAtCapacityModal`).
    AtCapacity,
    /// `MAX_GUILDS` (`MaxGuildsModal`), with the user's limit.
    TooManyCommunities { max: u32 },
    /// Leaving a community failed (`useLeaveGuild.tsx`).
    LeaveFailed,
    /// An invite link could not be sent to a friend (`InviteModal.tsx`).
    SendFailed,
}

impl InviteError {
    /// The modal's title.
    #[must_use]
    pub fn title(&self) -> String {
        match self {
            Self::Failed | Self::AdultsOnly => "Couldn't join community",
            Self::Banned => "You're banned",
            Self::IpBanned => "Your IP is banned",
            Self::GatewayRequired => "Gateway connection required",
            Self::InvitesDisabled { .. } => INVITES_PAUSED,
            Self::FeatureDisabled => "Feature temporarily disabled",
            Self::AtCapacity => "Community at capacity",
            Self::TooManyCommunities { .. } => "Too many communities",
            Self::LeaveFailed => "Failed to leave community",
            Self::SendFailed => "Something went wrong",
        }
        .to_owned()
    }

    /// The modal's text.
    #[must_use]
    pub fn message(&self) -> String {
        match self {
            Self::Failed => "Try again in a moment.".to_owned(),
            Self::Banned => "You are banned from this community and cannot join.".to_owned(),
            Self::IpBanned => {
                "Your IP address is banned from this community and you cannot join.".to_owned()
            }
            Self::GatewayRequired => {
                "Temporary invites need a live connection. Check yours and try again.".to_owned()
            }
            Self::AdultsOnly => "This community is for adults only.".to_owned(),
            Self::InvitesDisabled { raid: true } => format!(
                "{PRODUCT_NAME} spotted a possible raid here. Invites are paused — try again later."
            ),
            Self::InvitesDisabled { raid: false } => {
                "Admins paused invites — you can't join right now.".to_owned()
            }
            Self::FeatureDisabled => "This feature is paused. Try again later.".to_owned(),
            Self::AtCapacity => "This community has reached its maximum member limit and is not \
                                 accepting new members at this time."
                .to_owned(),
            Self::TooManyCommunities { max } => {
                let noun = if *max == 1 {
                    "community"
                } else {
                    "communities"
                };
                format!(
                    "You've reached the maximum number of communities you can join ({} {noun}). \
                     Leave a community before joining another one.",
                    grouped(*max)
                )
            }
            Self::LeaveFailed => "Couldn't leave right now. Try again in a moment.".to_owned(),
            Self::SendFailed => "Couldn't send invite. Try again.".to_owned(),
        }
    }
}

/// Where an accepted invite leads: a guild (its root when `channel_id` is `None`), or a DM.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Destination {
    Guild {
        guild_id: Snowflake,
        channel_id: Option<Snowflake>,
    },
    Dm(Snowflake),
    /// The guild was left: removed from the store as its `GUILD_DELETE` would.
    Left(Snowflake),
}

/// What the reducer reads of the rest of the store.
pub(crate) struct InviteCtx<'a> {
    pub session: &'a Session,
    pub guilds: &'a Guilds,
    pub channels: &'a Channels,
}

impl Invites {
    /// Sees every event of a logged-in store.
    pub(crate) fn reduce(
        &mut self,
        event: &CoreEvent,
        ctx: &InviteCtx<'_>,
        confirm: &mut Option<Confirm>,
        effects: &mut Effects<'_>,
    ) {
        match event {
            CoreEvent::User(UserAction::Invite(action)) => self.on_action(action, ctx, effects),
            CoreEvent::User(UserAction::AddGuild(action)) => {
                self.on_add_guild(action, ctx, effects);
            }
            CoreEvent::User(UserAction::LeaveGuild {
                guild_id,
                confirmed,
            }) => self.leave(*guild_id, *confirmed, ctx, confirm, effects),
            CoreEvent::Api(ApiResult::InviteCreated { channel_id, invite }) => {
                let link = ctx
                    .session
                    .endpoints
                    .as_ref()
                    .map(|endpoints| invite_url(endpoints, &invite.invite.code));
                self.community_invite_created(*channel_id, link, ctx, effects);
                if let Some(create) = self.create.as_mut()
                    && create.channel_id == *channel_id
                {
                    create.invite = Some(invite.clone());
                    create.creating = None;
                }
            }
            CoreEvent::Api(ApiResult::DmOpened(channel)) => {
                self.community_dm_opened(channel, effects);
                self.dm_opened(channel, ctx, effects);
            }
            CoreEvent::Api(ApiResult::Sent { nonce, .. }) => {
                self.community_sent(nonce);
                if let Some(create) = self.create.as_mut()
                    && let Some(recipient) = create.recipient_of_nonce(nonce)
                {
                    create.sending.remove(&recipient);
                    create.sent.insert(recipient);
                }
            }
            CoreEvent::Api(ApiResult::GuildCreated(guild)) => {
                self.guild_created(guild, ctx, effects);
            }
            // A new session (the gateway identified again): the new community comes in READY,
            // already in the store, and no `GUILD_CREATE` follows.
            CoreEvent::Gateway(GatewayEvent::Ready(_)) => {
                if let Some(verifying) = self.verifying
                    && let Some(record) = ctx.guilds.by_id.get(&verifying.guild_id)
                {
                    self.verify_created(verifying, (record.channels.len(), record.roles.len()));
                }
            }
            CoreEvent::Gateway(GatewayEvent::GuildCreate(data)) => {
                if self.importing.is_some() {
                    if self.seen_created.len() >= SEEN_CREATED_MAX {
                        self.seen_created.pop_front();
                    }
                    self.seen_created
                        .push_back((data.id, data.channels.len(), data.roles.len()));
                }
                if let Some(verifying) = self.verifying
                    && verifying.guild_id == data.id
                {
                    self.verify_created(verifying, (data.channels.len(), data.roles.len()));
                }
                if let Some((guild_id, channel_id)) = self.select_created
                    && guild_id == data.id
                    && self.creating_guild.is_none()
                {
                    self.select_created = None;
                    self.follow_ups.push(Destination::Guild {
                        guild_id,
                        channel_id,
                    });
                }
            }
            CoreEvent::Api(ApiResult::TemplateFetched { code, outcome }) => {
                self.template_fetched(code, outcome, effects);
            }
            CoreEvent::Timer(timer) => {
                if self.template_cooling == Some(*timer) {
                    self.template_cooling = None;
                }
                if let Some(verifying) = self.verifying
                    && verifying.deadline == Some(*timer)
                {
                    self.verify_timed_out(verifying);
                }
            }
            CoreEvent::Api(ApiResult::GuildLeft { guild_id }) => {
                self.leaving.retain(|_, leaving| leaving != guild_id);
                self.toast = Some(LEFT_COMMUNITY.to_owned());
                if ctx.guilds.by_id.contains_key(guild_id) {
                    self.follow_ups.push(Destination::Left(*guild_id));
                }
            }
            CoreEvent::User(UserAction::OpenExternal { url }) => {
                // An invite link opens the accept modal instead of the browser
                // (`LinkRenderer.tsx:796`); `chat::links` leaves it alone.
                if let Some(code) = ctx
                    .session
                    .endpoints
                    .as_ref()
                    .and_then(|endpoints| link_code(url, endpoints))
                {
                    self.open_modal(code, effects);
                }
            }
            CoreEvent::Api(ApiResult::Invite { code, invite }) => {
                self.fetching.retain(|_, asked| asked != code);
                self.cache
                    .insert(code.clone(), InviteState::Resolved(invite.clone()));
                if self.accept_after_fetch.remove(code) {
                    self.accept_resolved(code, invite, ctx, effects);
                }
            }
            CoreEvent::Api(ApiResult::InviteAccepted { code, invite }) => {
                self.accepting.retain(|_, asked| asked != code);
                self.joined(code, invite);
            }
            CoreEvent::EffectFailed { id, error } => {
                if let Some(at) = self
                    .to_community
                    .iter()
                    .position(|sending| sending.waits_on(*id))
                {
                    let sending = self.to_community.remove(at);
                    tracing::debug!(%error, "inviting to a community failed");
                    // A refused invite ends quietly (`catch { return; }`); a refused DM or
                    // message shows the error modal (`showDmActionErrorModal`).
                    if !matches!(sending.step, ToCommunityStep::Creating(_)) {
                        self.error = Some(InviteError::SendFailed);
                    }
                } else if self.leaving.remove(id).is_some() {
                    self.error = Some(InviteError::LeaveFailed);
                } else if self.creating_guild == Some(*id) {
                    self.creating_guild = None;
                    let importing = self.importing.take().is_some();
                    self.seen_created.clear();
                    if let Some(add_guild) = self.add_guild.as_mut() {
                        if importing {
                            add_guild.import.outcome = Some(import_failure(error));
                        } else {
                            add_guild.error = Some(create_error(error));
                        }
                    }
                } else if let Some(create) = self.create.as_mut()
                    && let Some(recipient) = create.recipient_of_request(*id)
                {
                    create.sending.remove(&recipient);
                    tracing::debug!(%error, "sending an invite link failed");
                    self.error = Some(InviteError::SendFailed);
                } else if let Some(create) = self.create.as_mut()
                    && create.creating == Some(*id)
                {
                    // The original leaves the modal without a link.
                    create.creating = None;
                    tracing::debug!(%error, "creating an invite failed");
                } else if let Some(code) = self.fetching.remove(id) {
                    self.cache
                        .insert(code.clone(), InviteState::Failed(error.clone()));
                    if self.accept_after_fetch.remove(&code) {
                        self.failed(&code, None, error, ctx);
                    }
                } else if let Some(code) = self.accepting.remove(id) {
                    let invite = match self.cache.get(&code) {
                        Some(InviteState::Resolved(invite)) => Some(invite.clone()),
                        _ => None,
                    };
                    self.failed(&code, invite.as_deref(), error, ctx);
                }
            }
            _ => {}
        }
    }

    fn on_action(&mut self, action: &InviteAction, ctx: &InviteCtx<'_>, effects: &mut Effects<'_>) {
        match action {
            InviteAction::Resolve(code) => self.resolve(code, effects),
            InviteAction::OpenModal(code) => self.open_modal(code.clone(), effects),
            InviteAction::Accept(code) => self.accept(code, ctx, effects),
            InviteAction::Close => {
                // The error modal sits over the accept modal, which sits over the invite
                // modal: they close in that order.
                if self.error.take().is_none() {
                    if self.modal.is_some() {
                        self.modal = None;
                    } else {
                        self.create = None;
                    }
                }
            }
            InviteAction::Create { channel_id } => self.open_create(*channel_id, ctx, effects),
            InviteAction::Configure(settings) => {
                if let Some(create) = self.create.as_mut()
                    && !create.unavailable
                {
                    create.settings = clamp_settings(*settings);
                    create.request(effects);
                }
            }
            InviteAction::SendToFriend { user_id } => self.send_to(*user_id, ctx, effects),
            InviteAction::ToCommunity {
                channel_id,
                user_id,
            } => self.send_community_invite(*channel_id, *user_id, ctx, effects),
            InviteAction::Copy => {
                if let Some(link) = self
                    .create
                    .as_ref()
                    .and_then(|create| create.link(ctx.session.endpoints.as_ref()))
                {
                    effects.push(Effect::Clipboard(ClipboardWrite::Text(link)));
                }
            }
        }
    }

    /// "Invite people" / "Invite members": the modal, and its default invite.
    fn open_create(
        &mut self,
        channel_id: Snowflake,
        ctx: &InviteCtx<'_>,
        effects: &mut Effects<'_>,
    ) {
        let me = ctx.session.user().map(|user| user.id);
        let available = can_invite_with(ctx.guilds, ctx.channels, me, channel_id);
        let mut create = CreateInvite {
            channel_id,
            settings: InviteSettings::default(),
            invite: None,
            unavailable: !available,
            creating: None,
            sending: HashMap::new(),
            sent: BTreeSet::new(),
        };
        if available {
            create.request(effects);
        }
        self.create = Some(create);
    }

    /// "Invite" next to a recipient: the link goes to the group DM `recipient` names, or to
    /// the DM with the user `recipient`, opened first when there is none
    /// (`useSendLinkToRecipients`).
    fn send_to(&mut self, recipient: Snowflake, ctx: &InviteCtx<'_>, effects: &mut Effects<'_>) {
        let endpoints = ctx.session.endpoints.as_ref();
        let Some(create) = self.create.as_mut() else {
            return;
        };
        let Some(link) = create.link(endpoints) else {
            return;
        };
        if create.sending.contains_key(&recipient) || create.sent.contains(&recipient) {
            return;
        }
        let group = ctx
            .channels
            .by_id
            .get(&recipient)
            .filter(|channel| channel.r#type == ChannelType::GroupDm)
            .map(|channel| channel.id);
        match group.or_else(|| existing_dm(ctx.channels, recipient)) {
            Some(channel_id) => {
                self.sequence = self.sequence.wrapping_add(1);
                let sending = send_link(create, channel_id, link, self.sequence, effects);
                create.sending.insert(recipient, sending);
            }
            None => {
                let id = effects.api(ApiRequest::OpenDm {
                    recipient_id: recipient,
                });
                create.sending.insert(recipient, Sending::OpeningDm(id));
            }
        }
    }

    /// A DM opened for an invite link: the link goes there now.
    fn dm_opened(&mut self, channel: &Channel, ctx: &InviteCtx<'_>, effects: &mut Effects<'_>) {
        let Some(create) = self.create.as_mut() else {
            return;
        };
        let Some(user) = channel
            .recipients
            .first()
            .filter(|_| channel.r#type == ChannelType::Dm)
            .map(|user| user.id)
        else {
            return;
        };
        if !matches!(create.sending.get(&user), Some(Sending::OpeningDm(_))) {
            return;
        }
        let Some(link) = create.link(ctx.session.endpoints.as_ref()) else {
            create.sending.remove(&user);
            return;
        };
        self.sequence = self.sequence.wrapping_add(1);
        let sending = send_link(create, channel.id, link, self.sequence, effects);
        create.sending.insert(user, sending);
    }

    fn on_add_guild(
        &mut self,
        action: &AddGuildAction,
        ctx: &InviteCtx<'_>,
        effects: &mut Effects<'_>,
    ) {
        if let AddGuildAction::Open(step) = action {
            self.add_guild = Some(AddGuild {
                step: *step,
                ..AddGuild::default()
            });
            return;
        }
        if matches!(action, AddGuildAction::Close) {
            self.add_guild = None;
            return;
        }
        let Some(add_guild) = self.add_guild.as_mut() else {
            return;
        };
        match action {
            AddGuildAction::Open(_) | AddGuildAction::Close => {}
            // The import's views go back one at a time (the original's `setStep`), keeping
            // the link.
            AddGuildAction::Back
                if add_guild.step == AddGuildStep::Import
                    && (add_guild.import.plan.is_some() || add_guild.import.paste.is_some()) =>
            {
                if self.creating_guild.is_some() || self.verifying.is_some() {
                    return;
                }
                let import = &mut add_guild.import;
                import.outcome = None;
                if import.plan.take().is_none() {
                    import.paste = None;
                }
                add_guild.error = None;
            }
            // The forms are left: what they held goes with them.
            AddGuildAction::Back => {
                if add_guild.step == AddGuildStep::Import
                    && (self.creating_guild.is_some() || self.verifying.is_some())
                {
                    return;
                }
                *add_guild = AddGuild::default();
            }
            AddGuildAction::SetName(name) => {
                add_guild.name = name.chars().take(GUILD_NAME_MAX_CHARS).collect();
                add_guild.error = None;
            }
            AddGuildAction::SetIcon(Some(file)) => match check_group_icon(file) {
                Ok(()) => {
                    add_guild.icon = Some(file.clone());
                    add_guild.icon_error = None;
                }
                Err(refusal) => add_guild.icon_error = Some(refusal),
            },
            AddGuildAction::SetIcon(None) => {
                add_guild.icon = None;
                add_guild.icon_error = None;
            }
            AddGuildAction::Create => {
                if add_guild.name.trim().is_empty()
                    || self.creating_guild.is_some()
                    || self.verifying.is_some()
                {
                    return;
                }
                add_guild.error = None;
                let template = if add_guild.step == AddGuildStep::Import {
                    // Only from the preview, and only once per outcome: a refusal or a
                    // partial community is read before anything is sent again.
                    let Some(plan) = add_guild.import.plan.as_ref() else {
                        return;
                    };
                    if add_guild.import.outcome.is_some() {
                        return;
                    }
                    self.importing = Some((plan.expected_channels(), plan.expected_roles()));
                    self.seen_created.clear();
                    Some(Box::new(plan.request_for(add_guild.import.strip_powers)))
                } else {
                    None
                };
                self.creating_guild = Some(effects.api(ApiRequest::CreateGuild {
                    name: add_guild.name.clone(),
                    icon: add_guild.icon.clone(),
                    template,
                }));
            }
            AddGuildAction::SetTemplateLink(link) => {
                let import = &mut add_guild.import;
                import.link = link
                    .chars()
                    .take(crate::template_import::LINK_MAX_CHARS)
                    .collect();
                import.link_error = None;
            }
            AddGuildAction::FetchTemplate => {
                let import = &mut add_guild.import;
                if import.fetching.is_some() || import.plan.is_some() || import.paste.is_some() {
                    return;
                }
                // The link is checked first: nothing leaves for one that is not a template
                // link or code.
                let Some(code) = parse_template_link(&import.link) else {
                    import.link_error = Some(invalid_link_text());
                    return;
                };
                if self.template_cooling.is_some() {
                    import.link_error = Some(
                        fetch_error_text(TemplateFetchError::RateLimited {
                            retry_after_secs: None,
                        })
                        .0,
                    );
                    return;
                }
                import.link_error = None;
                import.fetching = Some(code.clone());
                effects.api(ApiRequest::FetchTemplate { code });
            }
            AddGuildAction::SetTemplateDocument(text) => {
                if let Some(paste) = add_guild.import.paste.as_mut() {
                    paste.text = truncate_bytes(text, crate::template_import::PASTE_MAX_BYTES);
                    paste.chars = paste.text.chars().count();
                    paste.error = None;
                }
            }
            AddGuildAction::ReadTemplateDocument => {
                let import = &mut add_guild.import;
                let Some(paste) = import.paste.as_mut() else {
                    return;
                };
                match TemplateDocument::parse(paste.text.trim().as_bytes()) {
                    Ok(document) => {
                        let plan = plan(&document);
                        add_guild.name = plan.community_name.clone();
                        import.plan = Some(Box::new(plan));
                        import.strip_powers = true;
                        import.outcome = None;
                    }
                    Err(DocumentError::NotJson) => {
                        paste.error = Some(
                            "Invalid JSON. Paste the full response from the link above.".to_owned(),
                        );
                    }
                    Err(DocumentError::NotATemplate | DocumentError::TooLarge) => {
                        paste.error = Some(
                            "This doesn't look like a valid template response. Make sure you \
                             copied the entire JSON document."
                                .to_owned(),
                        );
                    }
                }
            }
            AddGuildAction::OpenTemplateDocument => {
                if let Some(paste) = &add_guild.import.paste
                    && let Ok(url) = url::Url::parse(&template_document_url(&paste.code))
                {
                    effects.push(Effect::OpenUrl(url));
                }
            }
            AddGuildAction::SetStripPowers(on) => add_guild.import.strip_powers = *on,
            AddGuildAction::OpenCreated => {
                if let Some(ImportOutcome::Partial {
                    guild_id,
                    channel_id,
                    ..
                }) = add_guild.import.outcome
                {
                    self.add_guild = None;
                    self.follow_ups.push(Destination::Guild {
                        guild_id,
                        channel_id,
                    });
                }
            }
            AddGuildAction::SetInviteLink(link) => {
                add_guild.invite_link = link.chars().take(INVITE_LINK_MAX_CHARS).collect();
            }
            AddGuildAction::Join => {
                let text = add_guild.invite_link.trim();
                let code = ctx
                    .session
                    .endpoints
                    .as_ref()
                    .and_then(|endpoints| link_code(text, endpoints))
                    .unwrap_or_else(|| text.to_owned());
                if code.is_empty() || add_guild.joining.is_some() {
                    return;
                }
                add_guild.joining = Some(code.clone());
                self.accept(&code, ctx, effects);
            }
        }
    }

    /// The answer to `POST /guilds`: the modal closes, and the guild opens on its system
    /// channel once its `GUILD_CREATE` is in (`GuildCreateForm.tsx`).
    fn guild_created(&mut self, guild: &Guild, ctx: &InviteCtx<'_>, effects: &mut Effects<'_>) {
        if self.creating_guild.take().is_none() {
            return;
        }
        // From a template: the modal stays until the community's `GUILD_CREATE` shows that
        // it holds what the preview listed.
        if let Some(expected) = self.importing.take() {
            let seen = self
                .seen_created
                .iter()
                .rev()
                .find(|(id, ..)| *id == guild.id)
                .map(|(_, channels, roles)| (*channels, *roles))
                .or_else(|| {
                    ctx.guilds
                        .by_id
                        .get(&guild.id)
                        .map(|record| (record.channels.len(), record.roles.len()))
                });
            self.seen_created.clear();
            // Not seen yet: wait for it, at most `VERIFY_WAIT` (no timer when it is in).
            let deadline = match seen {
                Some(_) => None,
                None => Some(effects.schedule(VERIFY_WAIT)),
            };
            let verifying = |deadline| Verifying {
                guild_id: guild.id,
                channel_id: guild.system_channel_id,
                expected,
                deadline,
            };
            match (seen, deadline) {
                (Some(actual), _) => self.verify_created(verifying(None), actual),
                (None, deadline) => self.verifying = Some(verifying(deadline)),
            }
            return;
        }
        self.add_guild = None;
        if ctx.guilds.by_id.contains_key(&guild.id) {
            self.select_created = None;
            self.follow_ups.push(Destination::Guild {
                guild_id: guild.id,
                channel_id: guild.system_channel_id,
            });
        } else {
            self.select_created = Some((guild.id, guild.system_channel_id));
        }
    }

    /// A community made from a template with `actual` channels and roles: opened when it
    /// holds what was planned, else the modal says what it holds.
    fn verify_created(&mut self, verifying: Verifying, actual: (usize, usize)) {
        self.verifying = None;
        let (expected_channels, expected_roles) = verifying.expected;
        if actual.0 >= expected_channels && actual.1 >= expected_roles {
            self.close_import();
            self.follow_ups.push(Destination::Guild {
                guild_id: verifying.guild_id,
                channel_id: verifying.channel_id,
            });
            return;
        }
        tracing::warn!(
            channels = actual.0,
            expected_channels,
            roles = actual.1,
            expected_roles,
            "a community made from a template holds less than planned"
        );
        match self
            .add_guild
            .as_mut()
            .filter(|add_guild| add_guild.awaits_import())
        {
            Some(add_guild) => {
                add_guild.import.outcome = Some(ImportOutcome::Partial {
                    guild_id: verifying.guild_id,
                    channel_id: verifying.channel_id,
                    channels: (actual.0, expected_channels),
                    roles: (actual.1, expected_roles),
                });
            }
            None => self.follow_ups.push(Destination::Guild {
                guild_id: verifying.guild_id,
                channel_id: verifying.channel_id,
            }),
        }
    }

    /// The check waited [`VERIFY_WAIT`] for the community to arrive: it opens all the same,
    /// with a toast that says it was not checked.
    fn verify_timed_out(&mut self, verifying: Verifying) {
        self.verifying = None;
        tracing::warn!("a community made from a template did not arrive in time to be checked");
        self.close_import();
        self.toast = Some(VERIFY_TIMED_OUT.to_owned());
        self.follow_ups.push(Destination::Guild {
            guild_id: verifying.guild_id,
            channel_id: verifying.channel_id,
        });
    }

    /// Closes the modal when it is still the import that made the community; a view the
    /// user opened since is left alone.
    fn close_import(&mut self) {
        if self.add_guild.as_ref().is_some_and(AddGuild::awaits_import) {
            self.add_guild = None;
        }
    }

    /// The answer to a template lookup: the preview, the paste fallback, or why not.
    fn template_fetched(
        &mut self,
        code: &TemplateCode,
        outcome: &Result<Box<TemplateDocument>, TemplateFetchError>,
        effects: &mut Effects<'_>,
    ) {
        // A 429 holds every lookup for its wait, whatever became of the modal meanwhile.
        if let Err(TemplateFetchError::RateLimited { retry_after_secs }) = outcome {
            let wait = retry_after_secs
                .map_or(RATE_LIMIT_WAIT, |secs| {
                    std::time::Duration::from_secs(u64::from(secs.max(1)))
                })
                .min(RATE_LIMIT_WAIT_MAX);
            self.template_cooling = Some(effects.schedule(wait));
        }
        let Some(add_guild) = self.add_guild.as_mut() else {
            return;
        };
        let import = &mut add_guild.import;
        if import.fetching.as_ref() != Some(code) {
            return;
        }
        import.fetching = None;
        match outcome {
            Ok(document) => {
                let plan = plan(document);
                add_guild.name = plan.community_name.clone();
                import.plan = Some(Box::new(plan));
                import.strip_powers = true;
                import.outcome = None;
            }
            Err(error) => {
                tracing::debug!(%error, "the template lookup failed");
                let (text, paste) = fetch_error_text(*error);
                if paste {
                    import.paste = Some(PasteFallback {
                        code: code.clone(),
                        text: String::new(),
                        chars: 0,
                        error: None,
                        direct_failed: true,
                    });
                } else {
                    import.link_error = Some(text);
                }
            }
        }
    }

    /// "Leave community": asks first (no Shift bypass), then `DELETE
    /// /users/@me/guilds/{id}`, never with `delete_messages` (spec §13). Not for the owner,
    /// nor for a guild the user is not in.
    fn leave(
        &mut self,
        guild_id: Snowflake,
        confirmed: bool,
        ctx: &InviteCtx<'_>,
        confirm: &mut Option<Confirm>,
        effects: &mut Effects<'_>,
    ) {
        let me = ctx.session.user().map(|user| user.id);
        if !can_leave_with(ctx.guilds, me, guild_id) {
            return;
        }
        if !confirmed {
            *confirm = Some(Confirm::LeaveGuild { guild_id });
            return;
        }
        if matches!(confirm, Some(Confirm::LeaveGuild { guild_id: asked }) if *asked == guild_id) {
            *confirm = None;
        }
        if self.leaving.values().any(|leaving| *leaving == guild_id) {
            return;
        }
        let id = effects.api(ApiRequest::LeaveGuild {
            guild_id,
            delete_messages: false,
        });
        self.leaving.insert(id, guild_id);
    }

    /// `GET /invites/{code}`, once per code.
    fn resolve(&mut self, code: &str, effects: &mut Effects<'_>) {
        if code.is_empty() || self.cache.contains_key(code) {
            return;
        }
        self.cache.insert(code.to_owned(), InviteState::Loading);
        let id = effects.api(ApiRequest::FetchInvite {
            code: code.to_owned(),
        });
        self.fetching.insert(id, code.to_owned());
    }

    /// `openAcceptModal`: the modal, and the invite fetched if it is not known.
    fn open_modal(&mut self, code: String, effects: &mut Effects<'_>) {
        self.resolve(&code, effects);
        self.error = None;
        self.modal = Some(InviteModal { code });
    }

    fn accept(&mut self, code: &str, ctx: &InviteCtx<'_>, effects: &mut Effects<'_>) {
        if code.is_empty()
            || self.accepting.values().any(|asked| asked == code)
            || self.accept_after_fetch.contains(code)
        {
            return;
        }
        match self.cache.get(code) {
            Some(InviteState::Resolved(invite)) => {
                let invite = invite.clone();
                self.accept_resolved(code, &invite, ctx, effects);
            }
            Some(InviteState::Loading) => {
                self.accept_after_fetch.insert(code.to_owned());
            }
            // Not known, or known to have failed: asked for (again) first.
            Some(InviteState::Failed(_)) | None => {
                self.cache.remove(code);
                self.resolve(code, effects);
                self.accept_after_fetch.insert(code.to_owned());
            }
        }
    }

    /// The rest of `acceptAndTransitionToChannel`, the invite in hand.
    fn accept_resolved(
        &mut self,
        code: &str,
        invite: &InviteResponse,
        ctx: &InviteCtx<'_>,
        effects: &mut Effects<'_>,
    ) {
        match (invite.r#type, &invite.guild) {
            (InviteType::GroupDm, _) => self.post_accept(code, effects),
            (InviteType::Guild, Some(guild)) => {
                if ctx.guilds.by_id.contains_key(&guild.id) {
                    self.follow_ups.push(Destination::Guild {
                        guild_id: guild.id,
                        channel_id: target_channel(invite),
                    });
                    self.close_modal_of(code);
                } else {
                    // Visits enabled or not: this client joins (spec §17 Q11).
                    self.post_accept(code, effects);
                }
            }
            _ => tracing::debug!(
                code,
                "not accepting an invite that is neither a guild's nor a group DM's"
            ),
        }
    }

    fn post_accept(&mut self, code: &str, effects: &mut Effects<'_>) {
        let id = effects.api(ApiRequest::AcceptInvite {
            code: code.to_owned(),
        });
        self.accepting.insert(id, code.to_owned());
    }

    /// The server accepted: open what the invite leads to, and close its modal.
    fn joined(&mut self, code: &str, invite: &InviteResponse) {
        let destination = match (invite.r#type, &invite.guild) {
            (InviteType::GroupDm, _) => Some(Destination::Dm(invite.channel.id)),
            (_, Some(guild)) => Some(Destination::Guild {
                guild_id: guild.id,
                channel_id: target_channel(invite),
            }),
            _ => None,
        };
        self.cache.insert(
            code.to_owned(),
            InviteState::Resolved(Box::new(invite.clone())),
        );
        self.follow_ups.extend(destination);
        self.close_modal_of(code);
    }

    fn close_modal_of(&mut self, code: &str) {
        if self.modal.as_ref().is_some_and(|modal| modal.code == code) {
            self.modal = None;
        }
        // "Join community" closes once the invite it took is joined.
        if self
            .add_guild
            .as_ref()
            .is_some_and(|add_guild| add_guild.joining.as_deref() == Some(code))
        {
            self.add_guild = None;
        }
    }

    /// `removeInviteIfMissing` and `showGuildInviteAcceptFailure`.
    fn failed(
        &mut self,
        code: &str,
        invite: Option<&InviteResponse>,
        error: &CoreError,
        ctx: &InviteCtx<'_>,
    ) {
        let (status, error_code) = match error {
            CoreError::Http { status, code, .. } => (Some(*status), code.as_deref()),
            // Never an invite's: only personal name banner requests report it.
            CoreError::Unavailable { code, .. } => (Some(503), code.as_deref()),
            CoreError::RateLimited { .. } => (Some(429), None),
            // Never an invite's: only a community settings save reports it.
            CoreError::Invalid { .. } => (Some(400), Some(errors::INVALID_FORM_BODY)),
            CoreError::CaptchaRequired { .. } | CoreError::IpAuthorizationRequired => {
                (Some(400), None)
            }
            CoreError::Unauthorized
            | CoreError::Network(_)
            | CoreError::Decode(_)
            | CoreError::Other(_) => (None, None),
        };
        if status == Some(404) || error_code == Some(errors::UNKNOWN_INVITE) {
            self.cache
                .insert(code.to_owned(), InviteState::Failed(error.clone()));
        }
        let raid = invite
            .and_then(|invite| invite.guild.as_ref())
            .is_some_and(|guild| {
                guild
                    .features
                    .iter()
                    .any(|feature| feature == FEATURE_RAID_DETECTED)
            });
        let shown = match error_code {
            Some(errors::INVITES_DISABLED) => Some(InviteError::InvitesDisabled { raid }),
            Some(errors::FEATURE_TEMPORARILY_DISABLED) if status == Some(403) => {
                Some(InviteError::FeatureDisabled)
            }
            Some(errors::MAX_GUILD_MEMBERS) => Some(InviteError::AtCapacity),
            Some(errors::MAX_GUILDS) => Some(InviteError::TooManyCommunities {
                max: max_guilds(ctx.session),
            }),
            Some(errors::TEMPORARY_INVITE_REQUIRES_PRESENCE) => Some(InviteError::GatewayRequired),
            Some(GUILD_VISIT_AGE_RESTRICTED) => Some(InviteError::AdultsOnly),
            Some(errors::USER_BANNED_FROM_GUILD) => Some(InviteError::Banned),
            Some(errors::USER_IP_BANNED_FROM_GUILD) => Some(InviteError::IpBanned),
            Some(ACCOUNT_LIMITED) => Some(InviteError::Failed),
            _ if status.is_some_and(|status| status >= 400) => Some(InviteError::Failed),
            // No answer at all: the original shows nothing.
            _ => None,
        };
        tracing::debug!(code, %error, "accepting an invite failed");
        if let Some(add_guild) = self.add_guild.as_mut()
            && add_guild.joining.as_deref() == Some(code)
        {
            add_guild.joining = None;
        }
        if shown.is_some() {
            self.error = shown;
        }
    }

    /// The selections the last event calls for, as events for [`App::apply`] to apply after
    /// it.
    pub(crate) fn take_follow_ups(&mut self) -> Vec<CoreEvent> {
        self.follow_ups
            .drain(..)
            .flat_map(|destination| match destination {
                Destination::Guild {
                    guild_id,
                    channel_id,
                } => std::iter::once(CoreEvent::User(UserAction::SelectGuild(Some(guild_id))))
                    .chain(
                        channel_id
                            .map(|channel| CoreEvent::User(UserAction::SelectChannel(channel))),
                    )
                    .collect::<Vec<_>>(),
                Destination::Dm(channel_id) => vec![
                    CoreEvent::User(UserAction::SelectGuild(None)),
                    CoreEvent::User(UserAction::SelectChannel(channel_id)),
                ],
                Destination::Left(guild_id) => {
                    vec![CoreEvent::Gateway(GatewayEvent::GuildDelete {
                        id: guild_id,
                        unavailable: false,
                    })]
                }
            })
            .collect()
    }

    /// Forgets everything, when the account logs out.
    pub(crate) fn clear(&mut self) {
        *self = Self::default();
    }

    /// "Invite to community": creates an invite to `channel_id` (the server's defaults, as
    /// `InviteCommands.create(channelId)`); one at a time per user and channel
    /// (`InviteToCommunityGuard`).
    fn send_community_invite(
        &mut self,
        channel_id: Snowflake,
        user_id: Snowflake,
        ctx: &InviteCtx<'_>,
        effects: &mut Effects<'_>,
    ) {
        let me = ctx.session.user().map(|user| user.id);
        if !can_invite_with(ctx.guilds, ctx.channels, me, channel_id)
            || self
                .to_community
                .iter()
                .any(|sending| sending.channel_id == channel_id && sending.user_id == user_id)
        {
            return;
        }
        let Some(guild_name) = ctx
            .channels
            .by_id
            .get(&channel_id)
            .and_then(|channel| channel.guild_id)
            .and_then(|guild_id| ctx.guilds.by_id.get(&guild_id))
            .map(|record| record.guild.name.clone())
        else {
            return;
        };
        let id = effects.api(ApiRequest::CreateChannelInvite {
            channel_id,
            request: ChannelInviteCreate::default(),
        });
        self.to_community.push(ToCommunity {
            channel_id,
            user_id,
            guild_name,
            step: ToCommunityStep::Creating(id),
        });
    }

    /// An invite was created: the ones "Invite to community" waits for go to the DM, which
    /// is opened first when there is none.
    fn community_invite_created(
        &mut self,
        channel_id: Snowflake,
        link: Option<String>,
        ctx: &InviteCtx<'_>,
        effects: &mut Effects<'_>,
    ) {
        let waiting: Vec<usize> = self
            .to_community
            .iter()
            .enumerate()
            .filter(|(_, sending)| {
                sending.channel_id == channel_id
                    && matches!(sending.step, ToCommunityStep::Creating(_))
            })
            .map(|(at, _)| at)
            .collect();
        for at in waiting.into_iter().rev() {
            let Some(link) = link.clone() else {
                self.to_community.remove(at);
                continue;
            };
            let user_id = self.to_community[at].user_id;
            let step = match existing_dm(ctx.channels, user_id) {
                Some(dm) => {
                    self.sequence = self.sequence.wrapping_add(1);
                    send_community_link(dm, link, self.sequence, effects)
                }
                None => ToCommunityStep::OpeningDm {
                    id: effects.api(ApiRequest::OpenDm {
                        recipient_id: user_id,
                    }),
                    link,
                },
            };
            self.to_community[at].step = step;
        }
    }

    /// A DM opened for "Invite to community": the link goes there now.
    fn community_dm_opened(&mut self, channel: &Channel, effects: &mut Effects<'_>) {
        if channel.r#type != ChannelType::Dm {
            return;
        }
        for at in 0..self.to_community.len() {
            let sending = &self.to_community[at];
            let ToCommunityStep::OpeningDm { link, .. } = &sending.step else {
                continue;
            };
            if !channel
                .recipients
                .iter()
                .any(|user| user.id == sending.user_id)
            {
                continue;
            }
            let link = link.clone();
            self.sequence = self.sequence.wrapping_add(1);
            self.to_community[at].step =
                send_community_link(channel.id, link, self.sequence, effects);
        }
    }

    /// A link of "Invite to community" was sent: "Invite sent for {guildName}".
    fn community_sent(&mut self, nonce: &str) {
        if let Some(at) = self.to_community.iter().position(|sending| {
            matches!(&sending.step, ToCommunityStep::Sending { nonce: sent, .. } if sent == nonce)
        }) {
            let sending = self.to_community.remove(at);
            self.toast = Some(format!("{INVITE_SENT_FOR} {}", sending.guild_name));
        }
    }
}

impl ToCommunity {
    /// Whether the request `id` is this send's current one.
    fn waits_on(&self, id: EffectId) -> bool {
        match &self.step {
            ToCommunityStep::Creating(asked)
            | ToCommunityStep::OpeningDm { id: asked, .. }
            | ToCommunityStep::Sending { id: asked, .. } => *asked == id,
        }
    }
}

/// `POST /channels/{id}/messages` with an "Invite to community" link; its nonce is unique
/// to this client's invite sends.
fn send_community_link(
    channel_id: Snowflake,
    link: String,
    sequence: u64,
    effects: &mut Effects<'_>,
) -> ToCommunityStep {
    let nonce = format!("c{sequence}");
    let id = effects.api(ApiRequest::SendMessage {
        channel_id,
        content: link,
        nonce: nonce.clone(),
    });
    ToCommunityStep::Sending { id, nonce }
}

impl CreateInvite {
    /// `POST /channels/{id}/invites` with the current settings.
    fn request(&mut self, effects: &mut Effects<'_>) {
        let InviteSettings {
            max_age,
            max_uses,
            temporary,
        } = self.settings;
        self.creating = Some(effects.api(ApiRequest::CreateChannelInvite {
            channel_id: self.channel_id,
            request: ChannelInviteCreate {
                max_age,
                max_uses,
                temporary,
                unique: false,
            },
        }));
    }

    /// The link shown: `{endpoints.invite}/{code}`.
    fn link(&self, endpoints: Option<&Endpoints>) -> Option<String> {
        let invite = self.invite.as_ref()?;
        Some(invite_url(endpoints?, &invite.invite.code))
    }

    /// The recipient whose link was sent with `nonce`.
    fn recipient_of_nonce(&self, nonce: &str) -> Option<Snowflake> {
        self.sending
            .iter()
            .find_map(|(recipient, sending)| match sending {
                Sending::Message { nonce: sent, .. } if sent == nonce => Some(*recipient),
                _ => None,
            })
    }

    /// The recipient a request (opening the DM, or the message) is for.
    fn recipient_of_request(&self, id: EffectId) -> Option<Snowflake> {
        self.sending
            .iter()
            .find_map(|(recipient, sending)| match sending {
                Sending::OpeningDm(asked) | Sending::Message { id: asked, .. } if *asked == id => {
                    Some(*recipient)
                }
                _ => None,
            })
    }
}

/// `POST /channels/{id}/messages` with the link. The nonce (at most 32 characters) is unique
/// to the invite and the send: the composer's nonces are bare numbers.
fn send_link(
    create: &CreateInvite,
    channel_id: Snowflake,
    link: String,
    sequence: u64,
    effects: &mut Effects<'_>,
) -> Sending {
    let base = create.invite.as_ref().map_or(0, |invite| {
        u64::try_from(invite.created_at.unix_millis()).unwrap_or(0)
    });
    let nonce = format!("i{}", base.wrapping_add(sequence));
    let id = effects.api(ApiRequest::SendMessage {
        channel_id,
        content: link,
        nonce: nonce.clone(),
    });
    Sending::Message { id, nonce }
}

/// `{endpoints.invite}/{code}` (`RuntimeConfig.inviteEndpoint`), the web app's `/invite`
/// without an invite endpoint.
#[must_use]
pub fn invite_url(endpoints: &Endpoints, code: &str) -> String {
    let base = endpoints.invite.as_deref().map_or_else(
        || format!("{}/invite", endpoints.webapp.trim_end_matches('/')),
        |invite| invite.trim_end_matches('/').to_owned(),
    );
    format!("{base}/{code}")
}

/// The settings within the server's limits (`MAX_INVITE_AGE_SECONDS`, `MAX_INVITE_USES`).
fn clamp_settings(settings: InviteSettings) -> InviteSettings {
    InviteSettings {
        max_age: settings.max_age.min(MAX_INVITE_AGE_SECONDS),
        max_uses: settings.max_uses.min(MAX_INVITE_USES),
        temporary: settings.temporary,
    }
}

/// What the create form says under the name when the server refused it.
/// How a `POST /guilds` with a template failed: refused (the server builds everything in
/// that one request, so nothing exists) or unanswered (it may exist).
fn import_failure(error: &CoreError) -> ImportOutcome {
    match error {
        CoreError::Network(_) | CoreError::Decode(_) | CoreError::Other(_) => {
            ImportOutcome::Unknown
        }
        CoreError::Http { message, .. } if !message.trim().is_empty() => {
            let mut reason = message.trim().to_owned();
            if !reason.ends_with(['.', '!', '?']) {
                reason.push('.');
            }
            ImportOutcome::Refused(reason)
        }
        CoreError::RateLimited { .. } => {
            ImportOutcome::Refused("too many requests right now.".to_owned())
        }
        _ => ImportOutcome::Refused(format!("{SOMETHING_WENT_WRONG}.")),
    }
}

/// `text` cut to at most `max` bytes, at a character boundary.
fn truncate_bytes(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_owned();
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}

fn create_error(error: &CoreError) -> String {
    match error {
        CoreError::Http { message, .. } if !message.trim().is_empty() => message.clone(),
        _ => SOMETHING_WENT_WRONG.to_owned(),
    }
}

/// `clampNumber` of the invite settings' custom inputs: what the user typed as a number of
/// seconds in `0..=MAX_INVITE_AGE_SECONDS`; anything else is 0.
#[must_use]
pub fn custom_max_age(raw: &str) -> u32 {
    clamp_number(raw, MAX_INVITE_AGE_SECONDS)
}

/// `clampNumber` of the custom "Max number of uses": `0..=MAX_INVITE_USES`.
#[must_use]
pub fn custom_max_uses(raw: &str) -> u32 {
    clamp_number(raw, MAX_INVITE_USES)
}

/// `parseInt` then clamped: a leading sign and digits count, the rest is ignored.
fn clamp_number(raw: &str, max: u32) -> u32 {
    let raw = raw.trim_start();
    let (negative, digits) = match raw.as_bytes().first() {
        Some(b'-') => (true, &raw[1..]),
        Some(b'+') => (false, &raw[1..]),
        _ => (false, raw),
    };
    let digits: String = digits.chars().take_while(char::is_ascii_digit).collect();
    if digits.is_empty() || negative {
        return 0;
    }
    digits.parse::<u64>().map_or(max, |value| {
        u32::try_from(value.min(u64::from(max))).unwrap_or(max)
    })
}

/// Whether the user may create an invite to `channel_id` (`InviteUtils.canInviteToChannel`):
/// a channel of a guild they are in, with `CREATE_INSTANT_INVITE` there. Vanity URLs are not
/// offered: the guild object of this client carries no `vanity_url_code`.
#[must_use]
pub fn can_invite(app: &App, channel_id: Snowflake) -> bool {
    can_invite_with(
        &app.guilds,
        &app.channels,
        app.session.user().map(|user| user.id),
        channel_id,
    )
}

fn can_invite_with(
    guilds: &Guilds,
    channels: &Channels,
    me: Option<Snowflake>,
    channel_id: Snowflake,
) -> bool {
    let Some(me) = me else {
        return false;
    };
    let Some(channel) = channels.by_id.get(&channel_id) else {
        return false;
    };
    let Some(guild_id) = channel.guild_id else {
        return false;
    };
    guilds.by_id.contains_key(&guild_id)
        && guilds
            .permissions_in(me, channel)
            .contains(Permissions::CREATE_INSTANT_INVITE)
}

/// Where "Invite members" of a guild invites to (`InviteUtils.getInvitableChannelId`): the
/// channel last open in it when it is a text, voice or announcement channel the user may
/// invite to, else the first such channel in the sidebar's order. `None`: nowhere.
#[must_use]
pub fn invite_channel(app: &App, guild_id: Snowflake) -> Option<Snowflake> {
    let invitable = |channel_id: Snowflake| {
        app.channels.by_id.get(&channel_id).is_some_and(|channel| {
            channel.guild_id == Some(guild_id) && is_guild_text_based(channel.r#type)
        }) && can_invite(app, channel_id)
    };
    let selected = if app.ui.selected_guild == Some(guild_id) {
        app.ui.selected_channel
    } else {
        app.ui.last_channel_per_guild.get(&Some(guild_id)).copied()
    };
    if let Some(selected) = selected
        && invitable(selected)
    {
        return Some(selected);
    }
    channel_tree(app, guild_id)
        .into_iter()
        .flat_map(|section| section.channels)
        .map(|channel| channel.id)
        .find(|channel_id| invitable(*channel_id))
}

/// `GUILD_TEXT_BASED_CHANNEL_TYPES` (`ChannelConstants.ts:23-27`).
fn is_guild_text_based(kind: ChannelType) -> bool {
    matches!(
        kind,
        ChannelType::GuildText | ChannelType::GuildVoice | ChannelType::GuildAnnouncement
    )
}

/// Whether "Leave community" is offered for `guild_id`: a guild the user is in and does not
/// own (`GuildMenuData.tsx:459`; the server refuses the owner with
/// `CANNOT_LEAVE_GUILD_AS_OWNER`).
#[must_use]
pub fn can_leave_guild(app: &App, guild_id: Snowflake) -> bool {
    can_leave_with(
        &app.guilds,
        app.session.user().map(|user| user.id),
        guild_id,
    )
}

fn can_leave_with(guilds: &Guilds, me: Option<Snowflake>, guild_id: Snowflake) -> bool {
    let (Some(me), Some(record)) = (me, guilds.by_id.get(&guild_id)) else {
        return false;
    };
    record.guild.owner_id != me
}

/// `inviteTargetChannelId`: the invite's channel, or `None` (the guild root) for a category
/// or a link channel.
fn target_channel(invite: &InviteResponse) -> Option<Snowflake> {
    (!matches!(
        invite.channel.r#type,
        ChannelType::GuildCategory | ChannelType::GuildLink
    ))
    .then_some(invite.channel.id)
}

/// The user's `max_guilds` limit, as the original's `User.maxGuilds` resolves it.
fn max_guilds(session: &Session) -> u32 {
    let Some(config) = session.limits.as_deref() else {
        return DEFAULT_MAX_GUILDS;
    };
    fluxer_proto::limits::resolve(config, "max_guilds", &session.traits(), &BTreeSet::new())
        .filter(|value| value.is_finite() && *value >= 0.0)
        .map_or(DEFAULT_MAX_GUILDS, |value| {
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "finite, non-negative and clamped to the u32 range"
            )]
            let value = value.floor().min(f64::from(u32::MAX)) as u32;
            value
        })
}

// ---------------------------------------------------------------------------------------
// Recognition (`CodeLinkUtils.ts`, `InviteUtils.ts`)
// ---------------------------------------------------------------------------------------

/// The invite codes of a message's content, in order of appearance, deduplicated, at most
/// [`MAX_CODES`] (`InviteUtils.findInvites`).
///
/// A code is 2–32 letters, digits or dashes, not followed by another, after one of the
/// instance's invite bases: the discovery document's `endpoints.invite` and the web app's
/// `{host}/invite`, with or without `http(s)://`, with an optional `/#` after the host, the
/// host and path compared without regard to case. A link wrapped in `<…>` is skipped, and
/// so is anything in a code span or block (`extractEmbeddableCodeLinkContent`). The
/// official `fluxer.app` bases of the original's non-self-hosted builds are not included:
/// their codes belong to another instance.
#[must_use]
pub fn invite_codes(content: &str, endpoints: &Endpoints) -> Vec<String> {
    let bases = invite_bases(endpoints);
    if bases.is_empty() {
        return Vec::new();
    }
    let content = without_code(content);
    let mut codes: Vec<String> = Vec::new();
    for (start, len, code) in find_codes(&content, &bases) {
        if codes.len() >= MAX_CODES {
            break;
        }
        if wrapped_in_angle_brackets(&content, start, len) {
            continue;
        }
        if !codes.contains(&code) {
            codes.push(code);
        }
    }
    codes
}

/// The code of an invite link the user clicked (`InviteUtils.findInvite`), or `None` when
/// `url` is not one.
#[must_use]
pub fn link_code(url: &str, endpoints: &Endpoints) -> Option<String> {
    invite_codes(url, endpoints).into_iter().next()
}

/// The code of `url` when it is, as a whole, an invite link of the instance of `endpoints`
/// (multi-instance plan, Task 27; spec §7, §11): its origin (scheme, host and port) is the
/// invite host's or the web app's, and its path (or, after a bare `/`, its `#` fragment) is
/// that base's path, `/` and a code of 2–32 letters, digits or dashes, then nothing but an
/// optional `/`. The path is compared without regard to case; the query is ignored. Unlike
/// [`link_code`], which finds an invite anywhere in the text as the original does, this is
/// anchored: it decides which instance a link goes to, so nothing else may look like one.
#[must_use]
pub fn instance_invite_code(url: &url::Url, endpoints: &Endpoints) -> Option<String> {
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return None;
    }
    let path = match url.fragment() {
        Some(fragment) if url.path() == "/" && fragment.starts_with('/') => fragment,
        _ => url.path(),
    };
    let webapp_invite = format!("{}/invite", endpoints.webapp.trim_end_matches('/'));
    [endpoints.invite.as_deref(), Some(webapp_invite.as_str())]
        .into_iter()
        .flatten()
        .filter_map(|base| url::Url::parse(base.trim()).ok())
        .filter(|base| base.origin() == url.origin())
        .find_map(|base| {
            let prefix = base.path().trim_end_matches('/');
            let rest = path
                .get(..prefix.len())
                .filter(|head| head.eq_ignore_ascii_case(prefix))
                .map(|_| &path[prefix.len()..])?;
            let code = rest.strip_prefix('/')?;
            let code = code.strip_suffix('/').unwrap_or(code);
            ((2..=32).contains(&code.len())
                && code
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-'))
            .then(|| code.to_owned())
        })
}

/// The `(host, path)` bases, longest first (`createPattern`).
fn invite_bases(endpoints: &Endpoints) -> Vec<(String, String)> {
    let mut bases: Vec<String> = Vec::new();
    let mut add = |base: Option<String>| {
        if let Some(base) = base
            && !base.is_empty()
            && !bases.iter().any(|known| known.eq_ignore_ascii_case(&base))
        {
            bases.push(base);
        }
    };
    add(endpoints.invite.as_deref().and_then(normalise_base));
    add(url::Url::parse(&endpoints.webapp)
        .ok()
        .and_then(|url| url.host_str().map(|host| host_with_port(host, url.port())))
        .map(|host| format!("{host}/invite")));
    bases.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
    bases
        .into_iter()
        .map(|base| match base.find('/') {
            Some(slash) => (base[..slash].to_owned(), base[slash..].to_owned()),
            None => (base, String::new()),
        })
        .collect()
}

fn host_with_port(host: &str, port: Option<u16>) -> String {
    match port {
        Some(port) => format!("{host}:{port}"),
        None => host.to_owned(),
    }
}

/// `normalizeUrlBase`: the host plus the path without trailing slashes.
fn normalise_base(base: &str) -> Option<String> {
    let trimmed = base.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(url) = url::Url::parse(trimmed) {
        let host = url.host_str()?;
        let path = url.path().trim_end_matches('/');
        return Some(format!("{}{path}", host_with_port(host, url.port())));
    }
    let rest = ["https://", "http://"]
        .iter()
        .find_map(|scheme| {
            trimmed
                .get(..scheme.len())
                .filter(|head| head.eq_ignore_ascii_case(scheme))
                .map(|_| &trimmed[scheme.len()..])
        })
        .unwrap_or(trimmed);
    Some(rest.to_owned())
}

/// Every match of the original's pattern
/// `(?:https?://)?(?:<host>(?:/#)?<path>)/([a-zA-Z0-9-]{2,32})(?![a-zA-Z0-9-])`, case
/// insensitive: `(start, length, code)` in byte offsets, leftmost first, each search
/// resuming after the previous match.
fn find_codes(content: &str, bases: &[(String, String)]) -> Vec<(usize, usize, String)> {
    let bytes = content.as_bytes();
    let mut found = Vec::new();
    let mut start = 0;
    while start < bytes.len() {
        if !content.is_char_boundary(start) {
            start += 1;
            continue;
        }
        let matched = ["https://", "http://", ""].iter().find_map(|scheme| {
            let after_scheme = start + eat(bytes, start, scheme.as_bytes())?;
            bases
                .iter()
                .find_map(|(host, path)| match_base(bytes, after_scheme, host, path))
        });
        match matched {
            Some((code_start, code_end)) => {
                found.push((
                    start,
                    code_end - start,
                    content[code_start..code_end].to_owned(),
                ));
                start = code_end;
            }
            None => start += 1,
        }
    }
    found
}

/// After `at`: `host`, an optional `/#`, `path`, `/`, then a code; the code's byte range.
fn match_base(bytes: &[u8], at: usize, host: &str, path: &str) -> Option<(usize, usize)> {
    let at = at + eat(bytes, at, host.as_bytes())?;
    // `(?:/#)?` is greedy, and gives way when the rest does not follow it.
    eat(bytes, at, b"/#")
        .and_then(|len| after_host(bytes, at + len, path))
        .or_else(|| after_host(bytes, at, path))
}

fn after_host(bytes: &[u8], at: usize, path: &str) -> Option<(usize, usize)> {
    let at = at + eat(bytes, at, path.as_bytes())?;
    let at = at + eat(bytes, at, b"/")?;
    let run = bytes
        .get(at..)?
        .iter()
        .take_while(|byte| byte.is_ascii_alphanumeric() || **byte == b'-')
        .count();
    (2..=32).contains(&run).then_some((at, at + run))
}

/// The length of `expected` when `bytes` has it at `at`, ignoring ASCII case.
fn eat(bytes: &[u8], at: usize, expected: &[u8]) -> Option<usize> {
    let end = at.checked_add(expected.len())?;
    let slice = bytes.get(at..end)?;
    slice
        .eq_ignore_ascii_case(expected)
        .then_some(expected.len())
}

/// `isLinkWrappedInAngleBrackets`.
fn wrapped_in_angle_brackets(content: &str, start: usize, len: usize) -> bool {
    let bytes = content.as_bytes();
    start > 0 && bytes.get(start - 1) == Some(&b'<') && bytes.get(start + len) == Some(&b'>')
}

/// The content without its code blocks and code spans, which never embed
/// (`extractEmbeddableCodeLinkContent`): each becomes a line break. A run of backticks opens
/// a span that the next run of the same length closes; an unclosed run is plain text.
fn without_code(content: &str) -> Cow<'_, str> {
    if !content.contains('`') {
        return Cow::Borrowed(content);
    }
    let mut out = String::with_capacity(content.len());
    let mut rest = content;
    while let Some(open) = rest.find('`') {
        out.push_str(&rest[..open]);
        let ticks = rest[open..]
            .bytes()
            .take_while(|byte| *byte == b'`')
            .count();
        let after_open = &rest[open + ticks..];
        if let Some(close) = find_closing(after_open, ticks) {
            out.push('\n');
            rest = &after_open[close + ticks..];
        } else {
            out.push_str(&rest[open..open + ticks]);
            rest = after_open;
        }
    }
    out.push_str(rest);
    Cow::Owned(out)
}

/// The offset of the next run of exactly `ticks` backticks in `text`.
fn find_closing(text: &str, ticks: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'`' {
            let run = bytes[at..].iter().take_while(|byte| **byte == b'`').count();
            if run == ticks {
                return Some(at);
            }
            at += run;
        } else {
            at += 1;
        }
    }
    None
}

// ---------------------------------------------------------------------------------------
// Selectors
// ---------------------------------------------------------------------------------------

/// The card of one invite code under a message (`InviteEmbed.tsx`).
#[derive(Clone, Debug, PartialEq)]
pub struct InviteCardModel {
    pub code: String,
    pub card: InviteCard,
}

/// What an invite card shows.
#[derive(Clone, Debug, PartialEq)]
pub enum InviteCard {
    /// Not answered yet, or not asked for: the UI sends [`InviteAction::Resolve`] for a
    /// card it shows (asked once per code, whatever it sends).
    Loading,
    /// [`UNKNOWN_INVITE_TITLE`], [`UNKNOWN_INVITE_HELP`] and a disabled
    /// [`UNKNOWN_INVITE_BUTTON`]: the invite failed to resolve, or is neither a guild's nor a
    /// group DM's.
    Unknown,
    Guild(GuildInviteCard),
    Group(GroupInviteCard),
}

/// A guild invite card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GuildInviteCard {
    pub guild_id: Snowflake,
    /// The invite's channel; the title opens it.
    pub channel_id: Snowflake,
    pub name: String,
    /// Icon and splash hashes.
    pub icon: Option<String>,
    pub splash: Option<String>,
    /// The embed splash across the top of the card (`EmbedCard`'s `splashURL`, #632) and its
    /// width and height when the server sent them (`getGuildEmbedSplashAspectRatio`).
    pub embed_splash: Option<String>,
    pub embed_splash_size: Option<(u32, u32)>,
    /// For the guild badge.
    pub features: Vec<String>,
    pub online: u32,
    pub members: u32,
    /// "{n} online".
    pub online_text: String,
    /// "{n} member" / "{n} members".
    pub members_text: String,
    /// Under the counts while invites are paused.
    pub notice: Option<String>,
    /// Sends [`InviteAction::Accept`] when enabled.
    pub button: InviteButton,
}

/// A group DM invite card.
#[derive(Clone, Debug, PartialEq)]
pub struct GroupInviteCard {
    pub channel_id: Snowflake,
    /// The group's name, its members' names, or "Unnamed group".
    pub title: String,
    /// Shown as a 48 px avatar.
    pub inviter: Option<UserPartial>,
    pub members: u32,
    pub members_text: String,
    /// Sends [`InviteAction::Accept`] when enabled.
    pub button: InviteButton,
}

/// The primary button of a card or of the accept modal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InviteButton {
    pub label: String,
    pub enabled: bool,
}

/// The invite cards of a message: one per code of its content ([`invite_codes`]), in order.
/// Empty for a message the store does not have, or before discovery.
#[must_use]
pub fn cards(app: &App, channel_id: Snowflake, message_id: Snowflake) -> Vec<InviteCardModel> {
    let Some(endpoints) = app.session.endpoints.as_ref() else {
        return Vec::new();
    };
    let Some(record) = app
        .messages
        .by_channel
        .get(&channel_id)
        .and_then(|channel| channel.items.get(&message_id))
    else {
        return Vec::new();
    };
    invite_codes(&record.message.content, endpoints)
        .into_iter()
        .map(|code| {
            let card = card(app, &code);
            InviteCardModel { code, card }
        })
        .collect()
}

fn card(app: &App, code: &str) -> InviteCard {
    let invite = match app.invites.cache.get(code) {
        None | Some(InviteState::Loading) => return InviteCard::Loading,
        Some(InviteState::Failed(_)) => return InviteCard::Unknown,
        Some(InviteState::Resolved(invite)) => invite,
    };
    match (invite.r#type, &invite.guild) {
        (InviteType::GroupDm, _) => {
            let (members, joined) = group_counts(app, invite);
            InviteCard::Group(GroupInviteCard {
                channel_id: invite.channel.id,
                title: group_title(invite),
                inviter: invite.inviter.clone(),
                members,
                members_text: members_text(members),
                button: InviteButton {
                    label: if joined { ALREADY_JOINED } else { JOIN_GROUP }.to_owned(),
                    enabled: !joined,
                },
            })
        }
        (InviteType::Guild, Some(guild)) => {
            let state = GuildActionState::of(app, invite, true);
            let label = match state.primary() {
                Primary::InvitesDisabled => INVITES_DISABLED,
                Primary::GoToCommunity => GO_TO_COMMUNITY,
                Primary::Join => JOIN_COMMUNITY,
            };
            let notice = state.disabled().then(|| {
                if state.raid {
                    format!(
                        "{PRODUCT_NAME} detected a potential raid, so new users can't join right now."
                    )
                } else {
                    CARD_PAUSED.to_owned()
                }
            });
            InviteCard::Guild(GuildInviteCard {
                guild_id: guild.id,
                channel_id: invite.channel.id,
                name: guild.name.clone(),
                icon: guild.icon.clone(),
                splash: guild.splash.clone(),
                embed_splash: guild.embed_splash.clone(),
                embed_splash_size: guild.embed_splash.as_ref().and(
                    guild
                        .embed_splash_width
                        .zip(guild.embed_splash_height)
                        .filter(|&(width, height)| width > 0 && height > 0),
                ),
                features: guild.features.clone(),
                online: state.online,
                members: state.members,
                online_text: online_text(state.online),
                members_text: members_text(state.members),
                notice,
                button: InviteButton {
                    label: label.to_owned(),
                    enabled: !state.disabled(),
                },
            })
        }
        _ => InviteCard::Unknown,
    }
}

/// The accept modal and the error modal of the accept flow.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct InviteAcceptModel {
    /// The accept modal (`InviteAcceptModal.tsx`), when open.
    pub modal: Option<AcceptModal>,
    /// The error modal of the last failed accept, over everything; closed by
    /// [`InviteAction::Close`].
    pub error: Option<InviteErrorModal>,
}

/// The accept modal.
#[derive(Clone, Debug, PartialEq)]
pub struct AcceptModal {
    pub code: String,
    pub body: AcceptBody,
    /// The accept request is out: the button shows its spinner and the close button is
    /// disabled.
    pub accepting: bool,
}

/// What the accept modal shows (`InviteHeader.tsx`).
#[derive(Clone, Debug, PartialEq)]
pub enum AcceptBody {
    Loading,
    /// [`INVITE_NOT_FOUND_TITLE`] and [`INVITE_NOT_FOUND_TEXT`].
    NotFound,
    Guild {
        /// "You've been invited to join".
        heading: String,
        guild_id: Snowflake,
        name: String,
        /// The 80 px icon, and the splash behind the card.
        icon: Option<String>,
        splash: Option<String>,
        features: Vec<String>,
        online_text: String,
        members_text: String,
        /// Why the button is disabled.
        notice: Option<String>,
        /// Sends [`InviteAction::Accept`] when enabled.
        button: InviteButton,
    },
    Group {
        /// "You've been invited to join a group DM by".
        heading: String,
        inviter: Option<UserPartial>,
        /// The group's name, its members' names, or "Unnamed group".
        title: String,
        members_text: String,
        /// Sends [`InviteAction::Accept`] when enabled.
        button: InviteButton,
    },
}

/// An accept error modal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InviteErrorModal {
    pub kind: InviteError,
    pub title: String,
    pub message: String,
}

/// The accept modal and the accept flow's error modal.
#[must_use]
pub fn invite_accept_modal(app: &App) -> InviteAcceptModel {
    let invites = &app.invites;
    let modal = invites.modal.as_ref().map(|modal| {
        let code = modal.code.clone();
        let accepting = invites.accepting.values().any(|asked| *asked == code)
            || invites.accept_after_fetch.contains(&code);
        let body = accept_body(app, &code, accepting);
        AcceptModal {
            code,
            body,
            accepting,
        }
    });
    let error = invites.error.as_ref().map(|kind| InviteErrorModal {
        kind: kind.clone(),
        title: kind.title(),
        message: kind.message(),
    });
    InviteAcceptModel { modal, error }
}

fn accept_body(app: &App, code: &str, accepting: bool) -> AcceptBody {
    let invite = match app.invites.cache.get(code) {
        None | Some(InviteState::Loading) => return AcceptBody::Loading,
        Some(InviteState::Failed(_)) => return AcceptBody::NotFound,
        Some(InviteState::Resolved(invite)) => invite,
    };
    match (invite.r#type, &invite.guild) {
        (InviteType::GroupDm, _) => {
            let (members, _) = group_counts(app, invite);
            AcceptBody::Group {
                heading: INVITED_TO_GROUP_DM.to_owned(),
                inviter: invite.inviter.clone(),
                title: group_title(invite),
                members_text: members_text(members),
                button: InviteButton {
                    label: JOIN_GROUP_DM.to_owned(),
                    enabled: !accepting,
                },
            }
        }
        (InviteType::Guild, Some(guild)) => {
            // The modal counts what the invite says (`getGuildInviteActionState({invite})`).
            let state = GuildActionState::of(app, invite, false);
            let label = match state.primary() {
                Primary::InvitesDisabled => INVITES_PAUSED,
                Primary::GoToCommunity => GO_TO_COMMUNITY,
                Primary::Join => JOIN_COMMUNITY,
            };
            let notice = state.disabled().then(|| {
                if state.raid {
                    format!(
                        "{PRODUCT_NAME} detected a potential raid in this community. Invites are \
                         paused, so new users cannot join right now."
                    )
                } else {
                    MODAL_PAUSED.to_owned()
                }
            });
            AcceptBody::Guild {
                heading: INVITED_TO_JOIN.to_owned(),
                guild_id: guild.id,
                name: guild.name.clone(),
                icon: guild.icon.clone(),
                splash: guild.splash.clone(),
                features: guild.features.clone(),
                online_text: online_text(state.online),
                members_text: members_text(state.members),
                notice,
                button: InviteButton {
                    label: label.to_owned(),
                    enabled: !accepting && !state.disabled(),
                },
            }
        }
        _ => AcceptBody::NotFound,
    }
}

/// `getGuildInviteActionState`.
struct GuildActionState {
    member: bool,
    invites_disabled: bool,
    raid: bool,
    online: u32,
    members: u32,
}

/// `GuildInvitePrimaryAction`, without `OpenVisit` (spec §17 Q11).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Primary {
    Join,
    GoToCommunity,
    InvitesDisabled,
}

impl GuildActionState {
    /// With `live_counts`, a member's card counts the guild's members as the store knows
    /// them (the card's `GuildCount`); otherwise the invite's.
    fn of(app: &App, invite: &InviteResponse, live_counts: bool) -> Self {
        let guild = invite.guild.as_ref();
        let record = guild.and_then(|guild| app.guilds.by_id.get(&guild.id));
        let has = |feature: &str| {
            guild.is_some_and(|guild| guild.features.iter().any(|known| known == feature))
        };
        let members = record
            .filter(|_| live_counts)
            .map(|record| u32::try_from(record.member_count).unwrap_or(u32::MAX))
            .filter(|count| *count > 0)
            .unwrap_or(invite.member_count);
        Self {
            member: record.is_some(),
            invites_disabled: has(FEATURE_INVITES_DISABLED),
            raid: has(FEATURE_RAID_DETECTED),
            online: invite.presence_count.unwrap_or(0),
            members,
        }
    }

    fn primary(&self) -> Primary {
        if self.disabled() {
            Primary::InvitesDisabled
        } else if self.member {
            Primary::GoToCommunity
        } else {
            Primary::Join
        }
    }

    /// `isGuildInviteActionDisabled`.
    fn disabled(&self) -> bool {
        self.invites_disabled && !self.member
    }
}

/// `getGroupDmInviteCounts`: the local group's members and the user, when the user is in
/// it; the invite's count otherwise. The flag says whether the user is in it.
fn group_counts(app: &App, invite: &InviteResponse) -> (u32, bool) {
    let Some(channel) = app.channels.by_id.get(&invite.channel.id) else {
        return (invite.member_count, false);
    };
    let mut members: BTreeSet<Snowflake> = channel.recipients.iter().map(|user| user.id).collect();
    if let Some(me) = app.session.user() {
        members.insert(me.id);
    }
    (u32::try_from(members.len()).unwrap_or(u32::MAX), true)
}

/// `getGroupDMTitle`.
fn group_title(invite: &InviteResponse) -> String {
    if let Some(name) = invite.channel.name.as_deref().map(str::trim)
        && !name.is_empty()
    {
        return name.to_owned();
    }
    let names: Vec<&str> = invite
        .channel
        .recipients
        .iter()
        .map(|recipient| recipient.username.as_str())
        .filter(|name| !name.is_empty())
        .collect();
    if names.is_empty() {
        UNNAMED_GROUP.to_owned()
    } else {
        names.join(", ")
    }
}

fn online_text(count: u32) -> String {
    format!("{} online", grouped(count))
}

fn members_text(count: u32) -> String {
    let noun = if count == 1 { "member" } else { "members" };
    format!("{} {noun}", grouped(count))
}

/// `formatNumber` in English: thousands separated by commas.
fn grouped(count: u32) -> String {
    let digits = count.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

// ---------------------------------------------------------------------------------------
// The invite modal (`InviteModal.tsx`)
// ---------------------------------------------------------------------------------------

/// The invite modal of a channel.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct InviteModalModel {
    /// The modal, when open; closed by [`InviteAction::Close`].
    pub modal: Option<CreateInviteModal>,
}

/// What the invite modal shows.
#[derive(Clone, Debug, PartialEq)]
pub enum CreateInviteModal {
    /// `InviteModalUnavailable`: the user may not invite to the channel.
    Unavailable {
        title: String,
        text: String,
    },
    Open(Box<InviteModalView>),
}

/// The invite modal of a channel the user may invite to. The view shows the friends
/// ("recipients") or, after "Edit invite link", [`InviteModalView::settings`]; which one is
/// the view's own state, as is the search text.
#[derive(Clone, Debug, PartialEq)]
pub struct InviteModalView {
    pub channel_id: Snowflake,
    pub guild_id: Snowflake,
    /// "Invite friends to {guildName}".
    pub title: String,
    /// "Recipients will be taken to", then the channel's icon and name.
    pub subtitle: String,
    pub channel_name: String,
    pub channel_type: ChannelType,
    /// While the guild has paused invites.
    pub paused_warning: Option<String>,
    /// "Search friends".
    pub search_placeholder: String,
    /// The invite is being created: a spinner instead of the list.
    pub loading: bool,
    /// The friends and group DMs to send the link to, in the original's order.
    pub recipients: Vec<InviteRecipient>,
    /// Shown without any recipient.
    pub empty_text: String,
    /// Shown when the search matches none.
    pub no_match_text: String,
    /// "Or send an invite link to a friend:".
    pub link_label: String,
    /// The link, read-only with a copy button ([`InviteAction::Copy`]); `None` before the
    /// first invite is created.
    pub link: Option<String>,
    /// "Invite link", the placeholder of the empty link.
    pub link_placeholder: String,
    /// "This invite link never expires." / "Your invite link expires in {n} …".
    pub expiry_text: String,
    /// "Edit invite link": shows the settings.
    pub edit_link: String,
    pub settings: InviteSettingsModel,
}

/// A row of the invite modal's list (`RecipientList.tsx`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InviteRecipient {
    /// What [`InviteAction::SendToFriend`] takes: the user, or the group DM's channel.
    pub id: Snowflake,
    pub kind: RecipientKind,
    /// The friend, or the first member of the group (its avatar when it has no icon).
    pub user_id: Snowflake,
    /// The DM or group DM, when there is one.
    pub channel_id: Option<Snowflake>,
    /// The friend's name or the group's.
    pub name: String,
    pub username: String,
    /// "Direct message", "Group DM", or the friend's username.
    pub secondary: String,
    /// "Invite", or a disabled "Sent".
    pub button: InviteButton,
    /// The link is on its way: the button shows its spinner.
    pub sending: bool,
}

/// What a row of the invite modal's list is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RecipientKind {
    /// A friend with a DM.
    Dm,
    GroupDm,
    /// A friend without a DM.
    Friend,
}

impl InviteRecipient {
    /// Whether the row is listed for the search text (`RecipientList`'s filter): any text
    /// with only spaces lists everything; otherwise the username, the name or the group's
    /// name contains it, without regard to case.
    #[must_use]
    pub fn matches(&self, query: &str) -> bool {
        if query.trim().is_empty() {
            return true;
        }
        let query = query.to_lowercase();
        self.username.to_lowercase().contains(&query) || self.name.to_lowercase().contains(&query)
    }
}

/// "Invite link settings".
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InviteSettingsModel {
    /// "Invite link settings".
    pub title: String,
    /// The settings of the link shown.
    pub current: InviteSettings,
    /// "Expire after".
    pub expire_label: String,
    pub expire_options: Vec<InviteOption>,
    /// The option of `current.max_age`; `None` for a custom value.
    pub expire_selected: Option<usize>,
    /// "Custom expiration (seconds)", and the text under it.
    pub custom_expiry_label: String,
    pub custom_expiry_hint: String,
    /// "Max number of uses".
    pub max_uses_label: String,
    pub max_uses_options: Vec<InviteOption>,
    /// The option of `current.max_uses`; `None` for a custom value.
    pub max_uses_selected: Option<usize>,
    /// "Custom max uses", and the text under it.
    pub custom_max_uses_label: String,
    pub custom_max_uses_hint: String,
    /// "Temporary membership", its text and state.
    pub temporary_label: String,
    pub temporary_hint: String,
    pub temporary: bool,
    /// "Cancel" (back to the friends) and "Create new link" ([`InviteAction::Configure`]).
    pub cancel: String,
    pub create: String,
}

/// An entry of the "Expire after" or "Max number of uses" list; `value` is `None` for
/// "Custom…", which shows the custom input ([`custom_max_age`], [`custom_max_uses`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InviteOption {
    pub label: String,
    pub value: Option<u32>,
}

/// The original's "Expire after" list.
const EXPIRE_OPTIONS: [(&str, Option<u32>); 8] = [
    ("Never", Some(0)),
    ("30 minutes", Some(1_800)),
    ("1 hour", Some(3_600)),
    ("6 hours", Some(21_600)),
    ("12 hours", Some(43_200)),
    ("1 day", Some(86_400)),
    ("7 days", Some(604_800)),
    (CUSTOM, None),
];

/// The original's "Max number of uses" list.
const MAX_USES_OPTIONS: [(&str, Option<u32>); 8] = [
    ("No limit", Some(0)),
    ("1 use", Some(1)),
    ("5 uses", Some(5)),
    ("10 uses", Some(10)),
    ("25 uses", Some(25)),
    ("50 uses", Some(50)),
    ("100 uses", Some(100)),
    (CUSTOM, None),
];

const CUSTOM: &str = "Custom…";

/// The invite modal of a channel ("Invite people" / "Invite members").
#[must_use]
pub fn invite_modal(app: &App) -> InviteModalModel {
    let Some(create) = app.invites.create.as_ref() else {
        return InviteModalModel::default();
    };
    let channel = app.channels.by_id.get(&create.channel_id);
    let guild = channel
        .and_then(|channel| channel.guild_id)
        .and_then(|guild_id| app.guilds.by_id.get(&guild_id));
    let (Some(channel), Some(guild), false) = (channel, guild, create.unavailable) else {
        return InviteModalModel {
            modal: Some(CreateInviteModal::Unavailable {
                title: "Invite friends".to_owned(),
                text: "There are no channels available to create an invite for.".to_owned(),
            }),
        };
    };
    let paused = guild
        .guild
        .features
        .iter()
        .any(|feature| feature == FEATURE_INVITES_DISABLED);
    let view = InviteModalView {
        channel_id: channel.id,
        guild_id: guild.guild.id,
        title: format!("Invite friends to {}", guild.guild.name),
        subtitle: "Recipients will be taken to".to_owned(),
        channel_name: channel.name.clone().unwrap_or_default(),
        channel_type: channel.r#type,
        paused_warning: paused.then(|| {
            "Invites are paused in this community by an admin. While this invite can be \
             created, it cannot be accepted until invites are re-enabled."
                .to_owned()
        }),
        search_placeholder: "Search friends".to_owned(),
        loading: create.creating.is_some(),
        recipients: recipients(app, create),
        empty_text: "No friends or direct messages yet.".to_owned(),
        no_match_text: "No friends match that.".to_owned(),
        link_label: "Or send an invite link to a friend:".to_owned(),
        link: create.link(app.session.endpoints.as_ref()),
        link_placeholder: "Invite link".to_owned(),
        expiry_text: expiry_text(create.settings.max_age),
        edit_link: "Edit invite link".to_owned(),
        settings: settings_model(create.settings),
    };
    InviteModalModel {
        modal: Some(CreateInviteModal::Open(Box::new(view))),
    }
}

/// `useRecipientItems`: the friends with a DM, by the DM list's order; the group DMs; then
/// the other friends.
fn recipients(app: &App, create: &CreateInvite) -> Vec<InviteRecipient> {
    let friends: BTreeSet<Snowflake> = app
        .social
        .relationships
        .values()
        .filter(|relationship| relationship.r#type == RelationshipType::Friend)
        .map(|relationship| relationship.id)
        .collect();
    let username = |user_id: Snowflake, fallback: Option<&UserPartial>| {
        app.users
            .get(user_id)
            .map(|user| user.username.clone())
            .or_else(|| fallback.map(|user| user.username.clone()))
            .unwrap_or_default()
    };
    let row = |id: Snowflake,
               kind: RecipientKind,
               user_id: Snowflake,
               channel_id: Option<Snowflake>,
               name: String,
               username: String| {
        let sent = create.sent.contains(&id);
        let secondary = match kind {
            RecipientKind::Dm => "Direct message".to_owned(),
            RecipientKind::GroupDm => "Group DM".to_owned(),
            RecipientKind::Friend => username.clone(),
        };
        InviteRecipient {
            id,
            kind,
            user_id,
            channel_id,
            name,
            username,
            secondary,
            button: InviteButton {
                label: if sent { "Sent" } else { "Invite" }.to_owned(),
                enabled: !sent,
            },
            sending: create.sending.contains_key(&id),
        }
    };

    let dms = dm_list(app);
    let mut listed: BTreeSet<Snowflake> = BTreeSet::new();
    let mut rows = Vec::new();
    for channel in dms
        .iter()
        .filter(|channel| channel.r#type == ChannelType::Dm)
    {
        let Some(user) = channel.recipients.first() else {
            continue;
        };
        if friends.contains(&user.id) && listed.insert(user.id) {
            rows.push(row(
                user.id,
                RecipientKind::Dm,
                user.id,
                Some(channel.id),
                display_name(app, user.id, None),
                username(user.id, Some(user)),
            ));
        }
    }
    for channel in dms
        .iter()
        .filter(|channel| channel.r#type == ChannelType::GroupDm)
    {
        let Some(user) = channel.recipients.first() else {
            continue;
        };
        rows.push(row(
            channel.id,
            RecipientKind::GroupDm,
            user.id,
            Some(channel.id),
            dm_name(app, channel),
            username(user.id, Some(user)),
        ));
    }
    for friend in friends.iter().filter(|friend| !listed.contains(friend)) {
        if app.users.get(*friend).is_none() {
            continue;
        }
        rows.push(row(
            *friend,
            RecipientKind::Friend,
            *friend,
            None,
            display_name(app, *friend, None),
            username(*friend, None),
        ));
    }
    rows
}

fn settings_model(current: InviteSettings) -> InviteSettingsModel {
    let options = |list: &[(&str, Option<u32>)]| -> Vec<InviteOption> {
        list.iter()
            .map(|(label, value)| InviteOption {
                label: (*label).to_owned(),
                value: *value,
            })
            .collect()
    };
    let selected = |list: &[(&str, Option<u32>)], value: u32| {
        list.iter().position(|(_, option)| *option == Some(value))
    };
    InviteSettingsModel {
        title: "Invite link settings".to_owned(),
        current,
        expire_label: "Expire after".to_owned(),
        expire_options: options(&EXPIRE_OPTIONS),
        expire_selected: selected(&EXPIRE_OPTIONS, current.max_age),
        custom_expiry_label: "Custom expiration (seconds)".to_owned(),
        custom_expiry_hint: format!(
            "Any value from 0 to {MAX_INVITE_AGE_SECONDS} seconds. 0 means never expires."
        ),
        max_uses_label: "Max number of uses".to_owned(),
        max_uses_options: options(&MAX_USES_OPTIONS),
        max_uses_selected: selected(&MAX_USES_OPTIONS, current.max_uses),
        custom_max_uses_label: "Custom max uses".to_owned(),
        custom_max_uses_hint: format!("Any value from 0 to {MAX_INVITE_USES}. 0 means no limit."),
        temporary_label: "Temporary membership".to_owned(),
        temporary_hint: "Members are removed when offline unless given a role.".to_owned(),
        temporary: current.temporary,
        cancel: "Cancel".to_owned(),
        create: "Create new link".to_owned(),
    }
}

/// `getExpirationText`: the largest unit the duration is a whole number of.
fn expiry_text(max_age: u32) -> String {
    if max_age == 0 {
        return "This invite link never expires.".to_owned();
    }
    let (count, unit) = if max_age.is_multiple_of(86_400) {
        (max_age / 86_400, "day")
    } else if max_age.is_multiple_of(3_600) {
        (max_age / 3_600, "hour")
    } else if max_age.is_multiple_of(60) {
        (max_age / 60, "minute")
    } else {
        (max_age, "second")
    };
    let plural = if count == 1 { "" } else { "s" };
    format!(
        "Your invite link expires in {} {unit}{plural}.",
        grouped(count)
    )
}

// ---------------------------------------------------------------------------------------
// "Create or join a community" (`AddGuildModal.tsx`, `add_guild_modal/*`)
// ---------------------------------------------------------------------------------------

/// The add-a-community modal.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AddGuildModel {
    /// The modal, when open; closed by [`AddGuildAction::Close`].
    pub modal: Option<AddGuildView>,
}

/// The add-a-community modal on one of its views.
#[derive(Clone, Debug, PartialEq)]
pub struct AddGuildView {
    pub step: AddGuildStep,
    /// "Add a community" / "Create a community" / "Join a community".
    pub title: String,
    pub body: AddGuildBody,
}

/// "By creating a community, you agree to follow and uphold the {product} community
/// guidelines." under the name of "Create a community" (`GuildCreateShared.tsx:241-254`,
/// `.guidelines`), the guidelines' name a link to `url` (#604).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GuidelinesNote {
    /// "By creating a community, you agree to follow and uphold the ".
    pub before: String,
    /// "{product} community guidelines": the link.
    pub link: String,
    /// ".".
    pub after: String,
    pub url: String,
}

/// What a view of the add-a-community modal shows.
#[derive(Clone, Debug, PartialEq)]
pub enum AddGuildBody {
    /// The landing view.
    Landing {
        /// "Create a new community or join an existing one."
        text: String,
        /// The "Create community" tile ([`AddGuildAction::Open`] with `Create`).
        create: String,
        /// The "Join community" tile.
        join: String,
        /// The wide "Import Discord template" tile under them (#1533).
        import: String,
    },
    /// "Import Discord template", first view: the link (#1533).
    ImportLink {
        /// "Paste a Discord template link to import its structure into a new community."
        text: String,
        /// "Template link".
        label: String,
        value: String,
        /// `https://discord.new/abcd1234`.
        placeholder: String,
        /// Why it cannot go on, under the field.
        error: Option<String>,
        /// What pressing "Next" sends, and to whom.
        note: String,
        back: String,
        /// "Next" ([`AddGuildAction::FetchTemplate`]), enabled with some text.
        submit: InviteButton,
        /// The lookup is out.
        submitting: bool,
    },
    /// The paste fallback: the template could not be fetched directly. The document is
    /// taken from the clipboard whole (a text field would draw megabytes of it).
    ImportPaste {
        text: String,
        /// "Open template document" ([`AddGuildAction::OpenTemplateDocument`]).
        open: String,
        /// "Template JSON".
        label: String,
        /// "Paste from clipboard": the view reads the clipboard and sends
        /// [`AddGuildAction::SetTemplateDocument`] then
        /// [`AddGuildAction::ReadTemplateDocument`].
        paste: String,
        /// "12,345 characters pasted", once something was.
        pasted: Option<String>,
        error: Option<String>,
        back: String,
    },
    /// The preview: what will be created, what is left out, the community's name and icon.
    ImportPreview(Box<ImportPreview>),
    Create {
        /// "Create a community for you and your friends to chat."
        text: String,
        /// "Community icon".
        icon_label: String,
        /// The icon picked, shown in a round preview.
        icon: Option<FileRef>,
        /// "Upload icon" / "Change icon".
        icon_button: String,
        /// "Remove icon", when there is an icon.
        remove_icon: Option<String>,
        /// Why the last icon picked was refused.
        icon_error: Option<IconErrorModel>,
        /// "Community name", 1–100 characters.
        name_label: String,
        name: String,
        /// The server's refusal, under the name.
        name_error: Option<String>,
        /// "Back" ([`AddGuildAction::Back`]).
        back: String,
        /// "Create community" ([`AddGuildAction::Create`]), enabled with a name.
        submit: InviteButton,
        /// The request is out: the button shows its spinner.
        submitting: bool,
        /// The note under the name about the instance's community guidelines, when it has
        /// them (#604).
        guidelines: Option<Box<GuidelinesNote>>,
    },
    Join {
        /// "Enter the invite link to join a community."
        text: String,
        /// "Invite link", at most 100 characters.
        label: String,
        value: String,
        /// `{endpoints.invite}/{code}` with a sample code.
        placeholder: String,
        back: String,
        /// "Join community" ([`AddGuildAction::Join`]), enabled with some text.
        submit: InviteButton,
        submitting: bool,
    },
}

/// The import's preview (#1533).
#[derive(Clone, Debug, PartialEq)]
pub struct ImportPreview {
    /// "Template".
    pub template_label: String,
    pub template_name: String,
    /// "3 text channels, 1 voice channel, 2 categories, 4 roles".
    pub stats: String,
    /// "Channels".
    pub channels_label: String,
    pub channels: Vec<crate::template_import::PlanChannel>,
    /// "Roles".
    pub roles_label: String,
    pub roles: Vec<crate::template_import::PlanRole>,
    /// "Left out".
    pub left_out_label: String,
    /// One line each; never empty: the last line says what a template never holds.
    pub left_out: Vec<String>,
    pub icon_label: String,
    pub icon: Option<FileRef>,
    pub icon_button: String,
    pub remove_icon: Option<String>,
    pub icon_error: Option<IconErrorModel>,
    pub name_label: String,
    pub name: String,
    pub name_error: Option<String>,
    /// How the creation ended, when it did not open the community.
    pub outcome: Option<String>,
    /// "Go to community" ([`AddGuildAction::OpenCreated`]) after a partial outcome.
    pub open_created: Option<String>,
    pub back: String,
    /// "Create community" ([`AddGuildAction::Create`]).
    pub submit: InviteButton,
    /// The request is out (or its community is awaited): "Creating community…".
    pub submitting: bool,
    pub progress: Option<String>,
    /// Everyone who joins would have powerful permissions: said above the list.
    pub warning: Option<PowersWarning>,
    /// "Roles with Administrator: …".
    pub administrators: Option<String>,
}

/// The preview's warning about powerful permissions for everyone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PowersWarning {
    /// "Everyone who joins will have: Administrator, Manage roles…".
    pub text: String,
    /// "Remove these from @everyone" ([`AddGuildAction::SetStripPowers`]).
    pub strip_label: String,
    pub strip: bool,
}

/// The icon refusal of the create form ("Image couldn't be used").
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IconErrorModel {
    pub title: String,
    pub message: String,
}

/// "Create or join a community".
#[must_use]
pub fn add_guild(app: &App) -> AddGuildModel {
    let invites = &app.invites;
    let Some(add_guild) = invites.add_guild.as_ref() else {
        return AddGuildModel::default();
    };
    let back = "Back".to_owned();
    let (title, body) = match add_guild.step {
        AddGuildStep::Landing => (
            "Add a community",
            AddGuildBody::Landing {
                text: "Create a new community or join an existing one.".to_owned(),
                create: "Create community".to_owned(),
                join: JOIN_COMMUNITY.to_owned(),
                import: format!("Import {OTHER_PLATFORM} template"),
            },
        ),
        AddGuildStep::Import => ("Import a template", import_body(add_guild, invites, back)),
        AddGuildStep::Create => {
            // A community made from a template being checked counts: nothing else is sent
            // meanwhile.
            let submitting = invites.creating_guild.is_some() || invites.verifying.is_some();
            (
                "Create a community",
                AddGuildBody::Create {
                    text: "Create a community for you and your friends to chat.".to_owned(),
                    icon_label: "Community icon".to_owned(),
                    icon: add_guild.icon.clone(),
                    icon_button: if add_guild.icon.is_some() {
                        "Change icon"
                    } else {
                        "Upload icon"
                    }
                    .to_owned(),
                    remove_icon: add_guild.icon.as_ref().map(|_| "Remove icon".to_owned()),
                    icon_error: add_guild.icon_error.map(|refusal| IconErrorModel {
                        title: "Image couldn't be used".to_owned(),
                        message: icon_refusal_text(refusal),
                    }),
                    name_label: "Community name".to_owned(),
                    name: add_guild.name.clone(),
                    name_error: add_guild.error.clone(),
                    back,
                    submit: InviteButton {
                        label: "Create community".to_owned(),
                        enabled: !submitting && !add_guild.name.trim().is_empty(),
                    },
                    submitting,
                    guidelines: app.session.guidelines.as_ref().map(|guidelines| {
                        Box::new(GuidelinesNote {
                            before: "By creating a community, you agree to follow and \
                                         uphold the "
                                .to_owned(),
                            link: format!("{} community guidelines", guidelines.product_name),
                            after: ".".to_owned(),
                            url: guidelines.url.clone(),
                        })
                    }),
                },
            )
        }
        AddGuildStep::Join => {
            let submitting = add_guild.joining.is_some();
            let placeholder = app
                .session
                .endpoints
                .as_ref()
                .map_or_else(String::new, |e| invite_url(e, "a1b2c3d4"));
            (
                "Join a community",
                AddGuildBody::Join {
                    text: "Enter the invite link to join a community.".to_owned(),
                    label: "Invite link".to_owned(),
                    value: add_guild.invite_link.clone(),
                    placeholder,
                    back,
                    submit: InviteButton {
                        label: JOIN_COMMUNITY.to_owned(),
                        enabled: !submitting && !add_guild.invite_link.trim().is_empty(),
                    },
                    submitting,
                },
            )
        }
    };
    AddGuildModel {
        modal: Some(AddGuildView {
            step: add_guild.step,
            title: title.to_owned(),
            body,
        }),
    }
}

/// The body of the import's current view.
fn import_body(add_guild: &AddGuild, invites: &Invites, back: String) -> AddGuildBody {
    let import = &add_guild.import;
    if let Some(plan) = &import.plan {
        let creating = invites.creating_guild.is_some() || invites.verifying.is_some();
        let mut left_out: Vec<String> = plan.left_out.iter().map(LeftOut::text).collect();
        left_out.push(
            "Templates hold no messages, members, emoji, stickers or server icon.".to_owned(),
        );
        let outcome = import.outcome.as_ref();
        return AddGuildBody::ImportPreview(Box::new(ImportPreview {
            template_label: "Template".to_owned(),
            template_name: plan.template_name.clone(),
            stats: plan.counts.text(),
            channels_label: "Channels".to_owned(),
            channels: plan.channels.clone(),
            roles_label: "Roles".to_owned(),
            roles: plan.roles.clone(),
            left_out_label: "Left out".to_owned(),
            left_out,
            icon_label: "Community icon".to_owned(),
            icon: add_guild.icon.clone(),
            icon_button: if add_guild.icon.is_some() {
                "Change icon"
            } else {
                "Upload icon"
            }
            .to_owned(),
            remove_icon: add_guild.icon.as_ref().map(|_| "Remove icon".to_owned()),
            icon_error: add_guild.icon_error.map(|refusal| IconErrorModel {
                title: "Image couldn't be used".to_owned(),
                message: icon_refusal_text(refusal),
            }),
            name_label: "Community name".to_owned(),
            name: add_guild.name.clone(),
            name_error: add_guild.error.clone(),
            outcome: outcome.map(ImportOutcome::text),
            open_created: matches!(outcome, Some(ImportOutcome::Partial { .. }))
                .then(|| "Go to community".to_owned()),
            back,
            submit: InviteButton {
                label: "Create community".to_owned(),
                enabled: !creating && outcome.is_none() && !add_guild.name.trim().is_empty(),
            },
            submitting: creating,
            progress: creating.then(|| "Creating the community and everything in it…".to_owned()),
            warning: (!plan.everyone_powers.is_empty()).then(|| PowersWarning {
                text: format!(
                    "Everyone who joins will have: {}",
                    plan.everyone_powers.join(", ")
                ),
                strip_label: "Remove these from @everyone".to_owned(),
                strip: import.strip_powers,
            }),
            administrators: (!plan.administrator_roles.is_empty()).then(|| {
                format!(
                    "Roles with Administrator: {}",
                    plan.administrator_roles.join(", ")
                )
            }),
        }));
    }
    if let Some(paste) = &import.paste {
        let text = if paste.direct_failed {
            "Couldn't load the template automatically. Open the link below in your browser, then \
             copy the entire JSON response and paste it into the box."
        } else {
            "Open the link below in your browser, then copy the entire JSON response and paste \
             it into the box."
        };
        let characters = paste.chars;
        return AddGuildBody::ImportPaste {
            text: text.to_owned(),
            open: "Open template document".to_owned(),
            label: "Template JSON".to_owned(),
            paste: "Paste from clipboard".to_owned(),
            pasted: (characters > 0).then(|| {
                format!(
                    "{} {} pasted",
                    grouped(u32::try_from(characters).unwrap_or(u32::MAX)),
                    if characters == 1 {
                        "character"
                    } else {
                        "characters"
                    }
                )
            }),
            error: paste.error.clone(),
            back,
        };
    }
    let submitting = import.fetching.is_some();
    AddGuildBody::ImportLink {
        text: format!(
            "Paste a {OTHER_PLATFORM} template link to import its structure into a new community."
        ),
        label: "Template link".to_owned(),
        value: import.link.clone(),
        placeholder: format!("https://{}.new/abcd1234", OTHER_PLATFORM.to_lowercase()),
        error: import.link_error.clone(),
        note: format!(
            "Next asks {OTHER_PLATFORM} for this template's public outline once. \
             {OTHER_PLATFORM} sees your IP address, as any website does. No account data is \
             sent. You'll see what will be created before anything is."
        ),
        back,
        submit: InviteButton {
            label: "Next".to_owned(),
            enabled: !submitting && !import.link.trim().is_empty(),
        },
        submitting,
    }
}

/// The create form's words for an icon it refuses (`GuildCreateShared.tsx`).
fn icon_refusal_text(refusal: IconRefusal) -> String {
    match refusal {
        IconRefusal::Unsupported | IconRefusal::Animated => {
            "Animated icons are not supported when creating a new community. Use a static image."
                .to_owned()
        }
        IconRefusal::TooLarge { max } => format!(
            "Icon file is too large. Choose a file smaller than {}.",
            file_size(max)
        ),
    }
}

/// The largest icon of a new community: the avatar limit, as for a group icon.
pub const GUILD_ICON_MAX_SIZE: u64 = GROUP_ICON_MAX_SIZE;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_sizes() {
        assert_eq!(file_size(10 * 1024 * 1024), "10MB");
        assert_eq!(file_size(1536), "1.5kB");
        assert_eq!(file_size(500), "500B");
    }

    #[test]
    fn grouped_thousands() {
        assert_eq!(grouped(0), "0");
        assert_eq!(grouped(999), "999");
        assert_eq!(grouped(1_000), "1,000");
        assert_eq!(grouped(1_234_567), "1,234,567");
    }

    #[test]
    fn code_spans_removed() {
        assert_eq!(without_code("a `b` c"), "a \n c");
        assert_eq!(without_code("a ``b`c`` d"), "a \n d");
        assert_eq!(without_code("a `b"), "a `b");
        assert_eq!(without_code("```\nx\n``` y"), "\n y");
    }
}
