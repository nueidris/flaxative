//! Settings → Profile as the UI draws it (Profile spec §6, §8): the page, the
//! unsaved-changes bar, the preview card and the username modal.
//!
//! The page shows the form's draft (else the server's values), the bar shows while the form
//! is dirty by the trimmed test of [`profile_edit::dirty`](crate::profile_edit::dirty), and
//! the preview is the own popout with the draft over it (Profile plan Task 5); Task 6 fills
//! the username modal.
//!
//! In a community scope (Community profiles 7, #1092; spec §5.8, §5.11, §9.2) the page is
//! [`community`]'s, the bar is the community form's and the preview is the own popout in
//! that community with the community draft over it; [`scope_row`] is the "Profile type"
//! selector above both.

use std::fmt;

use fluxer_proto::{Snowflake, UserPrivate};

use crate::App;
use crate::admin::form::ImageValue;
use crate::media_urls::{
    self, AVATAR_SIZE_DEFAULT, Avatar, MediaImage, PROFILE_BANNER_SIZE_POPOUT, default_avatar_index,
};
use crate::profile_edit::community::draft::{self, CommunityRights};
use crate::profile_edit::community::{
    AssetChoice, AssetMode, CommunityDraft, CommunityEdit, CommunityFieldErrors, CommunityLoad,
    ProfileScope,
};
use crate::profile_edit::username::{RuleState, can_submit, rules};
use crate::profile_edit::{ImageNotice, ProfileDraft, ProfileLimits, TextLen, limits};
use crate::profiles::{ProfileAnchor, ProfileKey};
use crate::selectors::profile::{self, ProfilePopout};
use crate::session::Auth;

/// The Profile tab's fields, rows and buttons.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct ProfilePage {
    /// The username row.
    pub username: UsernameRow,
    /// The display name field.
    pub global_name: String,
    /// The display name's placeholder: the username.
    pub global_name_placeholder: String,
    pub pronouns: String,
    pub bio: String,
    /// The bio's length in UTF-16 units, for the counter.
    pub bio_length: usize,
    /// `None` is the default colour.
    pub accent_color: Option<u32>,
    /// "Remove avatar" shows.
    pub has_avatar: bool,
    /// "Remove banner" shows.
    pub has_banner: bool,
    /// What the account may do: the banner row, the bio's maximum, the avatar's size.
    pub limits: ProfileLimits,
    /// A refused picture's alert.
    pub notice: Option<ImageNotice>,
    /// Profile local time's IANA time zone, `None` when not set (#1094).
    pub timezone: Option<String>,
    /// Who may see the local time (`ProfileFieldPrivacyFlags`).
    pub timezone_privacy: u32,
    /// Why the form is disabled (an unclaimed or unconfirmed account, or one whose
    /// messaging is paused, #1099): the section's line in place of its description. `None`
    /// while it may be edited.
    pub locked: Option<&'static str>,
    /// The "Unclaimed account" alert above the form: its text.
    pub unclaimed: Option<&'static str>,
    /// The last save's refusal under its fields (#1560).
    pub errors: crate::profile_edit::FieldErrors,
    /// The "Badges" section (#1095).
    pub badges: BadgesSection,
}

/// `VERIFY_YOUR_EMAIL_BEFORE_EDITING_YOUR_PROFILE_YOU_DESCRIPTOR` (`MyProfileTab.tsx:109`).
pub const CONFIRM_EMAIL_TO_EDIT: &str =
    "Confirm your email before editing your profile. You can still preview it here.";
/// `accountGateReason` for `PROFILE_CUSTOMIZE` (`AccountGatePresentation.tsx:129, 247, 456`).
pub const ADD_EMAIL_TO_EDIT: &str = "Add an email to edit your profile.";
pub const ADD_EMAIL_AND_PASSWORD_TO_EDIT: &str =
    "Add an email and a password to edit your profile.";
pub const SET_PASSWORD_TO_EDIT: &str = "Set a password to edit your profile.";
/// `ACCOUNT_LIMITED_NOTICE_DESCRIPTOR` (`AccountLimitUtils.ts:10`).
pub const ACCOUNT_LIMITED: &str =
    "Messaging is paused on your account. Check your email for a quick step to continue.";
/// `UnclaimedAccountAlert.tsx`: the title, and its text by what the account needs
/// (`AccountGatePresentation.tsx:545-581`).
pub const UNCLAIMED_ACCOUNT: &str = "Unclaimed account";
pub const UNCLAIMED_ADD_EMAIL: &str =
    "This account is unclaimed. Add an email to sign in on other devices.";
pub const UNCLAIMED_SET_PASSWORD: &str =
    "This account has no password yet. Set a password to sign in on other devices.";
