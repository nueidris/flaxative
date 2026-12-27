//! The community profile (Community profiles spec §3.5, §9.4; plan Task 3): the profile
//! members of `PATCH /guilds/{g}/members/@me`, answered as the fork's API does (as of the
//! fork's `main` at `ba98441b4`):
//!
//! - the schema (`packages/schema/src/domains/guild/GuildRequestSchemas.ts:132-171`,
//!   `MyGuildMemberUpdateRequest`): every member optional, absent is unchanged and `null`
//!   removes; `nick` 1–32 (a blank one is `null`), `bio` 1–320, `pronouns` 1–40, texts
//!   trimmed and counted in UTF-16 units as for the user's own profile (`profile_edit.rs`);
//!   `accent_color` 0 to `0xffffff`; `avatar` and `banner` base64, bare or as a `data:` URI;
//!   `profile_flags` an int32 (`GuildMemberProfileFlags`: `AVATAR_UNSET = 1`,
//!   `BANNER_UNSET = 2`);
//! - `nick` (`api/guild/services/member/GuildMemberOperationsService.ts:261-268, 297-299`):
//!   dropped silently without `CHANGE_NICKNAME`, then `403 COMMUNICATION_DISABLED` while the
//!   member is timed out;
//! - the account (`:717-720`, `api/user/AccountTier.ts:225`, `api/user/AccountLimit.ts:19`):
//!   a patch with any of the seven members needs the tier that may customise a profile (under
//!   the legacy limits an unverified account is `403 PROFILE_EMAIL_VERIFICATION_REQUIRED`, an
//!   unclaimed one `UNCLAIMED_ACCOUNTS_CAN_ONLY_SET_EMAIL_VIA_TOKEN` on `profile`; discovery's
//!   `features.interaction_tier = "enforced"` allows both) and an account that is not limited
//!   (`403 ACCOUNT_LIMITED`);
//! - a new avatar (fluxer PR 4799, `fb582ec5`): whatever the interaction tier, an unverified
//!   account is `403 PROFILE_EMAIL_VERIFICATION_REQUIRED`; an animated one without
//!   `feature_animated_avatar` is `ANIMATED_AVATARS_REQUIRE_PREMIUM` on `avatar`; `null` is
//!   always taken;
//! - `feature_per_guild_profiles` (`:721-741`, default 0): off, `banner`, `bio` and
//!   `accent_color` are dropped silently (`avatar` too with `drops_avatar`, an instance older
//!   than that PR); `nick`, `pronouns` and `profile_flags` are always taken;
//! - in the server's order (`:742-846`): `profile_flags` stored; the avatar and the banner each
//!   count against 25 per thirty minutes per community whenever they are sent (`null` too),
//!   then `prepareAssetUpload` (`api/infrastructure/EntityAssetService.ts:372-378`): over the
//!   account's `avatar_max_size` is `IMAGE_SIZE_EXCEEDS_LIMIT`, bytes the `image` crate cannot
//!   read (SVG aside) `INVALID_IMAGE_FORMAT`; the banner's grant (`feature_animated_banner`)
//!   is not checked; a changed bio, accent colour or
//!   pronouns counts against 25 per thirty minutes per community; past a limit the refusal is
//!   a validation error on that member (`AVATAR_CHANGED_TOO_MANY_TIMES` and its siblings);
//! - the answer is the member with its full user (`GuildModel.ts:131-139`: `profile_flags`
//!   left out when zero), and `GUILD_MEMBER_UPDATE` goes to the community when something
//!   changed.
//!
//! A picture's hash is the shared image helper's (`admin.rs`, through `profile_edit::upload`),
//! with `a_` when the bytes are a GIF. Nothing is applied unless the whole request passes.
//! Stored values and pictures last until the server stops; `GET /users/{id}/profile?guild_id=`
//! reflects them in `guild_member` and `guild_member_profile` (`UserMappers.ts:263-285`), and
//! the media routes (`guilds/{g}/users/{u}/avatars/{hash}.webp`, `…/banners/{hash}.webp`) serve
//! the uploaded bytes as sent (the real proxy converts them to WebP).
//!
//! `[community_profile]` of a scenario says whether the instance has per-community profiles,
//! the account's tier and limit, and, per community, whether the user may change their
//! nickname and whether they are timed out (written into `READY` when the server starts).
//!
//! Differences, deliberate: the content blocklist and the moderation scan are not served;
//! rate-limit counts are taken when a change is applied, not when it is attempted; `mention_flags`,
//! `mute`, `deaf` and the voice members are ignored on a profile patch. No value, picture or
//! path is logged; `Debug` of the stored state shows counts only.

