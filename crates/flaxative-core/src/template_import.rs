//! Importing a Discord server template into a new community (#1533; spec
//! `docs/superpowers/specs/2026-12-01-fluxer-native-discord-template-import-design.md`).
//!
//! The original (`fork:fluxer_app/src/features/guild/components/modals/add_guild_modal/
//! TemplateImportForm.tsx`, `fluxer_desktop/src/main/OtherPlatformTemplateIpc.ts`) reads a
//! template link or code, fetches the public template document once, shows what it holds, and
//! sends its `serialized_source_guild` as the `template` of `POST /guilds`; the server builds
//! every role, channel and overwrite in that request (`GuildOperationsService.
//! buildTemplateEntities`). This module is the pure half of that:
//!
//! - [`parse_template_link`]: a link or a bare code to a [`TemplateCode`], strictly (only
//!   `discord.new/<code>`, `discord.com/template/<code>` and the API form; anything else is
//!   refused, so nothing the user pastes can steer the request elsewhere).
//! - [`plan`]: the document to an [`ImportPlan`]: what will be created (for the preview), what
//!   is left out and why ([`LeftOut`]), and the request, already inside the server's schema
//!   and limits, so the server never refuses the whole template for one field.
//!
//! The mapping is the server's (`TemplateChannelImport.ts`, `buildTemplateEntities`): channel
//! types 0, 2, 4, 5, 15 and 16 are kept, a stage channel (13) becomes a voice channel, every
//! other type is left out; only role overwrites are kept; permission bits are Discord's bit
//! positions, which Fluxer shares for every permission it has. Two things the client does
//! that the server does not: bits Fluxer lacks are taken off and named in the preview, and
//! Fluxer's own bits 53 and 54 (no Discord permission) are never set from a template.

use fluxer_proto::models::template::{
    OverwriteKind, SourceChannel, TemplateChannel, TemplateCode, TemplateDocument,
    TemplateForumTag, TemplateOverwrite, TemplateReactionEmoji, TemplateRole,
    TemplateSerializedGuild, limits,
};
use fluxer_proto::{ChannelType, Permissions};

/// The hosts a template link may name.
const NEW_HOSTS: [&str; 2] = ["discord.new", "www.discord.new"];
const COM_HOSTS: [&str; 2] = ["discord.com", "www.discord.com"];

/// The address of the template document of `code`, as the original's desktop app fetches it
/// (`TEMPLATE_ENDPOINT_ORIGIN` + `TEMPLATE_ENDPOINT_PATH`).
pub const TEMPLATE_API_BASE: &str = "https://discord.com/api/v10/guilds/templates/";

/// The template's address in the browser, for the paste fallback's "Open template document"
/// (the original's `apiUrl`, also from the fixed base).
#[must_use]
pub fn template_document_url(code: &TemplateCode) -> String {
    format!("{TEMPLATE_API_BASE}{code}")
}

/// A template link or code, or `None`. Accepted: a bare code (1 to 64 ASCII letters and
/// digits); `discord.new/<code>`; `discord.com/template/<code>`;
/// `discord.com/api[/v<n>]/guilds/templates/<code>`; each with or without `https://` or
/// `http://`, `www.`, a trailing slash, a query or a fragment. Refused: any other host
/// (look-alikes and subdomains included), a port, credentials, another path.
#[must_use]
pub fn parse_template_link(input: &str) -> Option<TemplateCode> {
    let input = input.trim();
    if let Some(code) = TemplateCode::new(input) {
        return Some(code);
    }
    if input.is_empty() || input.len() > 512 || input.chars().any(char::is_whitespace) {
        return None;
    }
    let with_scheme = if input.contains("://") {
        input.to_owned()
    } else {
        format!("https://{input}")
    };
    let url = url::Url::parse(&with_scheme).ok()?;
    if !matches!(url.scheme(), "https" | "http")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some()
    {
        return None;
    }
    let host = url.host_str()?;
    let mut segments: Vec<&str> = url.path_segments()?.collect();
    if segments.last() == Some(&"") {
        segments.pop();
    }
    let code = if NEW_HOSTS.contains(&host) {
        match segments.as_slice() {
            [code] => *code,
            _ => return None,
        }
    } else if COM_HOSTS.contains(&host) {
        match segments.as_slice() {
            ["template", code] | ["api", "guilds", "templates", code] => *code,
            ["api", version, "guilds", "templates", code] if is_api_version(version) => *code,
            _ => return None,
        }
    } else {
        return None;
    };
    TemplateCode::new(code)
}

fn is_api_version(segment: &str) -> bool {
    segment
        .strip_prefix('v')
        .is_some_and(|n| (1..=3).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_digit()))
}