pub const UNCLAIMED_USERNAME: &str = "Your account is not yet claimed. Without a username and \
     password, you won't be able to sign in from other devices and you could lose access to \
     your account. Claim your account now to secure it.";

/// What a restricted account still needs (`resolveVerificationNeed`): an unverified one
/// confirms its email; an unclaimed one sets a password where people sign in with a
/// username or it has an email, else adds an email.
fn resolved_need(tier: &str, username_sign_in: bool, has_email: bool) -> Option<&'static str> {
    match tier {
        fluxer_proto::ACCOUNT_TIER_UNVERIFIED => {
            Some(fluxer_proto::VERIFICATION_NEED_CONFIRM_EMAIL)
        }
        fluxer_proto::ACCOUNT_TIER_UNCLAIMED if username_sign_in || has_email => {
            Some(fluxer_proto::VERIFICATION_NEED_SET_PASSWORD)
        }
        fluxer_proto::ACCOUNT_TIER_UNCLAIMED => Some(fluxer_proto::VERIFICATION_NEED_ADD_EMAIL),
        _ => None,
    }
}

/// The profile's account gates (`MyProfileTab.tsx:262-265, 742-755`, `canPerform` with
/// `PROFILE_CUSTOMIZE`, #1099): the line that replaces the section's description while the
/// form is disabled, and the "Unclaimed account" alert's text. Under the legacy limits an
/// unclaimed or unverified account may not edit its profile (the enforced ones allow it);
/// an account whose messaging is paused may not either. The account's tier is the server's
/// `account_tier`; a server that does not send it gates nothing.
#[must_use]
pub fn gates(app: &App, me: &UserPrivate) -> (Option<&'static str>, Option<&'static str>) {
    let session = &app.session;
    let tier = me
        .account_tier
        .as_deref()
        .unwrap_or(fluxer_proto::ACCOUNT_TIER_VERIFIED);
    let has_email = me.email.is_some();
    let denied = (!session.interaction_tier_enforced)
        .then(|| resolved_need(tier, session.username_sign_in, has_email))
        .flatten();
    let locked = match denied {
        Some(fluxer_proto::VERIFICATION_NEED_CONFIRM_EMAIL) => Some(CONFIRM_EMAIL_TO_EDIT),
        Some(fluxer_proto::VERIFICATION_NEED_ADD_EMAIL) if session.emails_enabled => {
            Some(ADD_EMAIL_TO_EDIT)
        }
        Some(fluxer_proto::VERIFICATION_NEED_ADD_EMAIL) => Some(ADD_EMAIL_AND_PASSWORD_TO_EDIT),
        Some(_) => Some(SET_PASSWORD_TO_EDIT),
        None => (me.account_limited == Some(true)).then_some(ACCOUNT_LIMITED),
    };
    // `getUnclaimedAccountPresentation`: the server's need while it is for this tier.
    let unclaimed = (tier == fluxer_proto::ACCOUNT_TIER_UNCLAIMED).then(|| {
        let need = me
            .verification_need
            .as_deref()
            .or_else(|| resolved_need(tier, session.username_sign_in, has_email));
        match need {
            Some(fluxer_proto::VERIFICATION_NEED_SET_PASSWORD) if session.username_sign_in => {
                UNCLAIMED_USERNAME
            }
            Some(fluxer_proto::VERIFICATION_NEED_SET_PASSWORD) => UNCLAIMED_SET_PASSWORD,
            _ => UNCLAIMED_ADD_EMAIL,
        }
    });
    (locked, unclaimed)
}

/// `BADGES_DESCRIPTION_DESCRIPTOR` and the section's other texts (`ProfileBadgeSettings.tsx`).
pub const BADGES: &str = "Badges";
pub const BADGES_DESCRIPTION: &str = "Choose which badges other people see on your profile.";
pub const NO_BADGES: &str = "You don't have any badges yet.";
pub const BADGES_LOAD_FAILED: &str = "Your badges couldn't be loaded.";
pub const TRY_AGAIN: &str = "Try again";
pub const VISIONARY_NUMBER_NEEDS_VISIONARY: &str =
    "Shown only when your Visionary badge is visible and not masked.";
/// `DEFAULT_PREMIUM_PRODUCT_NAME`: the instance names no other (`branding` is not read).
pub const PREMIUM_PRODUCT_NAME: &str = "Plutonium";

/// What the "Badges" section shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum BadgesSection {
    /// `Spinner`.
    #[default]
    Loading,
    /// "Your badges couldn't be loaded." and "Try again".
    Failed,
    /// "You don't have any badges yet."
    Empty,
    /// A row per badge held, in display order.
    Loaded(Vec<BadgeRow>),
}

impl Eq for BadgesSection {}