use std::collections::HashMap;
use std::fmt;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use fluxer_proto::limits::FEATURE_PER_GUILD_PROFILES;
use fluxer_proto::{MEMBER_BIO_MAX, MEMBER_PRONOUNS_MAX, Permissions, Snowflake, Timestamp};
use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::chat::{Refused, snowflake};
use crate::permissions;
use crate::profile_edit::{
    Counter, PROFILE_CHANGES, PROFILE_WINDOW, Picture, PictureKind, Upload, accent_color,
    bounded_text, invalid_format, normalize, rate_limited, upload,
};
use crate::scenario::World;

/// `createStringType(1, 32)` of `nick`.
const NICK_MAX: usize = 32;
/// The members of `MyGuildMemberUpdateRequest` that make a profile patch
/// (`SELF_PROFILE_CUSTOMIZATION_FIELDS`, `GuildMemberOperationsService.ts:88-96`).
const PROFILE_MEMBERS: [&str; 7] = [
    "nick",
    "avatar",
    "banner",
    "bio",
    "pronouns",
    "accent_color",
    "profile_flags",
];
/// Members of a member `PATCH` that only moderation sends: with any of them the body is
/// `moderation.rs`'s.
const MODERATION_ONLY: [&str; 3] = ["roles", "communication_disabled_until", "timeout_reason"];
/// The account tiers a scenario may give (`AccountTierConstants.ts`).
const TIERS: [&str; 3] = [
    fluxer_proto::ACCOUNT_TIER_VERIFIED,
    fluxer_proto::ACCOUNT_TIER_UNVERIFIED,
    fluxer_proto::ACCOUNT_TIER_UNCLAIMED,
];
/// How long a `timed_out` member of a scenario stays timed out from the server's start.
const TIMEOUT_MS: i64 = 24 * 60 * 60 * 1000;

/// `[community_profile]` of a scenario.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CommunityProfileConfig {
    /// `feature_per_guild_profiles`: banners, bios and accent colours per community.
    #[serde(default)]
    pub(crate) per_guild_profiles: bool,
    /// An instance older than fluxer PR 4799: without `per_guild_profiles` the avatar is
    /// dropped silently too.
    #[serde(default)]
    pub(crate) drops_avatar: bool,
    /// The account's `account_tier` (`verified`, `unverified` or `unclaimed`); `None` keeps
    /// `READY`'s (none: verified).
    #[serde(default)]
    pub(crate) account_tier: Option<String>,
    /// Discovery's `features.interaction_tier` is `enforced`.
    #[serde(default)]
    pub(crate) interaction_tier_enforced: bool,
    /// The account's messaging is paused (`account_limited`).
    #[serde(default)]
    pub(crate) account_limited: bool,
    /// Per community (`[[community_profile.guild]]`).
    #[serde(default, rename = "guild")]
    pub(crate) guilds: Vec<GuildRule>,
}

/// `[[community_profile.guild]]`: the user in one community of `READY`.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct GuildRule {
    pub(crate) guild_id: Snowflake,
    /// `true` grants `CHANGE_NICKNAME` to `@everyone`; `false` takes it from `@everyone` and
    /// from every role the user holds; absent leaves the roles as they are.
    #[serde(default)]
    pub(crate) change_nickname: Option<bool>,
    /// The user is timed out there, for a day from the server's start.
    #[serde(default)]
    pub(crate) timed_out: bool,
}

