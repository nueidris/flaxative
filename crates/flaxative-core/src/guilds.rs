//! The guilds domain: every guild the user is in, with its roles, channel ids and the
//! members the server has sent so far.
//!
//! Channels themselves live in [`Channels`](crate::Channels); a [`GuildRecord`] only holds
//! their ids. Derived data (the guild rail order, the channel tree, what the user may view)
//! is computed by [`selectors`](crate::selectors), never stored here.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use fluxer_proto::gateway::{MemberListItem, MemberListMember, MemberListOp};
use fluxer_proto::models::{MessageNotifications, NameplateFlags, SystemChannelFlags};
use fluxer_proto::{
    Channel, ExplicitContentFilter, GatewayEvent, Guild, GuildMember, GuildReadyData, MfaLevel,
    Permissions, Role, Snowflake, VerificationLevel,
};

/// `"type"` of a [`PermissionOverwrite`](fluxer_proto::PermissionOverwrite) for a role.
const OVERWRITE_ROLE: u8 = 0;
/// `"type"` of a [`PermissionOverwrite`](fluxer_proto::PermissionOverwrite) for a member.
const OVERWRITE_MEMBER: u8 = 1;

/// Every guild the user is in, by id.
#[derive(Clone, Debug, Default)]
pub struct Guilds {
    pub by_id: HashMap<Snowflake, GuildRecord>,
}

impl Guilds {
    /// What `user_id` may do in the guild `guild_id` as a whole: the base of
    /// [`Guilds::permissions_in`], before any channel's overwrites (the fork's
    /// `computePermissions` without a channel).
    ///
    /// Everything for the guild's owner. Otherwise the `@everyone` role's permissions and
    /// those of the member's roles together, everything if that includes `ADMINISTRATOR`.
    /// Nothing in a guild the client does not know.
    #[must_use]
    pub fn guild_permissions(&self, user_id: Snowflake, guild_id: Snowflake) -> Permissions {
        let Some(record) = self.by_id.get(&guild_id) else {
            return Permissions::empty();
        };
        if record.guild.owner_id == user_id {
            return Permissions::all();
        }
        let mut permissions = record
            .roles
            .get(&guild_id)
            .map_or(Permissions::empty(), |everyone| everyone.permissions);
        for role in member_roles(record, user_id)
            .iter()
            .filter_map(|id| record.roles.get(id))
        {
            permissions |= role.permissions;
        }
        if permissions.contains(Permissions::ADMINISTRATOR) {
            return Permissions::all();
        }
        permissions
    }

    /// What `user_id` may do in `channel`: the fork's `computePermissions`
    /// (`fluxer_app/src/features/permissions/utils/PermissionUtils.ts`).
    ///
    /// Everything in a DM or group DM. Otherwise [`Guilds::guild_permissions`] (everything
    /// for the owner and an administrator), then the channel's overwrites apply in order:
    /// `@everyone`, the member's roles together (an allow wins over a deny among them), and
    /// the member. Nothing in a channel of a guild the client does not know.
    #[must_use]
    pub fn permissions_in(&self, user_id: Snowflake, channel: &Channel) -> Permissions {
        let Some(guild_id) = channel.guild_id else {
            return Permissions::all();
        };
        let Some(record) = self.by_id.get(&guild_id) else {
            return Permissions::empty();
        };
        let mut permissions = self.guild_permissions(user_id, guild_id);
        if permissions == Permissions::all() {
            return permissions;
        }
        let member_roles = member_roles(record, user_id);

        let overwrites = &channel.permission_overwrites;
        if let Some(everyone) = overwrites
            .iter()
            .find(|overwrite| overwrite.kind == OVERWRITE_ROLE && overwrite.id == guild_id)
        {
            permissions = (permissions - everyone.deny) | everyone.allow;
        }
        if record.members.contains_key(&user_id) {
            let mut allow = Permissions::empty();
            let mut deny = Permissions::empty();
            for overwrite in overwrites.iter().filter(|overwrite| {
                overwrite.kind == OVERWRITE_ROLE && member_roles.contains(&overwrite.id)
            }) {
                allow |= overwrite.allow;
                deny |= overwrite.deny;
            }
            permissions = (permissions - deny) | allow;
            if let Some(member) = overwrites
                .iter()
                .find(|overwrite| overwrite.kind == OVERWRITE_MEMBER && overwrite.id == user_id)
            {
                permissions = (permissions - member.deny) | member.allow;
            }
        }
        permissions
    }
}