/// A badge's row: its art, its label and its switch ("Show {label} on your profile"), then
/// its variants while it is shown.
#[derive(Clone, Debug, PartialEq)]
pub struct BadgeRow {
    pub key: String,
    /// The art, the label and the link, as the popout draws the badge.
    pub badge: profile::ProfileBadgeView,
    /// The switch: shown to other people.
    pub shown: bool,
    /// The switch can be used: not for the Visionary number while the Visionary badge is
    /// hidden or masked, which then says why ([`VISIONARY_NUMBER_NEEDS_VISIONARY`]).
    pub enabled: bool,
    pub needs_visionary: bool,
    pub variants: Vec<VariantRow>,
}

/// A variant switch under a shown badge.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VariantRow {
    pub variant: crate::profile_edit::badges::BadgeVariant,
    pub label: String,
    pub description: Option<String>,
    pub on: bool,
    /// The switch can be used: not while the account may not edit its profile (#1099).
    pub enabled: bool,
}

/// The variants of the badge `key` (`BADGE_VARIANTS`), its product named `product`.
fn variants_of(key: &str, values: crate::profile_edit::badges::BadgeVariants) -> Vec<VariantRow> {
    use crate::profile_edit::badges::BadgeVariant as V;
    let product = if key == "visionary" {
        "Visionary"
    } else {
        PREMIUM_PRODUCT_NAME
    };
    let purchase_date = VariantRow {
        variant: V::PremiumTimestampHidden,
        label: format!("Hide {product} purchase date"),
        description: Some(format!(
            "Remove when you first bought {product} from your badge"
        )),
        on: values.premium_badge_timestamp_hidden,
        enabled: true,
    };
    match key {
        "visionary" => vec![
            VariantRow {
                variant: V::PremiumMasked,
                label: "Mask Visionary as subscription".to_owned(),
                description: Some(
                    "Show your Visionary as a regular subscription instead".to_owned(),
                ),
                on: values.premium_badge_masked,
                enabled: true,
            },
            purchase_date,
        ],
        "plutonium" | "premium" => vec![purchase_date],
        "operator_pass" => vec![
            VariantRow {
                variant: V::OperatorPassTimestampHidden,
                label: "Hide when you got your Operator Pass".to_owned(),
                description: None,
                on: values.operator_pass_badge_timestamp_hidden,
                enabled: true,
            },
            VariantRow {
                variant: V::OperatorPassCountHidden,
                label: "Hide how many Operator Passes you have".to_owned(),
                description: None,
                on: values.operator_pass_badge_count_hidden,
                enabled: true,
            },
        ],
        _ => Vec::new(),
    }
}

/// The "Badges" section for `draft` (`ProfileBadgeSettings`, `BadgeList`).
fn badges_section(app: &App, draft: &ProfileDraft) -> BadgesSection {
    use crate::profile_edit::badges::BadgeList;
    let own = match &app.profile_edit.badges.list {
        BadgeList::Loading => return BadgesSection::Loading,
        BadgeList::Failed => return BadgesSection::Failed,
        BadgeList::Loaded(own) if own.is_empty() => return BadgesSection::Empty,
        BadgeList::Loaded(own) => own,
    };
    let static_cdn = match &app.session.auth {
        Auth::LoggedIn { endpoints, .. } => Some(endpoints.static_cdn.as_str()),
        _ => None,
    };
    let hidden = |key: &str| draft.hidden_badges.iter().any(|known| known == key);
    let plain: Vec<fluxer_proto::models::ProfileBadge> =
        own.iter().map(|own| own.badge.clone()).collect();
    let views = profile::badges(static_cdn, &plain);
    BadgesSection::Loaded(
        own.iter()
            .zip(views)
            .map(|(own, badge)| {
                let key = own.badge.key.clone();
                let shown = !hidden(&key);
                let needs_visionary = key == "visionary_number"
                    && (hidden("visionary") || draft.badge_variants.premium_badge_masked);
                BadgeRow {
                    variants: if shown {
                        variants_of(&key, draft.badge_variants)
                    } else {
                        Vec::new()
                    },
                    key,
                    badge,
                    shown,
                    enabled: !needs_visionary,
                    needs_visionary,
                }
            })
            .collect(),
    )
}

impl fmt::Debug for ProfilePage {
    /// Lengths, never the texts.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProfilePage")
            .field("username", &self.username)
            .field("global_name", &TextLen(&self.global_name))
            .field(
                "global_name_placeholder",
                &TextLen(&self.global_name_placeholder),
            )
            .field("pronouns", &TextLen(&self.pronouns))
            .field("bio", &TextLen(&self.bio))
            .field("bio_length", &self.bio_length)
            .field("accent_color", &self.accent_color)
            .field("has_avatar", &self.has_avatar)
            .field("has_banner", &self.has_banner)
            .field("limits", &self.limits)
            .field("notice", &self.notice)
            .field("timezone", &self.timezone.as_deref().map(TextLen))
            .field("timezone_privacy", &self.timezone_privacy)
            .field("locked", &self.locked)
            .field("unclaimed", &self.unclaimed)
            .field("errors", &self.errors)
            .field("badges", &self.badges)
            .finish()
    }
}