impl CommunityProfileConfig {
    /// Writes the account and the communities' rules into `READY`; why it cannot, if so.
    pub(crate) fn prepare_ready(&self, ready: &mut Value) -> Result<(), String> {
        if let Some(tier) = &self.account_tier {
            if !TIERS.contains(&tier.as_str()) {
                return Err(format!("community_profile: unknown account tier {tier:?}"));
            }
            ready["user"]["account_tier"] = json!(tier);
        }
        if self.account_limited {
            ready["user"]["account_limited"] = json!(true);
        }
        let me = ready["user"]["id"].clone();
        for rule in &self.guilds {
            let Some(guild) = ready["guilds"]
                .as_array_mut()
                .into_iter()
                .flatten()
                .find(|guild| snowflake(&guild["id"]) == Some(rule.guild_id))
            else {
                return Err(format!(
                    "community_profile: the user is in no community {}",
                    rule.guild_id
                ));
            };
            let Some(member) = guild["members"]
                .as_array_mut()
                .into_iter()
                .flatten()
                .find(|member| member["user"]["id"] == me)
            else {
                return Err(format!(
                    "community_profile: the user has no member in {}",
                    rule.guild_id
                ));
            };
            if rule.timed_out {
                let until = now_ms()
                    .checked_add(TIMEOUT_MS)
                    .and_then(Timestamp::from_unix_millis)
                    .ok_or("community_profile: no clock")?;
                member["communication_disabled_until"] = json!(until.to_string());
            }
            let held: Vec<Value> = member["roles"].as_array().cloned().unwrap_or_default();
            let everyone = json!(rule.guild_id.to_string());
            for role in guild["roles"].as_array_mut().into_iter().flatten() {
                let is_everyone = role["id"] == everyone;
                let bits = role["permissions"]
                    .as_str()
                    .and_then(|raw| raw.parse::<u64>().ok())
                    .unwrap_or_default();
                let nickname = Permissions::CHANGE_NICKNAME.bits();
                let bits = match rule.change_nickname {
                    Some(true) if is_everyone => bits | nickname,
                    Some(false) if is_everyone || held.contains(&role["id"]) => bits & !nickname,
                    _ => continue,
                };
                role["permissions"] = json!(bits.to_string());
            }
        }
        Ok(())
    }
}

/// Says in the limit document's `default` rule whether the instance has per-community
/// profiles, and in `features` whether the interaction tier is enforced, so that what the
/// client resolves agrees with what this server takes.
pub(crate) fn announce_limits(well_known: &mut Value, config: &CommunityProfileConfig) {
    if config.interaction_tier_enforced {
        well_known["features"]["interaction_tier"] = json!("enforced");
    }
    if let Some(overrides) = crate::profile_edit::default_overrides(well_known) {
        overrides[FEATURE_PER_GUILD_PROFILES] = json!(u8::from(config.per_guild_profiles));
    }
}

/// Whether a member `PATCH` of `@me` is a profile patch: any of the seven members, and none
/// that only moderation sends.
pub(crate) fn is_profile_patch(body: &Value) -> bool {
    body.as_object().is_some_and(|fields| {
        PROFILE_MEMBERS.iter().any(|key| fields.contains_key(*key))
            && !MODERATION_ONLY.iter().any(|key| fields.contains_key(*key))
    })
}

/// Whether the body is the member menu's nickname change alone (recorded as before).
pub(crate) fn is_nick_only(body: &Value) -> bool {
    body.as_object()
        .is_some_and(|fields| fields.len() == 1 && fields.contains_key("nick"))
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|now| i64::try_from(now.as_millis()).ok())
        .unwrap_or(0)
}

/// What changed while the server runs, per community of the user.
#[derive(Default)]
pub(crate) struct MemberProfileState {
    /// The member's `bio` and `pronouns` (not in the member answer), by community.
    texts: HashMap<Snowflake, Map<String, Value>>,
    /// The members of the member set by a profile patch, by community.
    member: HashMap<Snowflake, Map<String, Value>>,
    /// Uploaded pictures by community, kind and hash.
    pictures: HashMap<(Snowflake, PictureKind, String), Picture>,
    /// When each counted change was made, by community and counter.
    changes: HashMap<(Snowflake, Counter), Vec<Instant>>,
}

