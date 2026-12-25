//! What the instance lets this account do with its profile (Profile spec §6.5): the largest
//! avatar or banner, whether an animated avatar and a banner are allowed, the longest bio.
//!
//! Resolved from [`Session::limits`] with the account's own `traits` and no guild features,
//! by the original's `LimitResolver.resolve` rule: a result that is not finite or is
//! negative gives the caller's fallback, the rest is floored. Without a limit document every
//! value is its fallback. A switch is on when its value is above 0 (`isToggleActive`,
//! `LimitUtils.ts`).

use std::collections::BTreeSet;

use fluxer_proto::ACCOUNT_TIER_UNVERIFIED;
use fluxer_proto::limits::{
    self, FEATURE_ANIMATED_AVATAR, FEATURE_ANIMATED_BANNER, FEATURE_PER_GUILD_PROFILES,
    MAX_BIO_LENGTH,
};

use crate::session::Session;

/// The avatar and banner size limit's key (`GlobalLimits.getAvatarMaxSize`).
pub const AVATAR_MAX_SIZE_KEY: &str = "avatar_max_size";

/// The largest avatar or banner without a limit document: `AVATAR_MAX_SIZE`, 10 MiB, of the
/// fork's `packages/constants/src/AssetFormatPolicy.ts`.
pub const AVATAR_MAX_FALLBACK: u64 = 10 * 1024 * 1024;

/// The longest bio without a limit document, in UTF-16 units (`MAX_BIO_LENGTH`,
/// `LimitConstants.ts`).
pub const BIO_MAX_FALLBACK: usize = fluxer_proto::BIO_MAX;

/// What the account may do with its profile.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ProfileLimits {
    /// The largest avatar or banner file, in bytes (`avatar_max_size`).
    pub avatar_max: u64,
    /// A GIF or APNG avatar is allowed (`feature_animated_avatar`).
    pub animated_avatar: bool,
    /// A banner is allowed at all, animated or not (`feature_animated_banner`: the original
    /// and the server use this one key for both, `BannerUploader.tsx:128-131`).
    pub banner: bool,
    /// The longest bio, in UTF-16 units (`max_bio_length`).
    pub bio_max: usize,
}

impl Default for ProfileLimits {
    /// The fallbacks: what an instance without a limit document allows.
    fn default() -> Self {
        Self {
            avatar_max: AVATAR_MAX_FALLBACK,
            animated_avatar: false,
            banner: false,
            bio_max: BIO_MAX_FALLBACK,
        }
    }
}

/// The account's profile limits on this instance.
#[must_use]
pub fn limits(session: &Session) -> ProfileLimits {
    let Some(config) = session.limits.as_deref() else {
        return ProfileLimits::default();
    };
    let traits = session.traits();
    let features = BTreeSet::new();
    let value = |key: &str| {
        limits::resolve(config, key, &traits, &features)
            .filter(|value| value.is_finite() && *value >= 0.0)
            .map(f64::floor)
    };
    let fallback = ProfileLimits::default();
    ProfileLimits {
        avatar_max: value(AVATAR_MAX_SIZE_KEY).map_or(fallback.avatar_max, saturating_u64),
        animated_avatar: value(FEATURE_ANIMATED_AVATAR).is_some_and(|value| value > 0.0),
        banner: value(FEATURE_ANIMATED_BANNER).is_some_and(|value| value > 0.0),
        bio_max: value(MAX_BIO_LENGTH).map_or(fallback.bio_max, |value| {
            usize::try_from(saturating_u64(value)).unwrap_or(usize::MAX)
        }),
    }
}

/// `feature_custom_discriminator` (#1093): the account may choose its tag when it changes its
/// username (`FluxerTagChangeModal.tsx` `hasCustomDiscriminator`); off without a limit
/// document.
#[must_use]
pub fn custom_discriminator(session: &Session) -> bool {
    let Some(config) = session.limits.as_deref() else {
        return false;
    };
    limits::resolve(
        config,
        "feature_custom_discriminator",
        &session.traits(),
        &BTreeSet::new(),
    )
    .is_some_and(|value| value.is_finite() && value > 0.0)
}

/// Whether the account may give a community a new avatar of its own. No limit key decides it
/// (fluxer PR 4799): a static one is free, and an animated one needs `feature_animated_avatar`
/// ([`images::check`](super::images::check)). The server refuses a new one to an unverified
/// account whatever the instance's interaction tier; removing one stays allowed.
#[must_use]
pub fn community_avatar(session: &Session) -> bool {
    session
        .user()
        .is_none_or(|me| me.account_tier.as_deref() != Some(ACCOUNT_TIER_UNVERIFIED))
}

/// `feature_per_guild_profiles` (Community profiles, #1092; spec §3.5, §5.5): the account may
/// give a community its own banner, accent colour and bio (without it the server drops those
/// members and the page shows a notice). The avatar is [`community_avatar`]'s. Off without a
/// limit document, as the key's default is 0.
#[must_use]
pub fn per_guild_profiles(session: &Session) -> bool {
    let Some(config) = session.limits.as_deref() else {
        return false;
    };
    limits::resolve(
        config,
        FEATURE_PER_GUILD_PROFILES,
        &session.traits(),
        &BTreeSet::new(),
    )
    .is_some_and(|value| value.is_finite() && value > 0.0)
}

/// A finite, non-negative, floored value as a `u64`.
fn saturating_u64(value: f64) -> u64 {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "finite, non-negative and floored; `as` saturates at u64::MAX"
    )]
    let whole = value as u64;
    whole
}
