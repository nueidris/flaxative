//! The community draft's rules (Community profiles plan Task 5; spec §5.3–§5.6): what the
//! account may edit in a community, the draft filled from the server, one edit, the trimmed
//! dirty test, and the save's request with only the changed members.
//!
//! Everything here is pure: the reducer (Task 6) feeds it the profile answer, the member, the
//! rights and the user's actions.

use fluxer_proto::models::{MemberProfilePatch, MemberUpdateRequest};
use fluxer_proto::{
    GuildMember, MEMBER_AVATAR_UNSET, MEMBER_BANNER_UNSET, MEMBER_BIO_MAX, MEMBER_PRONOUNS_MAX,
    UserProfileResponse,
};

use super::{AssetChoice, AssetMode, CommunityDraft, CommunityField};
use crate::admin::form::{Form, ImageValue};
use crate::chat::port::FileRef;
use crate::profile_edit::form::cut_utf16;
use crate::profile_edit::{ImageNotice, ImageSlot, ProfileLimits, images};

/// The 24 bits of a colour.
const COLOR_MASK: u32 = 0x00ff_ffff;

/// What the account may edit in this community (spec §5.3, §5.4, §5.5).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CommunityRights {
    /// `feature_per_guild_profiles` ([`per_guild_profiles`](crate::profile_edit::limits::per_guild_profiles)):
    /// without it the server drops `banner`, `bio` and `accent_color`.
    pub per_guild: bool,
    /// A new avatar may be set ([`community_avatar`](crate::profile_edit::limits::community_avatar)).
    pub avatar: bool,
    /// `CHANGE_NICKNAME` in the community and not timed out: without it the server drops or
    /// refuses `nick`.
    pub nickname: bool,
    /// The account's profile limits.
    pub limits: ProfileLimits,
}

impl CommunityRights {
    /// "Use custom image" for the avatar: not tied to per-community profiles nor to
    /// `feature_animated_avatar`, which [`images::check`] asks of an animated file.
    #[must_use]
    pub fn custom_avatar(&self) -> bool {
        self.avatar
    }

    /// "Use custom image" for the banner: with per-community profiles and
    /// `feature_animated_banner`, the key of any banner (spec §5.4, Q4).
    #[must_use]
    pub fn custom_banner(&self) -> bool {
        self.per_guild && self.limits.banner
    }

    /// The longest community bio, in UTF-16 units: the account's, at most the member
    /// schema's 320 (spec §5.3).
    #[must_use]
    pub fn bio_max(&self) -> usize {
        self.limits.bio_max.min(MEMBER_BIO_MAX)
    }
}

/// The server's values (spec §5.3 "Filled with", `MyProfileTab.tsx:332-345`): the member's
/// nickname, the member profile's pronouns and bio (empty when `null`), the community's
/// colour else `global_accent`, and each picture's choice by
/// `createProfileAssetRemoteStateFromFlags` (the flag, else the hash, else the global one).
/// The banner's hash is the member's, else the member profile's. `None` when the answer has
/// no member or no member profile (spec §5.2). Unknown flag bits are ignored.
#[must_use]
pub fn from_profile(
    profile: &UserProfileResponse,
    global_accent: Option<u32>,
) -> Option<CommunityDraft> {
    let member = profile.guild_member.as_ref()?;
    let member_profile = profile.guild_member_profile.as_ref()?;
    let flags = member.profile_flags.unwrap_or(0);
    Some(CommunityDraft {
        nick: member.nick.clone().unwrap_or_default(),
        pronouns: member_profile.pronouns.clone().unwrap_or_default(),
        bio: member_profile.bio.clone().unwrap_or_default(),
        accent_color: member_profile.accent_color.or(global_accent),
        avatar: choice(flags & MEMBER_AVATAR_UNSET != 0, member.avatar.as_deref()),
        banner: choice(
            flags & MEMBER_BANNER_UNSET != 0,
            member
                .banner
                .as_deref()
                .or(member_profile.banner.as_deref()),
        ),
    })
}