/// The permissions a template may set: every Fluxer permission that has the same meaning at
/// the same bit on Discord. Fluxer's own `UPDATE_RTC_REGION` (53), `VIEW_CHANNEL_MEMBERS` (54)
/// and `SEE_VOTES_ON_ANONYMOUS_POLLS` (56) are not among them.
#[must_use]
pub fn importable_permissions() -> u64 {
    (Permissions::CREATE_INSTANT_INVITE
        | Permissions::KICK_MEMBERS
        | Permissions::BAN_MEMBERS
        | Permissions::ADMINISTRATOR
        | Permissions::MANAGE_CHANNELS
        | Permissions::MANAGE_GUILD
        | Permissions::ADD_REACTIONS
        | Permissions::VIEW_AUDIT_LOG
        | Permissions::PRIORITY_SPEAKER
        | Permissions::STREAM
        | Permissions::VIEW_CHANNEL
        | Permissions::SEND_MESSAGES
        | Permissions::SEND_TTS_MESSAGES
        | Permissions::MANAGE_MESSAGES
        | Permissions::EMBED_LINKS
        | Permissions::ATTACH_FILES
        | Permissions::READ_MESSAGE_HISTORY
        | Permissions::MENTION_EVERYONE
        | Permissions::USE_EXTERNAL_EMOJIS
        | Permissions::CONNECT
        | Permissions::SPEAK
        | Permissions::MUTE_MEMBERS
        | Permissions::DEAFEN_MEMBERS
        | Permissions::MOVE_MEMBERS
        | Permissions::USE_VAD
        | Permissions::CHANGE_NICKNAME
        | Permissions::MANAGE_NICKNAMES
        | Permissions::MANAGE_ROLES
        | Permissions::MANAGE_WEBHOOKS
        | Permissions::MANAGE_EXPRESSIONS
        | Permissions::MANAGE_THREADS
        | Permissions::CREATE_PUBLIC_THREADS
        | Permissions::CREATE_PRIVATE_THREADS
        | Permissions::USE_EXTERNAL_STICKERS
        | Permissions::SEND_MESSAGES_IN_THREADS
        | Permissions::MODERATE_MEMBERS
        | Permissions::USE_SOUNDBOARD
        | Permissions::CREATE_EXPRESSIONS
        | Permissions::USE_EXTERNAL_SOUNDS
        | Permissions::SEND_POLLS
        | Permissions::PIN_MESSAGES
        | Permissions::BYPASS_SLOWMODE)
        .bits()
}

/// What a Discord permission bit Fluxer does not have is called, for the preview's "left
/// out" list; `None` for a bit with no known name.
#[must_use]
pub fn missing_permission_name(bit: u32) -> Option<&'static str> {
    Some(match bit {
        19 => "View server insights",
        31 => "Use application commands",
        32 => "Request to speak",
        33 => "Manage events",
        39 => "Use activities",
        41 => "View monetization analytics",
        44 => "Create events",
        46 => "Send voice messages",
        48 => "Set voice channel status",
        50 => "Use external apps",
        _ => return None,
    })
}

/// One thing of the template the new community will not have, or will have changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LeftOut {
    /// Channels of a type Fluxer does not have, by name (the first few) and count.
    UnsupportedChannels { names: Vec<String>, count: usize },
    /// Stage channels, created as voice channels.
    StageAsVoice(usize),
    /// Permissions Fluxer does not have, by name; `unnamed` bits without a known name.
    Permissions {
        names: Vec<&'static str>,
        unnamed: usize,
    },
    /// Overwrites for single members (a template has no members).
    MemberOverwrites(usize),
    /// Overwrites for a role the template does not have, or of an unknown kind.
    UnknownOverwrites(usize),
    /// Channels past the community limit.
    ChannelsOverLimit { dropped: usize, limit: usize },
    /// Roles past the community limit.
    RolesOverLimit { dropped: usize, limit: usize },
    /// Overwrites past the per-channel limit.
    OverwritesOverLimit(usize),
    /// Entries that could not be read, or repeated an id.
    Unreadable(usize),
    /// Names cut to 100 characters.
    NamesShortened(usize),
    /// Topics cut to Fluxer's length.
    TopicsShortened(usize),
    /// Slow mode lowered to Fluxer's six hours.
    SlowmodeLowered(usize),
    /// Channels whose category was not kept, placed outside any category.
    MovedOutOfCategory(usize),
    /// Permission values (a role's, an overwrite's allow or deny) that could not be read and
    /// were read as none.
    UnreadablePermissions(usize),
}

/// The first unsupported channel names the preview lists.
const NAMES_LISTED: usize = 5;

impl LeftOut {
    /// The preview's line for it.
    #[must_use]
    pub fn text(&self) -> String {
        match self {
            Self::UnsupportedChannels { names, count } => {
                let mut listed = names
                    .iter()
                    .map(|name| format!("#{name}"))
                    .collect::<Vec<_>>()
                    .join(", ");
                if *count > names.len() {
                    listed.push_str(&format!(" and {} more", count - names.len()));
                }
                format!(
                    "{} of a type Fluxer doesn't have: {listed}",
                    plural(*count, "channel", "channels")
                )
            }
            Self::StageAsVoice(count) => format!(
                "{} will be created as voice channels",
                plural(*count, "stage channel", "stage channels")
            ),
            Self::Permissions { names, unnamed } => {
                let mut listed = names.join(", ");
                if *unnamed > 0 {
                    if !listed.is_empty() {
                        listed.push_str(", ");
                    }
                    listed.push_str(&plural(
                        *unnamed,
                        "unknown permission",
                        "unknown permissions",
                    ));
                }
                format!("Permissions Fluxer doesn't have: {listed}")
            }
            Self::MemberOverwrites(count) => format!(
                "{} for single members",
                plural(*count, "channel permission", "channel permissions")
            ),
            Self::UnknownOverwrites(count) => format!(
                "{} for roles the template doesn't have",
                plural(*count, "channel permission", "channel permissions")
            ),
            Self::ChannelsOverLimit { dropped, limit } => format!(
                "{} past Fluxer's limit of {limit}",
                plural(*dropped, "channel", "channels")
            ),
            Self::RolesOverLimit { dropped, limit } => format!(
                "{} past Fluxer's limit of {limit}",
                plural(*dropped, "role", "roles")
            ),
            Self::OverwritesOverLimit(count) => format!(
                "{} past the limit of one channel",
                plural(*count, "channel permission", "channel permissions")
            ),
            Self::Unreadable(count) => format!(
                "{} that couldn't be read",
                plural(*count, "entry", "entries")
            ),
            Self::NamesShortened(count) => format!(
                "{} shortened to 100 characters",
                plural(*count, "name", "names")
            ),
            Self::TopicsShortened(count) => {
                format!("{} shortened", plural(*count, "topic", "topics"))
            }
            Self::SlowmodeLowered(count) => format!(
                "Slow mode lowered to 6 hours in {}",
                plural(*count, "channel", "channels")
            ),
            Self::UnreadablePermissions(count) => format!(
                "{} that couldn't be read (read as none)",
                plural(*count, "permission value", "permission values")
            ),
            Self::MovedOutOfCategory(count) => format!(
                "{} placed outside any category",
                plural(*count, "channel", "channels")
            ),
        }
    }
}