/// The member's roles; without a member record only `@everyone` applies.
fn member_roles(record: &GuildRecord, user_id: Snowflake) -> &[Snowflake] {
    record
        .members
        .get(&user_id)
        .map_or(&[], |member| member.roles.as_slice())
}

/// One guild and what belongs to it.
#[derive(Clone, Debug, PartialEq)]
pub struct GuildRecord {
    /// The guild object. For a guild that has only ever been seen as an unavailable stub
    /// (`{id, unavailable}`) this is a placeholder: empty name, owner id 0. Its `joined_at`
    /// is filled from the gateway snapshot; its `roles` and `channels` are not used, see the
    /// fields below.
    pub guild: Guild,
    /// Every role, `@everyone` (whose id is the guild id) included.
    pub roles: BTreeMap<Snowflake, Role>,
    /// Ids of the guild's channels; the channels are in [`Channels`](crate::Channels).
    pub channels: BTreeSet<Snowflake>,
    /// The members the server has sent so far, by user id. Not the whole guild: compare
    /// `member_count`.
    pub members: HashMap<Snowflake, GuildMember>,
    /// Total number of members, as last reported and adjusted by member add/remove events.
    pub member_count: u64,
    /// The server cannot load the guild right now (an outage). What was known is kept.
    pub unavailable: bool,
}

impl GuildRecord {
    /// A record for a guild of which only the id is known.
    fn stub(id: Snowflake) -> Self {
        Self {
            guild: Guild {
                id,
                name: String::new(),
                icon: None,
                banner: None,
                banner_width: None,
                banner_height: None,
                owner_id: Snowflake(0),
                system_channel_id: None,
                splash: None,
                system_channel_flags: SystemChannelFlags::empty(),
                afk_channel_id: None,
                afk_timeout: 0,
                default_message_notifications: MessageNotifications::AllMessages,
                verification_level: VerificationLevel::None,
                mfa_level: MfaLevel::None,
                explicit_content_filter: ExplicitContentFilter::Disabled,
                features: Vec::new(),
                member_count: None,
                online_count: None,
                joined_at: None,
                unavailable: true,
                roles: Vec::new(),
                self_assignable_role_sections: Vec::new(),
                channels: Vec::new(),
                emojis: Vec::new(),
                stickers: Vec::new(),
                nameplate_flags: NameplateFlags::default(),
                tag: None,
            },
            roles: BTreeMap::new(),
            channels: BTreeSet::new(),
            members: HashMap::new(),
            member_count: 0,
            unavailable: true,
        }
    }

    /// A record from a `READY.guilds` entry or a `GUILD_CREATE`. `None` when the snapshot is
    /// an unavailable stub without a guild object.
    fn from_snapshot(data: &GuildReadyData) -> Option<Self> {
        let mut guild = data.properties.clone()?;
        // The snapshot's id is authoritative; the nested object repeats it.
        guild.id = data.id;
        guild.joined_at = data.joined_at.or(guild.joined_at);
        guild.unavailable = data.unavailable;
        Some(Self {
            guild,
            roles: data
                .roles
                .iter()
                .map(|role| (role.id, role.clone()))
                .collect(),
            channels: data.channels.iter().map(|channel| channel.id).collect(),
            // The members of the voice states first, so the member list proper wins.
            members: data
                .voice_states
                .iter()
                .filter_map(|state| state.member.as_deref())
                .chain(&data.members)
                .map(|member| (member.user.id(), member.clone()))
                .collect(),
            member_count: data.member_count,
            unavailable: data.unavailable,
        })
    }