/// The username row of the page.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct UsernameRow {
    /// The username (or `username#0001` on an instance with tags).
    pub name: String,
    /// "Change username" shows: the instance has unique usernames (spec §6.4).
    pub can_change: bool,
}

impl fmt::Debug for UsernameRow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UsernameRow")
            .field("name", &TextLen(&self.name))
            .field("can_change", &self.can_change)
            .finish()
    }
}

/// The unsaved-changes bar of the settings screen (the shape of the community settings'
/// `BarModel`; the UI owns its strings).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProfileBar {
    /// The save is out: "Save changes" spins.
    pub saving: bool,
    /// The last save's failure, under the bar's text.
    pub error: Option<String>,
    /// Each new value flashes the bar.
    pub flash: u32,
}

/// The username modal.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct UsernameModel {
    /// The field.
    pub draft: String,
    /// The two live rules over the draft, with their state.
    pub rules: [RuleState; 2],
    /// The primary button answers: every rule met, a new name, nothing out.
    pub can_submit: bool,
    /// The request is out: the primary button spins.
    pub saving: bool,
    /// The server's refusal.
    pub error: Option<String>,
    /// The tag beside the username, on an instance with tags (#1093).
    pub tag: Option<TagField>,
    /// "Username already taken" over the modal: the `username#tag` found taken.
    pub reroll: Option<String>,
}

/// The username modal's tag field (#1093).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TagField {
    /// Four digits.
    pub discriminator: String,
    /// The account may choose its tag (`feature_custom_discriminator`).
    pub editable: bool,
    /// The read-only field's tooltip.
    pub note: Option<&'static str>,
    /// Why the typed tag cannot be sent.
    pub error: Option<&'static str>,
    /// "Customize your tag or keep it when changing your username" under the field.
    pub upsell: bool,
}

impl fmt::Debug for UsernameModel {
    /// Lengths, never the texts.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UsernameModel")
            .field("draft", &TextLen(&self.draft))
            .field("rules", &self.rules)
            .field("can_submit", &self.can_submit)
            .field("saving", &self.saving)
            .field("error", &self.error.as_deref().map(TextLen))
            .field("tag", &self.tag)
            .field("reroll", &self.reroll.as_deref().map(TextLen))
            .finish()
    }
}

/// The draft the page shows: the form's, else the server's.
fn shown_draft(app: &App, me: &UserPrivate) -> ProfileDraft {
    app.profile_edit
        .form
        .as_ref()
        .map_or_else(|| ProfileDraft::from_user(me), |form| form.draft.clone())
}

/// The Profile tab; the empty page while logged out.
#[must_use]
pub fn page(app: &App) -> ProfilePage {
    let Some(me) = app.session.user() else {
        return ProfilePage::default();
    };
    let draft = shown_draft(app, me);
    let partial = me.partial();
    let (locked, unclaimed) = gates(app, me);
    let mut badges = badges_section(app, &draft);
    // A locked form's badge switches are off too (`isProfileCustomizationLocked`, #1099).
    if locked.is_some()
        && let BadgesSection::Loaded(rows) = &mut badges
    {
        for row in rows {
            row.enabled = false;
            for variant in &mut row.variants {
                variant.enabled = false;
            }
        }
    }
    ProfilePage {
        username: UsernameRow {
            name: profile::user_tag(&partial, app.session.unique_usernames),
            // With tags too (#1093): the modal has the tag beside the name.
            can_change: true,
        },
        global_name_placeholder: me.username.clone(),
        bio_length: draft.bio.encode_utf16().count(),
        has_avatar: !matches!(draft.avatar, ImageValue::Server(None)),
        has_banner: !matches!(draft.banner, ImageValue::Server(None)),
        global_name: draft.global_name,
        pronouns: draft.pronouns,
        bio: draft.bio,
        accent_color: draft.accent_color,
        limits: limits(&app.session),
        notice: app.profile_edit.notice,
        timezone: draft.timezone,
        timezone_privacy: draft.timezone_privacy,
        locked,
        unclaimed,
        errors: app.profile_edit.errors.clone(),
        badges,
    }
}