fn plural(count: usize, one: &str, many: &str) -> String {
    if count == 1 {
        format!("1 {one}")
    } else {
        format!("{count} {many}")
    }
}

/// A channel or category of the preview.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlanChannel {
    pub name: String,
    pub kind: ChannelType,
    /// Inside a category.
    pub nested: bool,
    pub nsfw: bool,
    /// `@everyone` may not see it (an overwrite denies View channel).
    pub private: bool,
}

impl PlanChannel {
    /// The glyph a channel list would give it.
    #[must_use]
    pub fn icon(&self) -> crate::selectors::sidebar::ChannelIcon {
        use crate::selectors::sidebar::ChannelIcon as Icon;
        match (self.kind, self.private) {
            (ChannelType::GuildCategory, _) => Icon::Category,
            (ChannelType::GuildVoice, false) => Icon::Voice,
            (ChannelType::GuildVoice, true) => Icon::VoiceLocked,
            (ChannelType::GuildAnnouncement, false) => Icon::Announcement,
            (ChannelType::GuildAnnouncement, true) => Icon::AnnouncementLocked,
            (ChannelType::GuildForum, false) => Icon::Forum,
            (ChannelType::GuildForum, true) => Icon::ForumLocked,
            (ChannelType::GuildMedia, _) => Icon::Media,
            (_, true) => Icon::TextLocked,
            _ => Icon::Text,
        }
    }
}

/// A role of the preview.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlanRole {
    pub name: String,
    /// `0` for none.
    pub color: u32,
    pub hoist: bool,
}

/// The preview's counts (the original's `templateStats`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PlanCounts {
    /// Text and announcement channels.
    pub text: usize,
    /// Forum and media channels.
    pub forum: usize,
    /// Voice channels, stage channels included.
    pub voice: usize,
    pub categories: usize,
    /// Roles, `@everyone` not counted.
    pub roles: usize,
}

impl PlanCounts {
    /// "3 text channels, 1 voice channel, 2 categories, 4 roles" (forums only when there are
    /// some, as `TEMPLATE_STATS_WITH_FORUMS_DESCRIPTOR`).
    #[must_use]
    pub fn text(&self) -> String {
        let mut parts = vec![plural(self.text, "text channel", "text channels")];
        if self.forum > 0 {
            parts.push(plural(self.forum, "forum channel", "forum channels"));
        }
        parts.push(plural(self.voice, "voice channel", "voice channels"));
        parts.push(plural(self.categories, "category", "categories"));
        parts.push(plural(self.roles, "role", "roles"));
        parts.join(", ")
    }
}

/// What importing a template will do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportPlan {
    /// The template's name.
    pub template_name: String,
    /// The name the community form starts with: the source server's, at most 100
    /// characters.
    pub community_name: String,
    /// The channels in the order a channel list shows them: those outside categories, then
    /// each category followed by its channels.
    pub channels: Vec<PlanChannel>,
    /// The roles, highest first, `@everyone` not among them.
    pub roles: Vec<PlanRole>,
    pub counts: PlanCounts,
    pub left_out: Vec<LeftOut>,
    /// The `template` of `POST /guilds`, as the template has it ([`ImportPlan::request_for`]
    /// sends it).
    pub request: TemplateSerializedGuild,
    /// The powerful permissions ([`POWERFUL`]) everyone who joins would have, through
    /// `@everyone`'s role or an `@everyone` overwrite of any channel, by their names in the
    /// role editor.
    pub everyone_powers: Vec<&'static str>,
    /// The roles other than `@everyone` that carry Administrator, highest first.
    pub administrator_roles: Vec<String>,
}

/// The permissions the preview warns about when everyone would have them: Administrator,
/// Manage community, Manage roles, Manage channels, Kick, Ban, Manage webhooks, Mention
/// everyone, Manage messages, Time out members.
pub const POWERFUL: [Permissions; 10] = [
    Permissions::ADMINISTRATOR,
    Permissions::MANAGE_GUILD,
    Permissions::MANAGE_ROLES,
    Permissions::MANAGE_CHANNELS,
    Permissions::KICK_MEMBERS,
    Permissions::BAN_MEMBERS,
    Permissions::MANAGE_WEBHOOKS,
    Permissions::MENTION_EVERYONE,
    Permissions::MANAGE_MESSAGES,
    Permissions::MODERATE_MEMBERS,
];