    fn set_unavailable(&mut self, unavailable: bool) {
        self.unavailable = unavailable;
        self.guild.unavailable = unavailable;
    }
}

impl Guilds {
    pub(crate) fn clear(&mut self) {
        self.by_id.clear();
    }

    /// Adds `member` to the guild's member cache unless the member is already known
    /// (`GuildMembers.hydrateIfMissing`): what the gateway sent stays authoritative.
    pub(crate) fn hydrate_member(&mut self, guild_id: Snowflake, member: &GuildMember) {
        if let Some(record) = self.by_id.get_mut(&guild_id) {
            record
                .members
                .entry(member.user.id())
                .or_insert_with(|| member.clone());
        }
    }

    pub(crate) fn reduce(&mut self, event: &GatewayEvent) {
        match event {
            GatewayEvent::Ready(ready) => {
                self.by_id.clear();
                for data in &ready.guilds {
                    self.upsert_snapshot(data);
                }
            }
            GatewayEvent::GuildCreate(data) | GatewayEvent::GuildSync(data) => {
                self.upsert_snapshot(data);
            }
            GatewayEvent::GuildUpdate(guild) => self.update_guild(guild),
            // The community's own tag (#1530); `GUILD_UPDATE` carries it too.
            GatewayEvent::GuildTagUpdate(update) => {
                if let Some(record) = self.by_id.get_mut(&update.guild_id) {
                    record.guild.tag.clone_from(&update.tag);
                }
            }
            GatewayEvent::GuildDelete { id, unavailable } => {
                if *unavailable {
                    match self.by_id.get_mut(id) {
                        Some(record) => record.set_unavailable(true),
                        None => tracing::debug!(guild = %id, "outage of an unknown guild"),
                    }
                } else {
                    self.by_id.remove(id);
                }
            }
            GatewayEvent::ChannelCreate(channel) | GatewayEvent::ChannelUpdate(channel) => {
                if let Some(guild_id) = channel.guild_id {
                    match self.by_id.get_mut(&guild_id) {
                        Some(record) => {
                            record.channels.insert(channel.id);
                        }
                        None => {
                            tracing::debug!(guild = %guild_id, "channel of an unknown guild");
                        }
                    }
                }
            }
            GatewayEvent::ChannelUpdateBulk { channels } => {
                // A reorder made anywhere (`CHANNEL_UPDATE_BULK`): each channel as now.
                for channel in channels {
                    if let Some(guild_id) = channel.guild_id
                        && let Some(record) = self.record_mut(guild_id, "channel")
                    {
                        record.channels.insert(channel.id);
                    }
                }
            }
            GatewayEvent::ChannelDelete(channel) => {
                // The payload may lack `guild_id`, so the id is dropped wherever it is.
                for record in self.by_id.values_mut() {
                    record.channels.remove(&channel.id);
                }
            }
            GatewayEvent::GuildRoleCreate { guild_id, role }
            | GatewayEvent::GuildRoleUpdate { guild_id, role } => {
                if let Some(record) = self.record_mut(*guild_id, "role") {
                    record.roles.insert(role.id, role.clone());
                }
            }
            GatewayEvent::GuildRoleUpdateBulk { guild_id, roles } => {
                // A reorder made anywhere (`GUILD_ROLE_UPDATE_BULK`): only the roles that
                // changed, each replaced whole; the others stay.
                if let Some(record) = self.record_mut(*guild_id, "role") {
                    for role in roles {
                        record.roles.insert(role.id, role.clone());
                    }
                }
            }
            GatewayEvent::GuildRoleDelete { guild_id, role_id } => {
                if let Some(record) = self.record_mut(*guild_id, "role") {
                    record.roles.remove(role_id);
                    for member in record.members.values_mut() {
                        member.roles.retain(|role| role != role_id);
                    }
                }
            }
            GatewayEvent::GuildMemberAdd { guild_id, member } => {
                if let Some(record) = self.record_mut(*guild_id, "member") {
                    let known = record
                        .members
                        .insert(member.user.id(), (**member).clone())
                        .is_some();
                    if !known {
                        record.member_count = record.member_count.saturating_add(1);
                    }
                }
            }
            GatewayEvent::GuildMemberUpdate { guild_id, member } => {
                if let Some(record) = self.record_mut(*guild_id, "member") {
                    record.members.insert(member.user.id(), (**member).clone());
                }
            }
            GatewayEvent::GuildMemberRemove { guild_id, user } => {
                if let Some(record) = self.record_mut(*guild_id, "member") {
                    // The count covers members that were never sent to this client too.
                    record.members.remove(&user.id());
                    record.member_count = record.member_count.saturating_sub(1);
                }
            }
            GatewayEvent::GuildMemberListUpdate(update) => {
                // `GuildMembers.hydrateIfMissing`, as the web app does for every member row:
                // the list fills the gaps READY leaves; member events keep them current.
                if let Some(record) = self.by_id.get_mut(&update.guild_id) {
                    for member in update.ops.iter().flat_map(member_rows) {
                        record
                            .members
                            .entry(member.member.user.id())
                            .or_insert_with(|| member.member.clone());
                    }
                }
            }
            GatewayEvent::VoiceStateUpdate(state) => {
                // `GuildMembers.hydrateIfMissing`: the member a voice state carries fills a
                // gap, so the participant has a name, but never replaces what is known.
                if let (Some(guild_id), Some(member)) = (state.guild_id, &state.member)
                    && let Some(record) = self.by_id.get_mut(&guild_id)
                {
                    record
                        .members
                        .entry(member.user.id())
                        .or_insert_with(|| (**member).clone());
                }
            }
            _ => {}
        }
    }