/// The settings screen's unsaved-changes bar: `None` while the form of the scope is clean or
/// closed. In a community scope it is the community form's (spec §5.1).
#[must_use]
pub fn bar(app: &App) -> Option<ProfileBar> {
    let flash = app.profile_edit.flash;
    if let ProfileScope::Community(_) = app.profile_edit.scope {
        let form = scoped_edit(app)?.form.as_ref()?;
        return draft::dirty(form).then(|| ProfileBar {
            saving: form.saving,
            error: form.error.clone(),
            flash,
        });
    }
    let form = app.profile_edit.form.as_ref()?;
    crate::profile_edit::dirty(form).then(|| ProfileBar {
        saving: form.saving,
        error: form.error.clone(),
        flash,
    })
}

/// The preview card: the own popout without a guild, with the draft's texts and accent
/// colour over it. The pictures of a picked file are the UI's. In a community scope, the
/// own popout in that community with the community draft over it ([`community_preview`]).
#[must_use]
pub fn preview(app: &App) -> ProfilePopout {
    if let (ProfileScope::Community(guild_id), Some(me)) =
        (app.profile_edit.scope, app.session.user())
    {
        return community_preview(app, me, guild_id);
    }
    let Some(me) = app.session.user() else {
        return profile::model(
            app,
            ProfileKey {
                user_id: fluxer_proto::Snowflake(0),
                guild_id: None,
            },
            ProfileAnchor::default(),
        );
    };
    let mut card = profile::model(
        app,
        ProfileKey {
            user_id: me.id,
            guild_id: None,
        },
        ProfileAnchor::default(),
    );
    if let Some(form) = &app.profile_edit.form {
        let draft = &form.draft;
        let trimmed = |text: &str| {
            let text = text.trim();
            (!text.is_empty()).then(|| text.to_owned())
        };
        card.display_name = trimmed(&draft.global_name).unwrap_or_else(|| me.username.clone());
        card.pronouns = trimmed(&draft.pronouns);
        card.bio = trimmed(&draft.bio);
        // The pictures the server has for the draft: a removed one is gone, a picked one
        // is the UI's to draw over the server's.
        let mut partial = me.partial();
        if let ImageValue::Server(hash) = &draft.avatar {
            partial.avatar.clone_from(hash);
            if let Auth::LoggedIn { endpoints, .. } = &app.session.auth {
                card.avatar = media_urls::user_avatar(endpoints, &partial, AVATAR_SIZE_DEFAULT);
            }
        }
        if let ImageValue::Server(hash) = &draft.banner {
            card.banner = match &app.session.auth {
                Auth::LoggedIn { endpoints, .. } => media_urls::user_banner(
                    endpoints,
                    me.id,
                    hash.as_deref(),
                    PROFILE_BANNER_SIZE_POPOUT,
                ),
                _ => None,
            };
        }
        card.accent = profile::accent_color(&partial, draft.accent_color);
        // The badges the draft's settings show, once the preview has answered
        // (`previewProfileBadges ?? cachedProfileBadges`).
        if let Some(shown) = &app.profile_edit.badges.shown {
            let static_cdn = match &app.session.auth {
                Auth::LoggedIn { endpoints, .. } => Some(endpoints.static_cdn.as_str()),
                _ => None,
            };
            card.badges = profile::badges(static_cdn, shown);
        }
    }
    card
}

/// The username modal, while open.
#[must_use]
pub fn username(app: &App) -> Option<UsernameModel> {
    let change = app.profile_edit.username.as_ref()?;
    let session = &app.session;
    let tags = !session.unique_usernames;
    let custom = crate::profile_edit::limits::custom_discriminator(session);
    let current_tag = session
        .user()
        .map(|me| me.discriminator.as_str())
        .unwrap_or_default();
    Some(UsernameModel {
        draft: change.draft.clone(),
        rules: rules(&change.draft),
        can_submit: can_submit(change, session),
        saving: change.saving || change.checking.is_some(),
        error: change.error.clone(),
        tag: tags.then(|| TagField {
            discriminator: change.discriminator.clone(),
            editable: custom,
            note: (!custom).then_some(if session.premium_features {
                crate::profile_edit::username::TAG_PREMIUM
            } else {
                crate::profile_edit::username::TAG_UNAVAILABLE
            }),
            error: custom
                .then(|| {
                    crate::profile_edit::username::tag_error(
                        change,
                        current_tag,
                        session.premium_features,
                    )
                })
                .flatten(),
            upsell: !custom && session.premium_features,
        }),
        reroll: change.reroll.clone(),
    })
}

// ---- Community profiles (#1092) -----------------------------------------------------------