/// The bits of [`POWERFUL`].
fn powerful_bits() -> u64 {
    POWERFUL.iter().fold(0, |bits, p| bits | p.bits())
}

impl ImportPlan {
    /// The `template` to send: with `strip_powers` ("Remove these from @everyone"), without
    /// the [`POWERFUL`] permissions in `@everyone`'s role and in the allow of `@everyone`'s
    /// channel overwrites; the other roles keep theirs.
    #[must_use]
    pub fn request_for(&self, strip_powers: bool) -> TemplateSerializedGuild {
        let mut request = self.request.clone();
        if !strip_powers {
            return request;
        }
        let keep = !powerful_bits();
        let strip = |bits: &mut String| {
            if let Ok(value) = bits.parse::<u64>() {
                *bits = (value & keep).to_string();
            }
        };
        for role in &mut request.roles {
            if is_everyone(&role.name, &role.id)
                && let Some(bits) = role.permissions.as_mut()
            {
                strip(bits);
            }
        }
        for channel in &mut request.channels {
            for overwrite in &mut channel.permission_overwrites {
                if overwrite.id == "0" {
                    strip(&mut overwrite.allow);
                }
            }
        }
        request
    }

    /// How many channels the new community should have: the ones sent, plus the text
    /// channel the server adds when none of them is one (`buildTemplateEntities`).
    #[must_use]
    pub fn expected_channels(&self) -> usize {
        let has_text = self
            .request
            .channels
            .iter()
            .any(|channel| matches!(channel.kind, 0 | 5));
        self.request.channels.len() + usize::from(!has_text)
    }

    /// How many roles the new community should have, `@everyone` included.
    #[must_use]
    pub fn expected_roles(&self) -> usize {
        self.request
            .roles
            .iter()
            .filter(|role| !is_everyone(&role.name, &role.id))
            .count()
            + 1
    }
}

/// `isTemplateEveryoneRole`: named `@everyone`, or id `0`.
fn is_everyone(name: &str, id: &str) -> bool {
    name == "@everyone" || id == "0"
}

/// `text` cut to `max` UTF-16 units (the server's `string().max()`), never inside a
/// character; and whether it was cut.
#[must_use]
pub fn clip_utf16(text: &str, max: usize) -> (String, bool) {
    let mut units = 0;
    for (index, ch) in text.char_indices() {
        units += ch.len_utf16();
        if units > max {
            return (text[..index].to_owned(), true);
        }
    }
    (text.to_owned(), false)
}

/// Whether `text` is one Unicode emoji, as the server's `isValidSingleUnicodeEmoji` takes it
/// (the server drops anything else): an emoji of the client's emoji set (skin tones and
/// `FE0F` included), or one regional indicator; at most 64 UTF-16 units, the schema's limit,
/// so the field can never refuse the whole template.
#[must_use]
pub fn is_single_emoji(text: &str) -> bool {
    if text.is_empty() || text.encode_utf16().count() > limits::EMOJI_NAME_MAX {
        return false;
    }
    let mut chars = text.chars();
    if let (Some(c), None) = (chars.next(), chars.next())
        && ('\u{1F1E6}'..='\u{1F1FF}').contains(&c)
    {
        return true;
    }
    flaxative_emoji::dataset().by_surrogate(text).is_some()
}

/// Fluxer's type for a template channel type (`mapOtherPlatformTemplateChannelType`).
#[must_use]
pub fn map_channel_type(kind: i64) -> Option<ChannelType> {
    Some(match kind {
        0 => ChannelType::GuildText,
        2 | 13 => ChannelType::GuildVoice,
        4 => ChannelType::GuildCategory,
        5 => ChannelType::GuildAnnouncement,
        15 => ChannelType::GuildForum,
        16 => ChannelType::GuildMedia,
        _ => return None,
    })
}

/// Bits outside `importable` that are set, collected for the preview.
#[derive(Default)]
struct MissingBits(u64);

impl MissingBits {
    fn reduce(&mut self, bits: u64) -> u64 {
        let importable = importable_permissions();
        self.0 |= bits & !importable;
        bits & importable
    }

    fn left_out(&self) -> Option<LeftOut> {
        if self.0 == 0 {
            return None;
        }
        let mut names = Vec::new();
        let mut unnamed = 0;
        for bit in 0..64 {
            if self.0 & (1 << bit) != 0 {
                match missing_permission_name(bit) {
                    Some(name) => names.push(name),
                    None => unnamed += 1,
                }
            }
        }
        Some(LeftOut::Permissions { names, unnamed })
    }
}