impl fmt::Debug for MemberProfileState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Counts only: the values are the user's profile.
        f.debug_struct("MemberProfileState")
            .field("texts", &self.texts.len())
            .field("member", &self.member.len())
            .field("pictures", &self.pictures.len())
            .finish_non_exhaustive()
    }
}

impl MemberProfileState {
    /// The refusal when `counter` has no change left in its window in `guild`.
    fn check(&mut self, guild: Snowflake, counter: Counter) -> Result<(), Refused> {
        let now = Instant::now();
        let made = self.changes.entry((guild, counter)).or_default();
        made.retain(|at| now.duration_since(*at) < PROFILE_WINDOW);
        if made.len() < PROFILE_CHANGES {
            return Ok(());
        }
        let wait = made.first().map_or(PROFILE_WINDOW, |oldest| {
            PROFILE_WINDOW.saturating_sub(now.duration_since(*oldest))
        });
        Err(rate_limited(counter, wait))
    }

    /// The stored `bio` or `pronouns` of the member, `null` when never set here.
    fn text(&self, guild: Snowflake, key: &str) -> Value {
        self.texts
            .get(&guild)
            .and_then(|texts| texts.get(key))
            .cloned()
            .unwrap_or(Value::Null)
    }
}

/// The parsed members of the request, in the schema's order.
#[derive(Default)]
struct Members {
    nick: Option<Option<String>>,
    avatar: Option<Option<Upload>>,
    banner: Option<Option<Upload>>,
    bio: Option<Option<String>>,
    pronouns: Option<Option<String>>,
    accent_color: Option<Option<u32>>,
    profile_flags: Option<Option<u32>>,
}

impl Members {
    fn parse(fields: &Map<String, Value>) -> Result<Self, Refused> {
        let mut members = Self::default();
        if let Some(value) = fields.get("nick") {
            // `coerceBlankStringToNull`, then `createStringType(1, 32)`.
            members.nick = Some(match value {
                Value::String(text) if normalize(text).is_empty() => None,
                _ => bounded_text("nick", value, NICK_MAX)?,
            });
        }
        if let Some(value) = fields.get("avatar") {
            members.avatar = Some(upload("avatar", value)?);
        }
        if let Some(value) = fields.get("banner") {
            members.banner = Some(upload("banner", value)?);
        }
        if let Some(value) = fields.get("bio") {
            members.bio = Some(bounded_text("bio", value, MEMBER_BIO_MAX)?);
        }
        if let Some(value) = fields.get("pronouns") {
            members.pronouns = Some(bounded_text("pronouns", value, MEMBER_PRONOUNS_MAX)?);
        }
        if let Some(value) = fields.get("accent_color") {
            members.accent_color = Some(accent_color(value)?);
        }
        if let Some(value) = fields.get("profile_flags") {
            members.profile_flags = Some(match value {
                Value::Null => None,
                _ => Some(
                    value
                        .as_u64()
                        .and_then(|flags| u32::try_from(flags).ok())
                        .filter(|flags| i32::try_from(*flags).is_ok())
                        .ok_or_else(|| invalid_format("profile_flags"))?,
                ),
            });
        }
        Ok(members)
    }

    fn any(&self) -> bool {
        self.nick.is_some()
            || self.avatar.is_some()
            || self.banner.is_some()
            || self.bio.is_some()
            || self.pronouns.is_some()
            || self.accent_color.is_some()
            || self.profile_flags.is_some()
    }
}