    fn record_mut(&mut self, guild_id: Snowflake, what: &str) -> Option<&mut GuildRecord> {
        let record = self.by_id.get_mut(&guild_id);
        if record.is_none() {
            tracing::debug!(guild = %guild_id, "ignoring a {what} event of an unknown guild");
        }
        record
    }

    /// Stores a `READY.guilds` entry, a `GUILD_CREATE` or a `GUILD_SYNC`. A full snapshot
    /// replaces the record, except its members: a snapshot carries only some of them (the
    /// user's own and those in voice), so they are added to the known ones, which stay. An
    /// unavailable stub only marks an existing record, so an outage does not forget the guild.
    fn upsert_snapshot(&mut self, data: &GuildReadyData) {
        match GuildRecord::from_snapshot(data) {
            Some(mut record) => {
                if let Some(old) = self.by_id.remove(&data.id) {
                    let mut members = old.members;
                    members.extend(record.members);
                    record.members = members;
                }
                self.by_id.insert(data.id, record);
            }
            None => {
                self.by_id
                    .entry(data.id)
                    .or_insert_with(|| GuildRecord::stub(data.id))
                    // A snapshot without a guild object cannot be shown, whatever it claims.
                    .set_unavailable(true);
            }
        }
    }

    /// `GUILD_UPDATE` carries the guild object only; roles, channels and members stay.
    fn update_guild(&mut self, updated: &Guild) {
        let Some(record) = self.by_id.get_mut(&updated.id) else {
            tracing::debug!(guild = %updated.id, "ignoring an update of an unknown guild");
            return;
        };
        let joined_at = updated.joined_at.or(record.guild.joined_at);
        record.guild = updated.clone();
        record.guild.joined_at = joined_at;
        if let Some(member_count) = updated.member_count {
            record.member_count = member_count;
        }
        // The guild object is here, so the guild is up, unless the update itself says not.
        record.unavailable = updated.unavailable;
    }
}

/// The member rows of one operation of a `GUILD_MEMBER_LIST_UPDATE`.
pub(crate) fn member_rows(op: &MemberListOp) -> impl Iterator<Item = &MemberListMember> {
    let items: &[MemberListItem] = match op {
        MemberListOp::Sync { items, .. } => items,
        MemberListOp::Unknown => &[],
    };
    items.iter().filter_map(|item| match item {
        MemberListItem::Member(member) => Some(&**member),
        MemberListItem::Group(_) | MemberListItem::Unreadable => None,
    })
}