/// Plans the import of `document`: see [`ImportPlan`]. Never fails: what cannot be used is
/// left out and said so.
#[must_use]
#[expect(
    clippy::too_many_lines,
    reason = "one pass over the template, in the server's order; split, the counts would travel"
)]
pub fn plan(document: &TemplateDocument) -> ImportPlan {
    let source = &document.source;
    let mut missing = MissingBits::default();
    let mut unreadable = source.unreadable_roles + source.unreadable_channels;
    let mut unreadable_bits = source
        .roles
        .iter()
        .filter(|role| role.permissions_unreadable)
        .count();
    let mut names_shortened = 0;
    let name = |text: &str, shortened: &mut usize| {
        let (name, cut) = clip_utf16(text, limits::NAME_MAX);
        *shortened += usize::from(cut);
        name
    };

    // Roles, in the document's order (the lowest first): `@everyone` always, then the others
    // up to the limit, each id once.
    let everyone_index = source
        .roles
        .iter()
        .position(|role| role.name == "@everyone")
        .or_else(|| source.roles.iter().position(|role| role.id == "0"));
    let mut role_ids = std::collections::HashSet::new();
    let mut roles = Vec::new();
    let mut roles_dropped = source.roles_beyond;
    let mut others = 0;
    for (index, role) in source.roles.iter().enumerate() {
        if !role_ids.insert(role.id.as_str()) {
            unreadable += 1;
            continue;
        }
        let everyone = Some(index) == everyone_index;
        // One place is always kept for `@everyone`, sent or not.
        if !everyone && others >= limits::MAX_ROLES - 1 {
            roles_dropped += 1;
            role_ids.remove(role.id.as_str());
            continue;
        }
        others += usize::from(!everyone);
        let permissions = role.permissions.map(|bits| missing.reduce(bits));
        roles.push(TemplateRole {
            id: role.id.clone(),
            name: if everyone {
                "@everyone".to_owned()
            } else {
                name(&role.name, &mut names_shortened)
            },
            permissions: permissions.map(|bits| bits.to_string()),
            color: role
                .color
                .and_then(|color| u32::try_from(color).ok())
                .filter(|color| *color <= limits::COLOR_MAX),
            hoist: role.hoist.then_some(true),
            mentionable: role.mentionable.then_some(true),
            unicode_emoji: role
                .unicode_emoji
                .clone()
                .filter(|emoji| is_single_emoji(emoji)),
        });
    }
    let everyone_id = everyone_index.map(|index| source.roles[index].id.as_str());

    // Channels: the types Fluxer has, each id once, up to the limit.
    let mut channel_ids = std::collections::HashSet::new();
    let mut kept: Vec<(&SourceChannel, ChannelType)> = Vec::new();
    let mut unsupported_names = Vec::new();
    let mut unsupported = 0;
    let mut stages = 0;
    let mut channels_dropped = source.channels_beyond;
    for channel in &source.channels {
        if !channel_ids.insert(channel.id.as_str()) {
            unreadable += 1;
            continue;
        }
        let Some(kind) = map_channel_type(channel.kind) else {
            unsupported += 1;
            if unsupported_names.len() < NAMES_LISTED {
                unsupported_names.push(clip_utf16(&channel.name, limits::NAME_MAX).0);
            }
            continue;
        };
        if kept.len() >= limits::MAX_CHANNELS {
            channels_dropped += 1;
            continue;
        }
        stages += usize::from(channel.kind == 13);
        kept.push((channel, kind));
    }
    let kept_kinds: std::collections::HashMap<&str, ChannelType> = kept
        .iter()
        .map(|(channel, kind)| (channel.id.as_str(), *kind))
        .collect();
    let kept_roles: std::collections::HashSet<&str> =
        roles.iter().map(|role| role.id.as_str()).collect();

    let mut member_overwrites = 0;
    let mut unknown_overwrites = 0;
    let mut overwrites_over = 0;
    let mut topics_shortened = 0;
    let mut slowmode_lowered = 0;
    let mut moved_out = 0;
    let mut channels = Vec::with_capacity(kept.len());
    for (channel, kind) in &kept {
        let parent_id = match &channel.parent_id {
            Some(parent) if *kind != ChannelType::GuildCategory => {
                if kept_kinds.get(parent.as_str()) == Some(&ChannelType::GuildCategory) {
                    Some(parent.clone())
                } else {
                    moved_out += 1;
                    None
                }
            }
            _ => None,
        };
        let mut overwrites = Vec::new();
        unknown_overwrites += channel.overwrites_dropped;
        unreadable_bits += channel
            .overwrites
            .iter()
            .map(|overwrite| usize::from(overwrite.unreadable))
            .sum::<usize>();
        for overwrite in &channel.overwrites {
            match overwrite.kind {
                OverwriteKind::Member => member_overwrites += 1,
                OverwriteKind::Other => unknown_overwrites += 1,
                // `0` is always `@everyone` (`roleIdMap.set('0', …)`).
                OverwriteKind::Role
                    if overwrite.id != "0" && !kept_roles.contains(overwrite.id.as_str()) =>
                {
                    unknown_overwrites += 1;
                }
                OverwriteKind::Role => push_overwrite(
                    &mut overwrites,
                    &mut overwrites_over,
                    &mut missing,
                    overwrite,
                    everyone_id,
                ),
            }
        }
        let thread_only = matches!(kind, ChannelType::GuildForum | ChannelType::GuildMedia);
        let topic = channel.topic.as_deref().filter(|t| !t.is_empty()).map(|t| {
            let max = if thread_only {
                limits::FORUM_TOPIC_MAX
            } else {
                limits::TOPIC_MAX
            };
            let (topic, cut) = clip_utf16(t, max);
            topics_shortened += usize::from(cut);
            topic
        });
        let slowmode = channel
            .rate_limit_per_user
            .filter(|seconds| *seconds > 0)
            .map(|seconds| {
                let max = i64::from(limits::SLOWMODE_MAX);
                slowmode_lowered += usize::from(seconds > max);
                u32::try_from(seconds.min(max)).unwrap_or(limits::SLOWMODE_MAX)
            });
        let voice = *kind == ChannelType::GuildVoice;
        let thread_parent = matches!(
            kind,
            ChannelType::GuildText
                | ChannelType::GuildAnnouncement
                | ChannelType::GuildForum
                | ChannelType::GuildMedia
        );
        channels.push(TemplateChannel {
            id: channel.id.clone(),
            kind: u16::from(*kind),
            name: name(&channel.name, &mut names_shortened),
            topic,
            position: channel.position.clamp(0, limits::POSITION_MAX),
            parent_id,
            bitrate: voice
                .then(|| channel.bitrate.and_then(|b| u32::try_from(b).ok()))
                .flatten(),
            user_limit: voice
                .then(|| channel.user_limit.and_then(|l| u32::try_from(l).ok()))
                .flatten(),
            nsfw: channel.nsfw.then_some(true),
            rate_limit_per_user: slowmode,
            permission_overwrites: overwrites,
            available_tags: if thread_only {
                forum_tags(channel, &mut names_shortened)
            } else {
                Vec::new()
            },
            default_reaction_emoji: channel
                .default_reaction_emoji
                .clone()
                .filter(|emoji| thread_only && is_single_emoji(emoji))
                .map(|emoji_name| TemplateReactionEmoji { emoji_name }),
            default_sort_order: channel.default_sort_order.filter(|_| thread_only),
            default_forum_layout: channel.default_forum_layout.filter(|_| thread_only),
            default_tag_setting: channel
                .default_tag_setting
                .clone()
                .filter(|setting| thread_only && setting.len() <= limits::TAG_SETTING_MAX),
            default_thread_rate_limit_per_user: channel
                .default_thread_rate_limit_per_user
                .filter(|_| thread_parent),
            default_auto_archive_duration: channel
                .default_auto_archive_duration
                .filter(|_| thread_parent),
            flags: channel.flags.filter(|_| thread_only),
        });
    }

    let system_channel_id = source.system_channel_id.clone().filter(|id| {
        matches!(
            kept_kinds.get(id.as_str()),
            Some(ChannelType::GuildText | ChannelType::GuildAnnouncement)
        )
    });
    let request = TemplateSerializedGuild {
        name: clip_utf16(&source.name, limits::NAME_MAX).0,
        description: source.description.clone(),
        verification_level: source.verification_level,
        default_message_notifications: source.default_message_notifications,
        explicit_content_filter: source.explicit_content_filter,
        system_channel_id,
        afk_timeout: source.afk_timeout,
        system_channel_flags: source.system_channel_flags,
        roles,
        channels,
    };

    let mut left_out = Vec::new();
    if unsupported > 0 {
        left_out.push(LeftOut::UnsupportedChannels {
            names: unsupported_names,
            count: unsupported,
        });
    }
    if stages > 0 {
        left_out.push(LeftOut::StageAsVoice(stages));
    }
    left_out.extend(missing.left_out());
    for (count, entry) in [
        (
            member_overwrites,
            LeftOut::MemberOverwrites(member_overwrites),
        ),
        (
            unknown_overwrites,
            LeftOut::UnknownOverwrites(unknown_overwrites),
        ),
        (
            channels_dropped,
            LeftOut::ChannelsOverLimit {
                dropped: channels_dropped,
                limit: limits::MAX_CHANNELS,
            },
        ),
        (
            roles_dropped,
            LeftOut::RolesOverLimit {
                dropped: roles_dropped,
                limit: limits::MAX_ROLES,
            },
        ),
        (
            overwrites_over,
            LeftOut::OverwritesOverLimit(overwrites_over),
        ),
        (unreadable, LeftOut::Unreadable(unreadable)),
        (names_shortened, LeftOut::NamesShortened(names_shortened)),
        (topics_shortened, LeftOut::TopicsShortened(topics_shortened)),
        (slowmode_lowered, LeftOut::SlowmodeLowered(slowmode_lowered)),
        (moved_out, LeftOut::MovedOutOfCategory(moved_out)),
        (
            unreadable_bits,
            LeftOut::UnreadablePermissions(unreadable_bits),
        ),
    ] {
        if count > 0 {
            left_out.push(entry);
        }
    }

    let community_name = {
        let source_name = if source.name.trim().is_empty() {
            document.name.trim()
        } else {
            source.name.trim()
        };
        clip_utf16(source_name, limits::NAME_MAX).0
    };
    let (everyone_powers, administrator_roles) = powers(&request);
    ImportPlan {
        template_name: clip_utf16(&document.name, limits::NAME_MAX).0,
        community_name,
        channels: preview_channels(&request),
        roles: preview_roles(&request.roles),
        counts: counts(&request),
        left_out,
        request,
        everyone_powers,
        administrator_roles,
    }
}