/// The member's part of the server's values over `old` (a `GUILD_MEMBER_UPDATE`, the save's
/// answer; spec §5.6, §5.7): the nickname, the pictures, the flags and the colour from
/// `member`; the pronouns and the bio, which a member does not carry, from `old`.
#[must_use]
pub fn with_member(
    old: &CommunityDraft,
    member: &GuildMember,
    global_accent: Option<u32>,
) -> CommunityDraft {
    let flags = member.profile_flags.unwrap_or(0);
    CommunityDraft {
        nick: member.nick.clone().unwrap_or_default(),
        pronouns: old.pronouns.clone(),
        bio: old.bio.clone(),
        accent_color: member.accent_color.or(global_accent),
        avatar: choice(flags & MEMBER_AVATAR_UNSET != 0, member.avatar.as_deref()),
        banner: choice(flags & MEMBER_BANNER_UNSET != 0, member.banner.as_deref()),
    }
}

/// A picture's choice from its flag and its hash.
fn choice(unset: bool, hash: Option<&str>) -> AssetChoice {
    match hash {
        _ if unset => AssetChoice::Unset,
        Some(hash) => AssetChoice::Custom(ImageValue::Server(Some(hash.to_owned()))),
        None => AssetChoice::Inherit,
    }
}

/// Whether a save that changed the avatar from `before` to `sent` left it as it was, `after`
/// being the server's answer: an instance older than fluxer PR 4799 drops the avatar without
/// `feature_per_guild_profiles` (`per_guild`) and still answers with success. With
/// `per_guild` an unchanged hash is the same picture sent again.
#[must_use]
pub fn avatar_dropped(
    before: &AssetChoice,
    sent: &AssetChoice,
    after: &AssetChoice,
    per_guild: bool,
) -> bool {
    sent != before && (sent.mode() != after.mode() || (!per_guild && same_picture(before, after)))
}

/// Whether two of the server's choices are the same custom picture; the answer may leave out
/// the `a_` of an animated hash.
fn same_picture(a: &AssetChoice, b: &AssetChoice) -> bool {
    let hash = |choice: &AssetChoice| match choice {
        AssetChoice::Custom(ImageValue::Server(Some(hash))) => {
            Some(hash.strip_prefix("a_").unwrap_or(hash).to_owned())
        }
        _ => None,
    };
    hash(a).is_some_and(|a| hash(b) == Some(a))
}

/// Whether the form holds a change: the draft differs from the server's value once the
/// three texts are trimmed (as the global form, `MyProfileTab.tsx:438`).
#[must_use]
pub fn dirty(form: &Form<CommunityDraft>) -> bool {
    trimmed(&form.draft) != trimmed(&form.server)
}

fn trimmed(draft: &CommunityDraft) -> CommunityDraft {
    CommunityDraft {
        nick: draft.nick.trim().to_owned(),
        pronouns: draft.pronouns.trim().to_owned(),
        bio: draft.bio.trim().to_owned(),
        accent_color: draft.accent_color,
        avatar: draft.avatar.clone(),
        banner: draft.banner.clone(),
    }
}

/// One edit (spec §5.3, §5.4). The nickname is cut at 32 UTF-16 units, the pronouns at 40,
/// the bio at [`CommunityRights::bio_max`], never inside a character; the colour is kept to
/// 24 bits. "Use global profile" and "Don't show" always apply; "Use custom image" changes
/// nothing (the page opens the source picker, plan Decision 5); a picked picture that passes
/// [`images::check`] becomes `Custom(Picked(file))`.
///
/// An edit the rights forbid changes nothing (spec §5.5: what the server would drop never
/// becomes dirty): the nickname without [`CommunityRights::nickname`]; the bio and the colour
/// without per-community profiles; a picked avatar without
/// [`CommunityRights::custom_avatar`]; a picked banner without
/// [`CommunityRights::custom_banner`].
///
/// # Errors
///
/// The [`ImageNotice`] of a refused picture; the draft is left alone.
pub fn edit(
    draft: &mut CommunityDraft,
    field: &CommunityField,
    rights: &CommunityRights,
) -> Result<(), ImageNotice> {
    match field {
        CommunityField::Nick(text) if rights.nickname => {
            draft.nick = cut_utf16(text, MemberUpdateRequest::NICK_MAX);
        }
        CommunityField::Pronouns(text) => draft.pronouns = cut_utf16(text, MEMBER_PRONOUNS_MAX),
        CommunityField::Bio(text) if rights.per_guild => {
            draft.bio = cut_utf16(text, rights.bio_max());
        }
        CommunityField::AccentColor(color) if rights.per_guild => {
            draft.accent_color = color.map(|color| color & COLOR_MASK);
        }
        CommunityField::AvatarMode(mode) => set_mode(&mut draft.avatar, *mode),
        CommunityField::BannerMode(mode) => set_mode(&mut draft.banner, *mode),
        CommunityField::Avatar(file) if rights.custom_avatar() => {
            images::check(file, ImageSlot::Avatar, &rights.limits)?;
            draft.avatar = AssetChoice::Custom(ImageValue::Picked(file.clone()));
        }
        CommunityField::Banner(file) if rights.custom_banner() => {
            images::check(file, ImageSlot::Banner, &rights.limits)?;
            draft.banner = AssetChoice::Custom(ImageValue::Picked(file.clone()));
        }
        CommunityField::Nick(_)
        | CommunityField::Bio(_)
        | CommunityField::AccentColor(_)
        | CommunityField::Avatar(_)
        | CommunityField::Banner(_) => {}
    }
    Ok(())
}