/// `PROFILE_TYPE_DESCRIPTOR` (`app/user/utils/UserMessageDescriptors.ts:688`): the
/// selector's label.
pub const PROFILE_TYPE: &str = "Profile type";
/// `GLOBAL_PROFILE_DESCRIPTOR` (`UserMessageDescriptors.ts:683`): the selector's first entry.
pub const GLOBAL_PROFILE: &str = "Global profile";
/// The line under the selector in a community scope (`ProfileTypeSelector.tsx:91-98`).
pub const EDITING_COMMUNITY_PROFILE: &str = "You are editing your per-community profile. This \
     profile will only be visible in this community and will override your global profile.";
/// The notice without per-community profiles (where `MyProfileTab.tsx:902-904` has its own).
/// Flaxative's wording since the avatar no longer needs them (fluxer PR 4799).
pub const NOT_ENABLED_NOTICE: &str = "Customizing your banner, accent color, and bio for \
     individual communities is not enabled on this instance. You can still set a community \
     nickname, pronouns, and a static avatar.";
/// Flaxative's own: under the avatar's choices while the form is open but the account may not
/// set a new avatar ([`community_avatar`](crate::profile_edit::limits::community_avatar)).
pub const CONFIRM_EMAIL_FOR_COMMUNITY_AVATAR: &str =
    "Confirm your email to use a custom avatar in this community.";
/// The section's line with the email not confirmed, in a community scope
/// (`MyProfileTab.tsx:105-108`).
pub const CONFIRM_EMAIL_TO_EDIT_COMMUNITY: &str =
    "Confirm your email before editing this community profile. You can still preview it here.";
/// Flaxative's own (spec §5.2): the community's profile could not be fetched; "Try again"
/// ([`TRY_AGAIN`]) beside it.
pub const COMMUNITY_LOAD_FAILED: &str = "Your community profile couldn't be loaded.";

/// The "Profile type" selector (spec §3.1, §9.2): "Global profile", then the user's
/// communities.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ScopeRow {
    /// The scope the page edits.
    pub selected: ProfileScope,
    /// The user's communities, in the rail's order (spec §9.2, Q10).
    pub communities: Vec<ScopeChoice>,
    /// Drawn at half opacity and not opened: a form is dirty or a save is out (spec §5.1).
    pub disabled: bool,
}

/// A community entry of the selector: its name and its icon (`None`: its acronym on a dark
/// disc).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScopeChoice {
    pub guild_id: Snowflake,
    pub name: String,
    pub icon: Option<MediaImage>,
}

/// What the page shows in a community scope (spec §5.2).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CommunityPage {
    /// The spinner, in place of the form and the preview.
    Loading,
    /// [`COMMUNITY_LOAD_FAILED`] with "Try again".
    Failed,
    Ready(Box<CommunityForm>),
}

/// The community form's rows (spec §3.2, §5.3, §5.4, §5.5).
#[derive(Clone, PartialEq, Eq)]
pub struct CommunityForm {
    /// "Profile customization for {name}".
    pub guild_name: String,
    /// "Community nickname".
    pub nick: String,
    /// The nickname's placeholder: the user's display name.
    pub nick_placeholder: String,
    /// The nickname may be edited: `CHANGE_NICKNAME` and not timed out; else greyed with
    /// "You can't change your nickname here".
    pub can_change_nick: bool,
    pub pronouns: String,
    pub bio: String,
    /// The bio's length in UTF-16 units, for the counter.
    pub bio_length: usize,
    /// The bio's maximum ([`CommunityRights::bio_max`]).
    pub bio_max: usize,
    /// The bio's placeholder: the global bio, when there is one; else the global form's.
    pub bio_placeholder: Option<String>,
    /// `None` is the default colour.
    pub accent_color: Option<u32>,
    /// The avatar's radio.
    pub avatar: AssetMode,
    /// "Remove avatar" shows: a custom avatar with a picture.
    pub has_avatar: bool,
    /// The banner's radio.
    pub banner: AssetMode,
    /// "Remove banner" shows: a custom banner with a picture.
    pub has_banner: bool,
    /// What may be edited: the greyed "Use custom image", the notice, the disabled bio and
    /// colour.
    pub rights: CommunityRights,
    /// A refused picture's alert.
    pub notice: Option<crate::profile_edit::ImageNotice>,
    /// The last save's refusal under its fields.
    pub errors: CommunityFieldErrors,
    /// Why the form is disabled ([`gates`], with [`CONFIRM_EMAIL_TO_EDIT_COMMUNITY`] for the
    /// unconfirmed email); `None` while it may be edited.
    pub locked: Option<&'static str>,
}