/// What [`ImportPlan::everyone_powers`] and [`ImportPlan::administrator_roles`] say.
fn powers(request: &TemplateSerializedGuild) -> (Vec<&'static str>, Vec<String>) {
    let bits = |text: &Option<String>| text.as_deref().and_then(|t| t.parse::<u64>().ok());
    let mut everyone = request
        .roles
        .iter()
        .filter(|role| is_everyone(&role.name, &role.id))
        .filter_map(|role| bits(&role.permissions))
        .fold(0, |all, b| all | b);
    for channel in &request.channels {
        for overwrite in &channel.permission_overwrites {
            if overwrite.id == "0" {
                everyone |= overwrite.allow.parse::<u64>().unwrap_or(0);
            }
        }
    }
    let names = POWERFUL
        .iter()
        .filter(|p| everyone & p.bits() != 0)
        .filter_map(|p| {
            crate::admin::perm_spec::title(*p, crate::admin::perm_spec::PermissionScope::Guild)
        })
        .collect();
    let admin = Permissions::ADMINISTRATOR.bits();
    let administrators = request
        .roles
        .iter()
        .rev()
        .filter(|role| !is_everyone(&role.name, &role.id))
        .filter(|role| bits(&role.permissions).is_some_and(|b| b & admin != 0))
        .map(|role| role.name.clone())
        .collect();
    (names, administrators)
}