/// "Use global profile" and "Don't show"; "Use custom image" waits for the picture.
fn set_mode(choice: &mut AssetChoice, mode: AssetMode) {
    match mode {
        AssetMode::Inherit => *choice = AssetChoice::Inherit,
        AssetMode::Unset => *choice = AssetChoice::Unset,
        AssetMode::Custom => {}
    }
}

/// The `profile_flags` the draft implies (`MyProfileTab.tsx:471-477`): [`MEMBER_AVATAR_UNSET`]
/// for an `Unset` avatar, [`MEMBER_BANNER_UNSET`] for an `Unset` banner.
#[must_use]
pub fn flags(draft: &CommunityDraft) -> u32 {
    let mut flags = 0;
    if draft.avatar == AssetChoice::Unset {
        flags |= MEMBER_AVATAR_UNSET;
    }
    if draft.banner == AssetChoice::Unset {
        flags |= MEMBER_BANNER_UNSET;
    }
    flags
}

/// The request of a save (spec §5.6): the members where `draft` differs from `server`, and
/// the picked files, whose members the runtime fills with their `data:` URIs.
///
/// - A text goes trimmed, `null` when empty, and only when it differs after trimming.
/// - The colour, when changed, goes as `null` when it equals `global_accent` (or is `None`),
///   else as the value (`MyProfileTab.tsx:469-470`).
/// - A picture whose choice changed: a picked file is the request's file (the member stays
///   absent); "Use global profile" and "Don't show" send `null` (`getProfileAssetUploadPatch`).
/// - `profile_flags` travels when [`flags`] differ between the two, `null` when zero.
#[must_use]
pub fn request(
    draft: &CommunityDraft,
    server: &CommunityDraft,
    global_accent: Option<u32>,
) -> (MemberProfilePatch, Option<FileRef>, Option<FileRef>) {
    let text = |draft: &str, server: &str| {
        let draft = draft.trim();
        (draft != server.trim()).then(|| (!draft.is_empty()).then(|| draft.to_owned()))
    };
    let draft_flags = flags(draft);
    let mut patch = MemberProfilePatch {
        nick: text(&draft.nick, &server.nick),
        pronouns: text(&draft.pronouns, &server.pronouns),
        bio: text(&draft.bio, &server.bio),
        accent_color: (draft.accent_color != server.accent_color).then(|| {
            draft
                .accent_color
                .filter(|color| Some(*color) != global_accent)
        }),
        profile_flags: (draft_flags != flags(server))
            .then_some((draft_flags != 0).then_some(draft_flags)),
        ..MemberProfilePatch::default()
    };
    let avatar = picture(&draft.avatar, &server.avatar, &mut patch.avatar);
    let banner = picture(&draft.banner, &server.banner, &mut patch.banner);
    (patch, avatar, banner)
}

/// One picture's part of the request.
fn picture(
    draft: &AssetChoice,
    server: &AssetChoice,
    member: &mut Option<Option<String>>,
) -> Option<FileRef> {
    if draft == server {
        return None;
    }
    match draft {
        AssetChoice::Custom(ImageValue::Picked(file)) => Some(file.clone()),
        AssetChoice::Inherit | AssetChoice::Unset => {
            *member = Some(None);
            None
        }
        // A hash the server does not have for this member cannot be sent back to it; no edit
        // puts one in the draft.
        AssetChoice::Custom(ImageValue::Server(_)) => None,
    }
}