/// A validated request: what to set and what to count, applied together.
#[derive(Default)]
struct Change {
    member: Vec<(&'static str, Value)>,
    texts: Vec<(&'static str, Value)>,
    pictures: Vec<(PictureKind, String, Picture)>,
    counted: Vec<Counter>,
}

fn email_verification_required() -> Refused {
    Refused::new(
        403,
        "PROFILE_EMAIL_VERIFICATION_REQUIRED",
        "Email verification is required for this action.",
    )
}

/// A member's `communication_disabled_until` still ahead.
fn timed_out(member: &Value) -> bool {
    member["communication_disabled_until"]
        .as_str()
        .and_then(|raw| raw.parse::<Timestamp>().ok())
        .is_some_and(|until| until.unix_millis() > now_ms())
}

/// Sets `key` on a member as the member answer has it: `profile_flags` left out when zero.
fn set_member_key(member: &mut Value, key: &str, value: &Value) {
    let Some(fields) = member.as_object_mut() else {
        return;
    };
    if key == "profile_flags" && (value.is_null() || *value == json!(0)) {
        fields.remove(key);
    } else {
        fields.insert(key.to_owned(), value.clone());
    }
}

impl World {
    /// `assertTierAllows(PROFILE_CUSTOMIZE)` and `assertAccountNotLimited`.
    fn check_account(&self) -> Result<(), Refused> {
        let config = &self.community_profile;
        let enforced = self.well_known["features"]["interaction_tier"] == "enforced";
        match config.account_tier.as_deref() {
            Some(fluxer_proto::ACCOUNT_TIER_UNVERIFIED) if !enforced => {
                return Err(email_verification_required());
            }
            Some(fluxer_proto::ACCOUNT_TIER_UNCLAIMED) if !enforced => {
                return Err(Refused::form(
                    "profile",
                    "UNCLAIMED_ACCOUNTS_CAN_ONLY_SET_EMAIL_VIA_TOKEN",
                ));
            }
            _ => {}
        }
        if config.account_limited {
            return Err(Refused::new(
                403,
                "ACCOUNT_LIMITED",
                "Messaging is paused on your account. Check your email for a quick step to continue.",
            ));
        }
        Ok(())
    }

    /// `PATCH /guilds/{guild}/members/@me` with profile members: the member with its full
    /// user, and `GUILD_MEMBER_UPDATE` when something changed.
    pub(crate) fn update_own_member_profile(
        &self,
        guild: Snowflake,
        body: &Value,
    ) -> Result<Value, Refused> {
        let fields = body.as_object().ok_or_else(|| invalid_format("body"))?;
        let mut members = Members::parse(fields)?;
        let mut mutable = self.lock();
        let view = self.admin_guild(&mutable, guild)?;
        let current = permissions::member(&view, self.me_id)
            .cloned()
            .ok_or_else(|| {
                Refused::new(
                    404,
                    "UNKNOWN_MEMBER",
                    "Member wasn't found in this community.",
                )
            })?;
        if members.nick.is_some()
            && !permissions::guild_permissions(&view, self.me_id)
                .contains(Permissions::CHANGE_NICKNAME)
        {
            members.nick = None;
        }
        if members.nick.is_some() && timed_out(&current) {
            return Err(Refused::new(
                403,
                "COMMUNICATION_DISABLED",
                "Communication is disabled.",
            ));
        }
        if members.any() {
            self.check_account()?;
        }
        let per_guild = self.community_profile.per_guild_profiles;
        if self.community_profile.drops_avatar && !per_guild {
            members.avatar = None;
        }
        if let Some(Some(upload)) = &members.avatar {
            if self.community_profile.account_tier.as_deref()
                == Some(fluxer_proto::ACCOUNT_TIER_UNVERIFIED)
            {
                return Err(email_verification_required());
            }
            if upload.animated && !self.profile_config.animated_avatar {
                return Err(Refused::form_message(
                    "avatar",
                    "ANIMATED_AVATARS_REQUIRE_PREMIUM",
                    "Animated avatars require Premium.",
                ));
            }
        }
        if !per_guild {
            members.banner = None;
            members.bio = None;
            members.accent_color = None;
        }

        // `updateSelfProfile`, in its order.
        let state = &mut mutable.member_profile;
        let mut change = Change::default();
        if let Some(nick) = members.nick {
            change.member.push(("nick", json!(nick)));
        }
        if let Some(flags) = members.profile_flags {
            change.member.push(("profile_flags", json!(flags)));
        }
        for (kind, key, counter, sent) in [
            (
                PictureKind::Avatar,
                "avatar",
                Counter::Avatar,
                members.avatar,
            ),
            (
                PictureKind::Banner,
                "banner",
                Counter::Banner,
                members.banner,
            ),
        ] {
            let Some(sent) = sent else {
                continue;
            };
            state.check(guild, counter)?;
            change.counted.push(counter);
            match sent {
                None => change.member.push((key, Value::Null)),
                Some(upload) => {
                    self.check_picture(key, &upload)?;
                    change.member.push((key, json!(upload.hash)));
                    change.pictures.push((kind, upload.hash, upload.picture));
                }
            }
        }
        if let Some(bio) = members.bio
            && json!(bio) != state.text(guild, "bio")
        {
            state.check(guild, Counter::Bio)?;
            change.counted.push(Counter::Bio);
            change.texts.push(("bio", json!(bio)));
        }
        if let Some(color) = members.accent_color
            && json!(color) != current["accent_color"]
        {
            state.check(guild, Counter::AccentColor)?;
            change.counted.push(Counter::AccentColor);
            change.member.push(("accent_color", json!(color)));
        }
        if let Some(pronouns) = members.pronouns
            && json!(pronouns) != state.text(guild, "pronouns")
        {
            state.check(guild, Counter::Pronouns)?;
            change.counted.push(Counter::Pronouns);
            change.texts.push(("pronouns", json!(pronouns)));
        }

        // Everything passed: apply.
        let now = Instant::now();
        for counter in change.counted {
            state.changes.entry((guild, counter)).or_default().push(now);
        }
        for (kind, hash, picture) in change.pictures {
            state.pictures.insert((guild, kind, hash), picture);
        }
        let mut texts_changed = false;
        let texts = state.texts.entry(guild).or_default();
        for (key, value) in change.texts {
            texts_changed |= texts.get(key).unwrap_or(&Value::Null) != &value;
            texts.insert(key.to_owned(), value);
        }
        let mut member = current.clone();
        let touched = state.member.entry(guild).or_default();
        for (key, value) in change.member {
            set_member_key(&mut member, key, &value);
            touched.insert(key.to_owned(), value);
        }
        drop(mutable);
        let member_changed = member != current;
        if member_changed {
            self.store_member(guild, &member);
        }
        let event = self.full_member(guild, &member);
        if member_changed || texts_changed {
            self.dispatch("GUILD_MEMBER_UPDATE", event.clone());
        }
        let mut answer = event;
        if let Some(fields) = answer.as_object_mut() {
            fields.remove("guild_id");
        }
        Ok(answer)
    }

    /// `GET /users/{id}/profile?guild_id=` of the user with the changes made since the
    /// server started: `guild_member` and `guild_member_profile`.
    pub(crate) fn overlay_member_profile(
        &self,
        user: Snowflake,
        guild: Option<Snowflake>,
        profile: &mut Value,
    ) {
        let Some(guild) = guild else {
            return;
        };
        if user != self.me_id || !profile["guild_member"].is_object() {
            return;
        }
        let mutable = self.lock();
        let state = &mutable.member_profile;
        if let Some(touched) = state.member.get(&guild) {
            for (key, value) in touched {
                set_member_key(&mut profile["guild_member"], key, value);
                if matches!(key.as_str(), "banner" | "accent_color")
                    && profile["guild_member_profile"].is_object()
                {
                    profile["guild_member_profile"][key] = value.clone();
                }
            }
        }
        if let Some(texts) = state.texts.get(&guild)
            && profile["guild_member_profile"].is_object()
        {
            for (key, value) in texts {
                profile["guild_member_profile"][key] = value.clone();
            }
        }
    }

    /// The uploaded member picture a media path names
    /// (`guilds/{g}/users/{u}/avatars/{hash}.webp`, `…/banners/…`): its content type and bytes.
    pub(crate) fn member_picture(&self, path: &str) -> Option<(String, Vec<u8>)> {
        let segments: Vec<&str> = path.trim_start_matches('/').split('/').collect();
        let ["guilds", guild, "users", owner, kind, file] = segments.as_slice() else {
            return None;
        };
        let kind = match *kind {
            "avatars" => PictureKind::Avatar,
            "banners" => PictureKind::Banner,
            _ => return None,
        };
        if *owner != self.me_id.to_string() {
            return None;
        }
        let guild: Snowflake = guild.parse().ok()?;
        let hash = file.strip_suffix(".webp")?;
        let mutable = self.lock();
        let picture = mutable
            .member_profile
            .pictures
            .get(&(guild, kind, hash.to_owned()))?;
        Some((picture.content_type.clone(), picture.bytes.clone()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_patches_are_told_from_moderation() {
        assert!(is_profile_patch(&json!({"nick": "x"})));
        assert!(is_profile_patch(&json!({"bio": null})));
        assert!(!is_profile_patch(&json!({"mute": true})));
        assert!(!is_profile_patch(
            &json!({"nick": "x", "communication_disabled_until": null})
        ));
        assert!(!is_profile_patch(&json!({"roles": []})));
        assert!(is_nick_only(&json!({"nick": null})));
        assert!(!is_nick_only(&json!({"nick": "x", "bio": "y"})));
    }

    #[test]
    fn state_debug_shows_counts_only() {
        let mut state = MemberProfileState::default();
        state
            .texts
            .entry(Snowflake(1))
            .or_default()
            .insert("bio".to_owned(), json!("secret-member-bio-mark"));
        let shown = format!("{state:?}");
        assert!(!shown.contains("secret-member-bio-mark"), "{shown}");
    }

    #[test]
    fn flags_of_zero_are_left_out() {
        let mut member = json!({"profile_flags": 3});
        set_member_key(&mut member, "profile_flags", &Value::Null);
        assert!(member.get("profile_flags").is_none());
        set_member_key(&mut member, "profile_flags", &json!(2));
        assert_eq!(member["profile_flags"], 2);
        set_member_key(&mut member, "profile_flags", &json!(0));
        assert!(member.get("profile_flags").is_none());
    }

    #[test]
    fn unknown_tiers_and_guilds_are_refused() {
        let mut ready = json!({"user": {"id": "1"}, "guilds": []});
        let config = CommunityProfileConfig {
            account_tier: Some("gold".to_owned()),
            ..CommunityProfileConfig::default()
        };
        assert!(config.prepare_ready(&mut ready).is_err());
        let config = CommunityProfileConfig {
            guilds: vec![GuildRule {
                guild_id: Snowflake(5),
                change_nickname: Some(true),
                timed_out: false,
            }],
            ..CommunityProfileConfig::default()
        };
        assert!(config.prepare_ready(&mut ready).is_err());
    }

    #[test]
    fn nickname_rules_change_the_roles() {
        let mut ready = json!({
            "user": {"id": "1"},
            "guilds": [{
                "id": "10",
                "roles": [
                    {"id": "10", "permissions": "0"},
                    {"id": "11", "permissions": (1_u64 << 26).to_string()},
                ],
                "members": [{"user": {"id": "1"}, "roles": ["11"]}],
            }],
        });
        let rule = |change_nickname, timed_out| CommunityProfileConfig {
            guilds: vec![GuildRule {
                guild_id: Snowflake(10),
                change_nickname,
                timed_out,
            }],
            ..CommunityProfileConfig::default()
        };
        rule(Some(true), false).prepare_ready(&mut ready).unwrap();
        assert_eq!(
            ready["guilds"][0]["roles"][0]["permissions"],
            (1_u64 << 26).to_string()
        );
        rule(Some(false), true).prepare_ready(&mut ready).unwrap();
        assert_eq!(ready["guilds"][0]["roles"][0]["permissions"], "0");
        assert_eq!(ready["guilds"][0]["roles"][1]["permissions"], "0");
        assert!(timed_out(&ready["guilds"][0]["members"][0]));
    }
}