/// Adds a role overwrite, `@everyone`'s under id `0`; a later one for the same role replaces
/// the earlier (the server keeps one per role, `Map.set`).
fn push_overwrite(
    overwrites: &mut Vec<TemplateOverwrite>,
    over: &mut usize,
    missing: &mut MissingBits,
    overwrite: &fluxer_proto::models::template::SourceOverwrite,
    everyone: Option<&str>,
) {
    let id = if Some(overwrite.id.as_str()) == everyone {
        "0".to_owned()
    } else {
        overwrite.id.clone()
    };
    let entry = TemplateOverwrite {
        id,
        kind: 0,
        allow: missing.reduce(overwrite.allow).to_string(),
        deny: missing.reduce(overwrite.deny).to_string(),
    };
    if let Some(earlier) = overwrites.iter_mut().find(|earlier| earlier.id == entry.id) {
        *earlier = entry;
        return;
    }
    if overwrites.len() >= limits::MAX_ROLES {
        *over += 1;
        return;
    }
    overwrites.push(entry);
}

fn forum_tags(channel: &SourceChannel, names_shortened: &mut usize) -> Vec<TemplateForumTag> {
    channel
        .available_tags
        .iter()
        .filter(|tag| !tag.name.trim().is_empty())
        .take(limits::FORUM_TAGS_MAX)
        .map(|tag| {
            let (name, cut) = clip_utf16(&tag.name, limits::NAME_MAX);
            *names_shortened += usize::from(cut);
            TemplateForumTag {
                name,
                moderated: tag.moderated.then_some(true),
                emoji_name: tag
                    .emoji_name
                    .clone()
                    .filter(|emoji| is_single_emoji(emoji)),
            }
        })
        .collect()
}

/// The order of a channel list: by position, then by the template's order; inside a
/// category, text-like channels before voice ones.
/// `@everyone`'s overwrites are under id `0` ([`push_overwrite`]).
fn preview_channels(request: &TemplateSerializedGuild) -> Vec<PlanChannel> {
    let everyone = "0";
    let view = Permissions::VIEW_CHANNEL.bits();
    let entry = |channel: &TemplateChannel, nested: bool| PlanChannel {
        name: channel.name.clone(),
        kind: ChannelType::from(channel.kind),
        nested,
        nsfw: channel.nsfw == Some(true),
        private: channel.permission_overwrites.iter().any(|overwrite| {
            overwrite.id == everyone && overwrite.deny.parse::<u64>().is_ok_and(|d| d & view != 0)
        }),
    };
    let indexed: Vec<(usize, &TemplateChannel)> = request.channels.iter().enumerate().collect();
    let mut top: Vec<(usize, &TemplateChannel)> = indexed
        .iter()
        .copied()
        .filter(|(_, channel)| {
            channel.parent_id.is_none() && channel.kind != u16::from(ChannelType::GuildCategory)
        })
        .collect();
    sort_channels(&mut top);
    let mut categories: Vec<(usize, &TemplateChannel)> = indexed
        .iter()
        .copied()
        .filter(|(_, channel)| channel.kind == u16::from(ChannelType::GuildCategory))
        .collect();
    categories.sort_by_key(|(index, channel)| (channel.position, *index));
    let mut out: Vec<PlanChannel> = top
        .iter()
        .map(|(_, channel)| entry(channel, false))
        .collect();
    for (_, category) in categories {
        out.push(entry(category, false));
        let mut children: Vec<(usize, &TemplateChannel)> = indexed
            .iter()
            .copied()
            .filter(|(_, channel)| channel.parent_id.as_deref() == Some(category.id.as_str()))
            .collect();
        sort_channels(&mut children);
        out.extend(children.iter().map(|(_, channel)| entry(channel, true)));
    }
    out
}

/// By position, then the template's order; text-like channels before voice ones.
fn sort_channels(list: &mut [(usize, &TemplateChannel)]) {
    list.sort_by_key(|(index, channel)| {
        (
            channel.kind == u16::from(ChannelType::GuildVoice),
            channel.position,
            *index,
        )
    });
}

/// The roles highest first, without `@everyone`.
fn preview_roles(roles: &[TemplateRole]) -> Vec<PlanRole> {
    roles
        .iter()
        .rev()
        .filter(|role| !is_everyone(&role.name, &role.id))
        .map(|role| PlanRole {
            name: role.name.clone(),
            color: role.color.unwrap_or(0),
            hoist: role.hoist == Some(true),
        })
        .collect()
}