impl fmt::Debug for CommunityForm {
    /// Lengths, never the texts.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CommunityForm")
            .field("guild_name", &TextLen(&self.guild_name))
            .field("nick", &TextLen(&self.nick))
            .field("nick_placeholder", &TextLen(&self.nick_placeholder))
            .field("can_change_nick", &self.can_change_nick)
            .field("pronouns", &TextLen(&self.pronouns))
            .field("bio", &TextLen(&self.bio))
            .field("bio_length", &self.bio_length)
            .field("bio_max", &self.bio_max)
            .field(
                "bio_placeholder",
                &self.bio_placeholder.as_deref().map(TextLen),
            )
            .field("accent_color", &self.accent_color)
            .field("avatar", &self.avatar)
            .field("has_avatar", &self.has_avatar)
            .field("banner", &self.banner)
            .field("has_banner", &self.has_banner)
            .field("rights", &self.rights)
            .field("notice", &self.notice)
            .field("errors", &self.errors)
            .field("locked", &self.locked)
            .finish()
    }
}

/// The community edit of the scope, when the scope is a community and its state is for it.
fn scoped_edit(app: &App) -> Option<&CommunityEdit> {
    let ProfileScope::Community(guild_id) = app.profile_edit.scope else {
        return None;
    };
    app.profile_edit
        .community
        .as_ref()
        .filter(|edit| edit.guild_id == guild_id)
}

/// Whether the selector is disabled (spec §5.1): the global form or the community form is
/// dirty, or a save of either is out.
fn scope_locked(app: &App) -> bool {
    let edit = &app.profile_edit;
    let global = edit.write.is_some()
        || edit
            .form
            .as_ref()
            .is_some_and(|form| form.saving || crate::profile_edit::dirty(form));
    let community = edit.community.as_ref().is_some_and(|community| {
        community.write.is_some()
            || community
                .form
                .as_ref()
                .is_some_and(|form| form.saving || draft::dirty(form))
    });
    global || community
}

/// The "Profile type" selector (spec §9.2): the scope, the user's communities in the rail's
/// order (`selectors::sidebar::guild_order`) with their names and icons, and whether it is
/// disabled. A locked account may still choose (spec §5.11).
#[must_use]
pub fn scope_row(app: &App) -> ScopeRow {
    let endpoints = match &app.session.auth {
        Auth::LoggedIn { endpoints, .. } => Some(endpoints),
        _ => None,
    };
    let communities = crate::selectors::sidebar::guild_order(app)
        .into_iter()
        .filter_map(|guild_id| {
            let record = app.guilds.by_id.get(&guild_id)?;
            Some(ScopeChoice {
                guild_id,
                name: record.guild.name.clone(),
                icon: endpoints.and_then(|endpoints| {
                    media_urls::guild_icon(endpoints, guild_id, record.guild.icon.as_deref())
                }),
            })
        })
        .collect();
    ScopeRow {
        selected: app.profile_edit.scope,
        communities,
        disabled: scope_locked(app),
    }
}

/// What the account may edit in the community `guild_id` (spec §5.3–§5.5): per-community
/// profiles ([`per_guild_profiles`](crate::profile_edit::limits::per_guild_profiles)), a new
/// avatar ([`community_avatar`](crate::profile_edit::limits::community_avatar)), its own
/// nickname (the member menu's answer, `admin::perms::moderation_caps`: `CHANGE_NICKNAME`
/// and not timed out) and the account's profile limits.
#[must_use]
pub fn rights(app: &App, guild_id: Snowflake) -> CommunityRights {
    CommunityRights {
        per_guild: crate::profile_edit::limits::per_guild_profiles(&app.session),
        avatar: crate::profile_edit::limits::community_avatar(&app.session),
        nickname: app
            .session
            .user()
            .is_some_and(|me| crate::admin::perms::moderation_caps(app, guild_id, me.id).nickname),
        limits: limits(&app.session),
    }
}

/// The user's display name: the global name, else the username.
fn display_name(me: &UserPrivate) -> String {
    me.global_name
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .unwrap_or(&me.username)
        .to_owned()
}

/// A text trimmed, `None` when empty.
fn non_empty(text: Option<&str>) -> Option<String> {
    text.map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}

/// Whether a picture choice holds a picture ("Remove …" shows).
fn has_picture(choice: &AssetChoice) -> bool {
    matches!(
        choice,
        AssetChoice::Custom(ImageValue::Picked(_) | ImageValue::Server(Some(_)))
    )
}