fn counts(request: &TemplateSerializedGuild) -> PlanCounts {
    let mut counts = PlanCounts::default();
    for channel in &request.channels {
        match channel.kind {
            0 | 5 => counts.text += 1,
            15 | 16 => counts.forum += 1,
            2 => counts.voice += 1,
            4 => counts.categories += 1,
            _ => {}
        }
    }
    counts.roles = request
        .roles
        .iter()
        .filter(|role| !is_everyone(&role.name, &role.id))
        .count();
    counts
}

// ---------------------------------------------------------------------------------------
// The import view's state (held by `invites::AddGuild`)
// ---------------------------------------------------------------------------------------

/// `THE_OTHER_PLATFORM`: the one place the product's name is written.
pub const OTHER_PLATFORM: &str = "Discord";

/// The longest template link kept as typed.
pub const LINK_MAX_CHARS: usize = 512;

/// The longest pasted document kept (the same cap as a fetched one, in bytes).
pub const PASTE_MAX_BYTES: usize = fluxer_proto::models::MAX_TEMPLATE_BYTES;

/// How long another lookup waits after a 429 that named no wait, and the longest wait
/// honoured.
pub const RATE_LIMIT_WAIT: std::time::Duration = std::time::Duration::from_secs(10);
pub const RATE_LIMIT_WAIT_MAX: std::time::Duration = std::time::Duration::from_secs(300);

/// "Import Discord template": the link, the paste fallback, the preview, the outcome.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TemplateImport {
    /// "Template link", as typed.
    pub link: String,
    /// Why the link view cannot go on, under the field.
    pub link_error: Option<String>,
    /// The template being fetched.
    pub fetching: Option<TemplateCode>,
    /// The paste fallback, when the template could not be fetched directly.
    pub paste: Option<PasteFallback>,
    /// The preview, once a document was read.
    pub plan: Option<Box<ImportPlan>>,
    /// "Remove these from @everyone": on for each new preview.
    pub strip_powers: bool,
    /// How the creation ended, when it did not simply open the new community.
    pub outcome: Option<ImportOutcome>,
}

/// The original's JSON step: open the template's address in the browser, paste what it
/// shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PasteFallback {
    pub code: TemplateCode,
    /// What was pasted.
    pub text: String,
    /// Its length in characters, counted when it was set.
    pub chars: usize,
    pub error: Option<String>,
    /// A direct lookup was tried and failed (`COULDN_T_LOAD_THE_TEMPLATE_AUTOMATICALLY`).
    pub direct_failed: bool,
}

/// How creating the community from the template ended, when it did not simply open it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ImportOutcome {
    /// The server refused the request (its words): it builds everything in that request,
    /// so nothing was created.
    Refused(String),
    /// No answer came back: the community may or may not exist.
    Unknown,
    /// The community exists with less than the preview listed.
    Partial {
        guild_id: fluxer_proto::Snowflake,
        channel_id: Option<fluxer_proto::Snowflake>,
        channels: (usize, usize),
        roles: (usize, usize),
    },
}

impl ImportOutcome {
    /// What the view says.
    #[must_use]
    pub fn text(&self) -> String {
        match self {
            Self::Refused(reason) => format!(
                "The community wasn't created: {reason} Nothing was created, so you can try again."
            ),
            Self::Unknown => "The server didn't answer, so the community may or may not have been \
                              created. Check your community list before trying again."
                .to_owned(),
            Self::Partial {
                channels: (channels, expected_channels),
                roles: (roles, expected_roles),
                ..
            } => format!(
                "The community was created, but not everything in the template is in it: \
                 {channels} of {expected_channels} channels and {roles} of {expected_roles} \
                 roles (@everyone included)."
            ),
        }
    }
}

/// The words for a failed lookup, and whether it falls back to pasting.
#[must_use]
pub fn fetch_error_text(error: fluxer_proto::models::TemplateFetchError) -> (String, bool) {
    use fluxer_proto::models::TemplateFetchError as E;
    match error {
        E::InvalidCode => (invalid_link_text(), false),
        E::NotFound => (
            format!(
                "We couldn't find that {OTHER_PLATFORM} template. Check the link and try again."
            ),
            false,
        ),
        E::RateLimited { .. } => (
            format!(
                "{OTHER_PLATFORM} is limiting template lookups right now. Try again in a moment."
            ),
            false,
        ),
        E::TooLarge => (
            format!("This {OTHER_PLATFORM} template is too large to import."),
            false,
        ),
        E::Unreadable => (unreadable_text(), false),
        E::Status(_) | E::Network => (String::new(), true),
    }
}

/// `PLEASE_ENTER_A_VALID_THE_OTHER_PLATFORM_TEMPLATE_URL_OR_DESCRIPTOR`.
#[must_use]
pub fn invalid_link_text() -> String {
    format!("Enter a valid {OTHER_PLATFORM} template URL or code.")
}

/// `THE_OTHER_PLATFORM_TEMPLATE_UNREADABLE_DESCRIPTOR`.
#[must_use]
pub fn unreadable_text() -> String {
    format!(
        "This {OTHER_PLATFORM} template couldn't be read. It may use a format Fluxer doesn't \
         support yet."
    )
}