/// The community page of the scope; `None` in the global scope (spec §5.2). Loading until
/// the community's profile has filled its form.
#[must_use]
pub fn community(app: &App) -> Option<CommunityPage> {
    let ProfileScope::Community(guild_id) = app.profile_edit.scope else {
        return None;
    };
    let Some(edit) = scoped_edit(app) else {
        return Some(CommunityPage::Loading);
    };
    let form = match (edit.load, &edit.form) {
        (CommunityLoad::Failed, _) => return Some(CommunityPage::Failed),
        (CommunityLoad::Ready, Some(form)) => form,
        (CommunityLoad::Loading(_) | CommunityLoad::Ready, _) => {
            return Some(CommunityPage::Loading);
        }
    };
    let Some(me) = app.session.user() else {
        return Some(CommunityPage::Loading);
    };
    let draft = &form.draft;
    let rights = rights(app, guild_id);
    // The global page's gates, with the community wording for the email (spec §5.11).
    let locked = gates(app, me).0.map(|line| {
        if line == CONFIRM_EMAIL_TO_EDIT {
            CONFIRM_EMAIL_TO_EDIT_COMMUNITY
        } else {
            line
        }
    });
    Some(CommunityPage::Ready(Box::new(CommunityForm {
        guild_name: app
            .guilds
            .by_id
            .get(&guild_id)
            .map(|record| record.guild.name.clone())
            .unwrap_or_default(),
        nick: draft.nick.clone(),
        nick_placeholder: display_name(me),
        can_change_nick: rights.nickname,
        pronouns: draft.pronouns.clone(),
        bio: draft.bio.clone(),
        bio_length: draft.bio.encode_utf16().count(),
        bio_max: rights.bio_max(),
        bio_placeholder: non_empty(me.bio.as_deref()),
        accent_color: draft.accent_color,
        avatar: draft.avatar.mode(),
        has_avatar: has_picture(&draft.avatar),
        banner: draft.banner.mode(),
        has_banner: has_picture(&draft.banner),
        rights,
        notice: edit.notice,
        errors: edit.errors.clone(),
        locked,
    })))
}

/// The preview card of a community scope (spec §5.8, Q7): what others will see in that
/// community once saved. The own popout for `(me, guild)`, with the community draft over it:
///
/// - the name is the nickname, else the global display name;
/// - the pronouns and the bio are the draft's, else the global ones;
/// - the avatar is the community's, else (`Inherit`) the global one, else (`Unset`) the
///   default avatar; the banner the same, `Unset` leaving the accent colour only;
/// - a picked picture leaves the server's choice, for the UI to draw over;
/// - the accent colour is the draft's.
///
/// Until the form is filled, the popout as the cache has it.
fn community_preview(app: &App, me: &UserPrivate, guild_id: Snowflake) -> ProfilePopout {
    let mut card = profile::model(
        app,
        ProfileKey {
            user_id: me.id,
            guild_id: Some(guild_id),
        },
        ProfileAnchor::default(),
    );
    let Some(form) = scoped_edit(app).and_then(|edit| edit.form.as_ref()) else {
        return card;
    };
    let draft: &CommunityDraft = &form.draft;
    // The card is the draft's, whatever the cache holds.
    card.load = profile::ProfileLoad::Loaded;
    card.notices.clear();
    card.display_name = non_empty(Some(&draft.nick)).unwrap_or_else(|| display_name(me));
    card.pronouns = non_empty(Some(&draft.pronouns)).or_else(|| non_empty(me.pronouns.as_deref()));
    card.bio = non_empty(Some(&draft.bio)).or_else(|| non_empty(me.bio.as_deref()));
    let partial = me.partial();
    if let Auth::LoggedIn { endpoints, .. } = &app.session.auth {
        // A picked picture is the UI's: the card shows the server's choice under it.
        let shown = |draft: &AssetChoice, server: &AssetChoice| match draft {
            AssetChoice::Custom(ImageValue::Picked(_)) => server.clone(),
            other => other.clone(),
        };
        card.avatar = match shown(&draft.avatar, &form.server.avatar) {
            AssetChoice::Unset => Avatar::Default(default_avatar_index(me.id)),
            AssetChoice::Custom(ImageValue::Server(Some(hash))) => media_urls::member_avatar(
                endpoints,
                guild_id,
                &partial,
                Some(&hash),
                AVATAR_SIZE_DEFAULT,
            ),
            AssetChoice::Inherit | AssetChoice::Custom(_) => {
                media_urls::user_avatar(endpoints, &partial, AVATAR_SIZE_DEFAULT)
            }
        };
        card.banner = match shown(&draft.banner, &form.server.banner) {
            AssetChoice::Unset => None,
            AssetChoice::Custom(ImageValue::Server(Some(hash))) => media_urls::member_banner(
                endpoints,
                guild_id,
                me.id,
                Some(&hash),
                PROFILE_BANNER_SIZE_POPOUT,
            ),
            AssetChoice::Inherit | AssetChoice::Custom(_) => media_urls::user_banner(
                endpoints,
                me.id,
                me.banner.as_deref(),
                PROFILE_BANNER_SIZE_POPOUT,
            ),
        };
    }
    card.accent = profile::accent_color(&partial, draft.accent_color);
    card
}
