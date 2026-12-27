//! URLs of avatars, guild icons, custom emoji and stickers on the instance's media proxy,
//! and of Twemoji images on its static CDN.
//!
//! A port of the web app's `fluxer_app/src/features/user/utils/AvatarUtils.ts`
//! (`getUserAvatarURL`, `getGuildIconURL`, `getDefaultAvatarIndex`) and
//! `fluxer_app/src/features/messaging/utils/MediaProxyUtils.ts` (`snapMediaProxyImageSize`,
//! `buildMediaProxyURL`), so both clients ask the proxy for the same variants and share its
//! cache. Pure string and number work: fetching and decoding live in `flaxative-platform`.
//!
//! Sizes are in physical pixels. The web app multiplies CSS pixels by `devicePixelRatio`
//! before snapping; here the caller passes logical size × scale factor.

use fluxer_proto::models::{Attachment, EmbedMedia, GameIcon, NameFontRef, NameplateRef};
use fluxer_proto::{Endpoints, Guild, GuildMember, Snowflake, UserPartial};
use url::Url;

/// The sizes the media proxy serves (`MEDIA_PROXY_IMAGE_SIZES`), ascending.
pub const MEDIA_PROXY_IMAGE_SIZE_LADDER: [u16; 33] = [
    16, 20, 22, 24, 28, 32, 40, 44, 48, 56, 60, 64, 80, 96, 100, 128, 160, 240, 256, 300, 320, 480,
    512, 600, 640, 1024, 1280, 1536, 2048, 3072, 4096, 8192, 16384,
];

/// `LARGEST_MEDIA_PROXY_IMAGE_SIZE`.
pub const LARGEST_MEDIA_PROXY_IMAGE_SIZE: u16 = 16384;

/// The server accepts avatar and icon sizes in this range only
/// (`MEDIA_PROXY_ICON_SERVER_MIN_DIMENSION` / `_MAX_DIMENSION`).
const ICON_SERVER_MIN_DIMENSION: u16 = 128;
const ICON_SERVER_MAX_DIMENSION: u16 = 1024;

/// Number of bundled default avatars (`DEFAULT_AVATAR_COUNT`).
pub const DEFAULT_AVATAR_COUNT: u8 = 6;

/// Where a user's avatar comes from.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum AvatarSource {
    /// The user's own avatar on the media proxy.
    Url(Url),
    /// One of the bundled default avatars, `0..DEFAULT_AVATAR_COUNT`.
    Default(u8),
}

/// `getDefaultAvatarIndex`: the user id modulo the number of default avatars.
#[must_use]
pub fn default_avatar_index(id: Snowflake) -> u8 {
    // The remainder is below 6, so the conversion cannot fail.
    u8::try_from(id.0 % u64::from(DEFAULT_AVATAR_COUNT)).unwrap_or(0)
}

/// `snapMediaProxyImageSize` without downscaling: the smallest ladder size that covers
/// `pixels`, or the largest one.
#[must_use]
pub fn snap_media_proxy_image_size(pixels: u32) -> u16 {
    MEDIA_PROXY_IMAGE_SIZE_LADDER
        .into_iter()
        .find(|&rung| pixels <= u32::from(rung))
        .unwrap_or(LARGEST_MEDIA_PROXY_IMAGE_SIZE)
}

/// `snapIconImageSize`: [`snap_media_proxy_image_size`] clamped to the ladder sizes the
/// server accepts for avatars and icons (128 to 1024).
#[must_use]
pub fn snap_icon_image_size(pixels: u32) -> u16 {
    snap_within_server_range(pixels, ICON_SERVER_MIN_DIMENSION, ICON_SERVER_MAX_DIMENSION)
}

/// `snapImageSizeWithinServerRange`.
fn snap_within_server_range(pixels: u32, min_dimension: u16, max_dimension: u16) -> u16 {
    let ladder = MEDIA_PROXY_IMAGE_SIZE_LADDER;
    let floor = ladder
        .into_iter()
        .find(|&rung| rung >= min_dimension)
        .unwrap_or(LARGEST_MEDIA_PROXY_IMAGE_SIZE);
    let ceiling = ladder
        .into_iter()
        .rfind(|&rung| rung <= max_dimension)
        .unwrap_or(ladder[0]);
    let snapped = snap_media_proxy_image_size(pixels);
    if snapped < floor {
        floor
    } else if snapped > ceiling {
        ceiling
    } else {
        snapped
    }
}

/// `MediaProxyOptions.quality`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaProxyQuality {
    High,
    Low,
    Lossless,
}

impl MediaProxyQuality {
    const fn as_str(self) -> &'static str {
        match self {
            Self::High => "high",
            Self::Low => "low",
            Self::Lossless => "lossless",
        }
    }
}

/// What to ask the media proxy for (`MediaProxyOptions`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MediaProxyOptions {
    pub width: Option<f64>,
    pub height: Option<f64>,
    pub format: Option<String>,
    pub quality: Option<MediaProxyQuality>,
    pub animated: Option<bool>,
}

/// `buildMediaProxyURL`: `original` with the proxy parameters of `options` set in its query.
/// `animated` is removed from the query unless `options.animated` is `Some(true)`. `data:`,
/// `blob:` and SVG URLs are returned untouched.
///
/// Returns `None` when `original` is empty or not an absolute URL (the web app returns the
/// empty string or throws).
#[must_use]
pub fn build_media_proxy_url(original: &str, options: &MediaProxyOptions) -> Option<Url> {
    if original.is_empty() {
        return None;
    }
    let mut url = Url::parse(original).ok()?;
    append_media_proxy_params(&mut url, options);
    Some(url)
}

/// `resolveProxyDimension`: rounded up, and only if finite and positive.
fn resolve_proxy_dimension(value: Option<f64>) -> Option<u64> {
    let pixels = value.filter(|v| v.is_finite())?.ceil();
    // `as` saturates; a dimension beyond u64 is nonsense either way.
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "checked positive; saturating conversion is acceptable"
    )]
    (pixels > 0.0).then_some(pixels as u64)
}

/// `appendMediaProxyParams`.
fn append_media_proxy_params(url: &mut Url, options: &MediaProxyOptions) {
    if matches!(url.scheme(), "data" | "blob") || url.path().to_ascii_lowercase().ends_with(".svg")
    {
        return;
    }
    let mut pairs: Vec<(String, String)> = url
        .query_pairs()
        .map(|(key, value)| (key.into_owned(), value.into_owned()))
        .collect();

    if let Some(format) = options.format.as_deref().filter(|f| !f.is_empty()) {
        set_param(&mut pairs, "format", format.to_owned());
    }
    if let Some(width) = resolve_proxy_dimension(options.width) {
        set_param(&mut pairs, "width", width.to_string());
    }
    if let Some(height) = resolve_proxy_dimension(options.height) {
        set_param(&mut pairs, "height", height.to_string());
    }
    if let Some(quality) = options.quality {
        set_param(&mut pairs, "quality", quality.as_str().to_owned());
    }
    if options.animated == Some(true) {
        set_param(&mut pairs, "animated", "true".to_owned());
    } else {
        pairs.retain(|(key, _)| key != "animated");
    }

    if pairs.is_empty() {
        url.set_query(None);
    } else {
        url.query_pairs_mut().clear().extend_pairs(pairs);
    }
}

/// `URLSearchParams.set`: replace the first pair named `key` in place and drop the others,
/// or append.
fn set_param(pairs: &mut Vec<(String, String)>, key: &str, value: String) {
    match pairs.iter().position(|(name, _)| name == key) {
        Some(first) => {
            pairs[first].1 = value;
            let mut index = 0;
            pairs.retain(|(name, _)| {
                let keep = index <= first || name != key;
                index += 1;
                keep
            });
        }
        None => pairs.push((key.to_owned(), value)),
    }
}

/// `parseAvatarHash(..).animated`: the server marks the hash of an animated asset with an
/// `a_` prefix (`fluxer_media_proxy/src/asset_hash.rs`).
#[must_use]
pub fn is_animated_hash(hash: &str) -> bool {
    hash.starts_with("a_")
}

/// `parseAvatarHash(..).hash`: animated hashes carry an `a_` marker that a static request
/// leaves out.
fn static_hash(hash: &str) -> &str {
    hash.strip_prefix("a_").unwrap_or(hash)
}

/// A hash is server data that becomes one segment of a URL path: it must be nothing else.
fn valid_hash(hash: &str) -> bool {
    !hash.is_empty()
        && hash.len() <= 128
        && hash
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// The default (`MEDIA_PROXY_AVATAR_SIZE_DEFAULT`) and profile sizes of avatars, and the
/// size of icons (`MEDIA_PROXY_ICON_SIZE_DEFAULT`), in CSS pixels
/// (`fluxer_app/packages/constants/src/MediaProxyAssetSizes.ts`).
pub const AVATAR_SIZE_DEFAULT: u16 = 160;
pub const ICON_SIZE_DEFAULT: u16 = 160;

/// `GUILD_BANNER_CSS_WIDTH` of `AvatarUtils.ts`: guild banners are asked for at this width.
pub const GUILD_BANNER_CSS_WIDTH: u16 = 360;

/// The range of sizes the server accepts for wide assets (banners, splashes)
/// (`MEDIA_PROXY_WIDE_ASSET_SERVER_MIN_DIMENSION` / `_MAX_DIMENSION`).
const WIDE_ASSET_SERVER_MIN_DIMENSION: u16 = 480;
const WIDE_ASSET_SERVER_MAX_DIMENSION: u16 = 2400;

/// `snapWideAssetImageSize`: [`snap_media_proxy_image_size`] clamped to the ladder sizes the
/// server accepts for banners and splashes (480 to 2048).
#[must_use]
pub fn snap_wide_asset_image_size(pixels: u32) -> u16 {
    snap_within_server_range(
        pixels,
        WIDE_ASSET_SERVER_MIN_DIMENSION,
        WIDE_ASSET_SERVER_MAX_DIMENSION,
    )
}

/// The two variants of an image on the media proxy. `animated` is there only when the
/// hash is marked animated; it is the same file asked for with `animated=true`, which the
/// proxy answers with an animated WebP (or a GIF, for a GIF original).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct MediaImage {
    /// The first frame, as a still WebP: the `a_` marker left out of the file name.
    pub still: Url,
    /// `{hash with a_}.webp?size=..&animated=true`.
    pub animated: Option<Url>,
}

impl MediaImage {
    /// The variant to show: the animated one when `animate` and there is one.
    #[must_use]
    pub fn pick(&self, animate: bool) -> &Url {
        match &self.animated {
            Some(animated) if animate => animated,
            _ => &self.still,
        }
    }
}

/// What to draw for a user's avatar.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Avatar {
    /// The user's (or the member's) avatar on the media proxy.
    Remote(MediaImage),
    /// One of the bundled default avatars, `0..DEFAULT_AVATAR_COUNT`.
    Default(u8),
}

impl Avatar {
    /// The still image as an [`AvatarSource`].
    #[must_use]
    pub fn still(&self) -> AvatarSource {
        match self {
            Self::Remote(image) => AvatarSource::Url(image.still.clone()),
            Self::Default(index) => AvatarSource::Default(*index),
        }
    }
}

/// `DEFAULT_AVATAR_PRIMARY_COLORS` of `AvatarUtils.ts`, by default avatar index.
pub const DEFAULT_AVATAR_PRIMARY_COLORS: [u32; 6] = [
    0x0046_41d9,
    0x00f0_b100,
    0x0000_bba7,
    0x002b_7fff,
    0x00ad_46ff,
    0x006a_7282,
];

/// `getDefaultAvatarPrimaryColor(id)`, as `0xRRGGBB`.
#[must_use]
pub fn default_avatar_primary_color(id: Snowflake) -> u32 {
    DEFAULT_AVATAR_PRIMARY_COLORS[usize::from(default_avatar_index(id))]
}

/// The media endpoint without its trailing slash (`normalizeEndpoint`), when it is usable.
fn media_base(endpoints: &Endpoints) -> Option<&str> {
    let media = endpoints.media.as_str();
    let media = media.strip_suffix('/').unwrap_or(media);
    (!media.is_empty()).then_some(media)
}

/// `getMediaURL` / `getGuildMemberMediaURL` for WebP: `{media}/{path}/{hash}.webp?size=..`
/// (`path` already holds the owner's segments), still and, for an `a_` hash, animated.
fn webp_image(endpoints: &Endpoints, path: &str, hash: &str, size: u16) -> Option<MediaImage> {
    if !valid_hash(hash) {
        return None;
    }
    let media = media_base(endpoints)?;
    let build = |hash: &str, animated: bool| {
        let target = format!("{media}/{path}/{hash}.webp?size={size}");
        let options = MediaProxyOptions {
            animated: Some(animated),
            ..MediaProxyOptions::default()
        };
        let url = build_media_proxy_url(&target, &options)?;
        // Only something the image loader can fetch is worth returning.
        matches!(url.scheme(), "http" | "https").then_some(url)
    };
    let still = build(static_hash(hash), false)?;
    let animated = if is_animated_hash(hash) {
        build(hash, true)
    } else {
        None
    };
    Some(MediaImage { still, animated })
}

/// `getUserAvatarURL(user, animated, size)`: both variants of the user's avatar, or the
/// default avatar for users without one (or when the media endpoint or the hash is
/// unusable). `size` is in CSS pixels at a device pixel ratio of 1 and is snapped with
/// [`snap_icon_image_size`].
#[must_use]
pub fn user_avatar(endpoints: &Endpoints, user: &UserPartial, size: u16) -> Avatar {
    remote_avatar(endpoints, user.id, user.avatar.as_deref(), size)
}

fn remote_avatar(endpoints: &Endpoints, id: Snowflake, hash: Option<&str>, size: u16) -> Avatar {
    hash.and_then(|hash| {
        let size = snap_icon_image_size(u32::from(size));
        webp_image(endpoints, &format!("avatars/{}", id.0), hash, size)
    })
    .map_or_else(|| Avatar::Default(default_avatar_index(id)), Avatar::Remote)
}

/// `getGuildMemberDisplayAvatarURL({guildId, user, memberAvatar, animated, size})`: the
/// member's own avatar for the guild (`{media}/guilds/{guild}/users/{user}/avatars/..`)
/// when they set one, else the user's avatar, else the default avatar.
#[must_use]
pub fn member_avatar(
    endpoints: &Endpoints,
    guild_id: Snowflake,
    user: &UserPartial,
    member_avatar: Option<&str>,
    size: u16,
) -> Avatar {
    let member = member_avatar.and_then(|hash| {
        let size = snap_icon_image_size(u32::from(size));
        let path = format!("guilds/{}/users/{}/avatars", guild_id.0, user.id.0);
        webp_image(endpoints, &path, hash, size)
    });
    member.map_or_else(|| user_avatar(endpoints, user, size), Avatar::Remote)
}

/// `getGuildIconURL({id, icon}, animated)`: `{media}/icons/{guild}/{hash}.webp?size=..`.
/// The web app always asks for [`ICON_SIZE_DEFAULT`]; `None` for a guild without an icon
/// (the UI then draws its acronym).
#[must_use]
pub fn guild_icon(
    endpoints: &Endpoints,
    guild_id: Snowflake,
    icon: Option<&str>,
) -> Option<MediaImage> {
    let size = snap_icon_image_size(u32::from(ICON_SIZE_DEFAULT));
    webp_image(endpoints, &format!("icons/{}", guild_id.0), icon?, size)
}

/// `getGuildBannerURL({id, banner}, animated)`: `{media}/banners/{guild}/{hash}.webp?size=480`
/// ([`GUILD_BANNER_CSS_WIDTH`] snapped into the wide asset range).
#[must_use]
pub fn guild_banner(
    endpoints: &Endpoints,
    guild_id: Snowflake,
    banner: Option<&str>,
) -> Option<MediaImage> {
    let size = snap_wide_asset_image_size(u32::from(GUILD_BANNER_CSS_WIDTH));
    webp_image(endpoints, &format!("banners/{}", guild_id.0), banner?, size)
}

/// `getGuildEmbedSplashURL({id, embedSplash})` (`AvatarUtils.ts:342-361`):
/// `{media}/embed-splashes/{guild}/{hash}.webp?size=1024`, the invite card's splash (#632).
#[must_use]
pub fn guild_embed_splash(
    endpoints: &Endpoints,
    guild_id: Snowflake,
    embed_splash: Option<&str>,
) -> Option<MediaImage> {
    let size = snap_wide_asset_image_size(1024);
    webp_image(
        endpoints,
        &format!("embed-splashes/{}", guild_id.0),
        embed_splash?,
        size,
    )
}

/// `getGuildSplashURL({id, splash}, 4096)` (`InviteAcceptModal.tsx:126-141`):
/// `{media}/splashes/{guild}/{hash}.webp?size=..`, behind the invite accept modal (#632); the
/// 4096 the original asks for snapped into the wide asset range.
#[must_use]
pub fn guild_splash(
    endpoints: &Endpoints,
    guild_id: Snowflake,
    splash: Option<&str>,
) -> Option<MediaImage> {
    let size = snap_wide_asset_image_size(4096);
    webp_image(
        endpoints,
        &format!("splashes/{}", guild_id.0),
        splash?,
        size,
    )
}

/// `MEDIA_PROXY_ROLE_ICON_SERVER_MIN_DIMENSION` / `_MAX_DIMENSION` (`AvatarUtils.ts:95-96`).
const ROLE_ICON_SERVER_MIN_DIMENSION: u16 = 16;
const ROLE_ICON_SERVER_MAX_DIMENSION: u16 = 512;

/// `getRoleIconURL({id, icon}, cssSize)` (`AvatarUtils.ts:334-351`):
/// `{media}/role-icons/{role}/{hash}.webp?size=..`, `pixels` (the CSS size times the scale,
/// the original's `cssSize × max(2, devicePixelRatio)`) snapped into 16–512. `None` for an
/// unusable hash or media endpoint, and for a `data:` icon (which the original draws as is
/// and the image loader cannot fetch).
#[must_use]
pub fn role_icon(
    endpoints: &Endpoints,
    role_id: Snowflake,
    icon: &str,
    pixels: u32,
) -> Option<Url> {
    if icon.starts_with("data:") {
        return None;
    }
    let size = snap_within_server_range(
        pixels,
        ROLE_ICON_SERVER_MIN_DIMENSION,
        ROLE_ICON_SERVER_MAX_DIMENSION,
    );
    webp_image(endpoints, &format!("role-icons/{}", role_id.0), icon, size).map(|image| image.still)
}

/// `MEDIA_PROXY_PROFILE_BANNER_SIZE_POPOUT` (`MediaProxyAssetSizes.ts`): the profile popout
/// asks for banners at this width.
pub const PROFILE_BANNER_SIZE_POPOUT: u16 = 600;

/// `getUserBannerURL({id, banner}, animated, size)`: `{media}/banners/{user}/{hash}.webp?size=..`
/// with `size` snapped into the wide asset range (`AvatarUtils.ts:304-317`).
#[must_use]
pub fn user_banner(
    endpoints: &Endpoints,
    user_id: Snowflake,
    banner: Option<&str>,
    size: u16,
) -> Option<MediaImage> {
    let size = snap_wide_asset_image_size(u32::from(size));
    webp_image(endpoints, &format!("banners/{}", user_id.0), banner?, size)
}

/// `getGuildMemberBannerURL({guildId, userId, banner}, animated, size)`:
/// `{media}/guilds/{guild}/users/{user}/banners/{hash}.webp?size=..` (`AvatarUtils.ts:455-497`).
#[must_use]
pub fn member_banner(
    endpoints: &Endpoints,
    guild_id: Snowflake,
    user_id: Snowflake,
    banner: Option<&str>,
    size: u16,
) -> Option<MediaImage> {
    let size = snap_wide_asset_image_size(u32::from(size));
    let path = format!("guilds/{}/users/{}/banners", guild_id.0, user_id.0);
    webp_image(endpoints, &path, banner?, size)
}

/// `getChannelIconURL({id, icon}, size, animated)`: a group DM's icon,
/// `{media}/icons/{channel}/{hash}.webp?size=..`.
#[must_use]
pub fn channel_icon(
    endpoints: &Endpoints,
    channel_id: Snowflake,
    icon: Option<&str>,
    size: u16,
) -> Option<MediaImage> {
    let size = snap_icon_image_size(u32::from(size));
    webp_image(endpoints, &format!("icons/{}", channel_id.0), icon?, size)
}

/// `getMediaURL` for a static WebP: `{media}/{path}/{id}/{hash}.webp?size={size}` through
/// [`build_media_proxy_url`]. `None` if the instance's media endpoint is empty or not a URL.
fn static_webp_url(
    endpoints: &Endpoints,
    path: &str,
    id: Snowflake,
    hash: &str,
    size: u16,
) -> Option<Url> {
    webp_image(endpoints, &format!("{path}/{}", id.0), hash, size).map(|image| image.still)
}

/// `NATIVE_NOTIFICATION_ICON_CSS_SIZE` (`NotificationIconURL.ts`): desktop notifications ask
/// for the author's avatar at this size.
pub const NOTIFICATION_ICON_SIZE: u16 = 128;

/// `buildPngMediaUrl` / `buildGuildMemberPngUrl` for a still image:
/// `{media}/{path}/{hash without a_}.png?size={size}`, without proxy options.
fn png_url(endpoints: &Endpoints, path: &str, hash: &str, size: u16) -> Option<Url> {
    if !valid_hash(hash) {
        return None;
    }
    let media = media_base(endpoints)?;
    let target = format!("{media}/{path}/{}.png?size={size}", static_hash(hash));
    let url = build_media_proxy_url(&target, &MediaProxyOptions::default())?;
    matches!(url.scheme(), "http" | "https").then_some(url)
}

/// The icon of a desktop notification for a message by `user`
/// (`getNotificationIconURL` on the desktop, `AvatarUtils.ts:237-302`): with `member`, the
/// author's member of the channel's guild, the member's own avatar for the guild
/// (`getGuildMemberNotificationAvatarURL`); else, or when the member has none, the user's
/// avatar (`getUserNotificationAvatarURL`); else the default avatar. A member whose avatar
/// is unset for the guild (`AVATAR_UNSET`) shows the default avatar. Always a still PNG
/// (an `a_` hash asks for its first frame), `size` snapped with [`snap_icon_image_size`];
/// the original passes [`NOTIFICATION_ICON_SIZE`].
#[must_use]
pub fn notification_avatar(
    endpoints: &Endpoints,
    user: &UserPartial,
    member: Option<(Snowflake, &GuildMember)>,
    size: u16,
) -> AvatarSource {
    let size = snap_icon_image_size(u32::from(size));
    let default = || AvatarSource::Default(default_avatar_index(user.id));
    let avatar_unset = member.is_some_and(|(_, member)| {
        member.profile_flags.unwrap_or(0) & crate::selectors::profile::AVATAR_UNSET != 0
    });
    if avatar_unset {
        return default();
    }
    let member_url = member.and_then(|(guild_id, member)| {
        let path = format!("guilds/{}/users/{}/avatars", guild_id.0, user.id.0);
        png_url(endpoints, &path, member.avatar.as_deref()?, size)
    });
    member_url
        .or_else(|| {
            let path = format!("avatars/{}", user.id.0);
            png_url(endpoints, &path, user.avatar.as_deref()?, size)
        })
        .map_or_else(default, AvatarSource::Url)
}

/// `getUserAvatarURL(user, false, size)`: the user's avatar as a static WebP, or the default
/// avatar for users without one. `size` is the wanted edge in pixels; it is snapped
/// with [`snap_icon_image_size`].
///
/// Falls back to the default avatar when the instance's media endpoint is unusable.
#[must_use]
pub fn avatar_url(endpoints: &Endpoints, user: &UserPartial, size: u16) -> AvatarSource {
    user.avatar
        .as_deref()
        .filter(|hash| !hash.is_empty())
        .and_then(|hash| {
            let size = snap_icon_image_size(u32::from(size));
            static_webp_url(endpoints, "avatars", user.id, hash, size)
        })
        .map_or_else(
            || AvatarSource::Default(default_avatar_index(user.id)),
            AvatarSource::Url,
        )
}

/// `getGuildIconURL(guild)`: the guild's icon as a static WebP, or `None` for guilds without
/// one (the UI then draws the guild's initials). `size` is snapped with
/// [`snap_icon_image_size`].
#[must_use]
pub fn guild_icon_url(endpoints: &Endpoints, guild: &Guild, size: u16) -> Option<Url> {
    let hash = guild.icon.as_deref().filter(|hash| !hash.is_empty())?;
    let size = snap_icon_image_size(u32::from(size));
    static_webp_url(endpoints, "icons", guild.id, hash, size)
}

/// [`snap_media_proxy_image_size`] as a `u32`: the smallest size of the media proxy's ladder
/// that covers `pixels`, or the largest (Text chat spec §3.5).
#[must_use]
pub fn snap_media_size(pixels: u32) -> u32 {
    u32::from(snap_media_proxy_image_size(pixels))
}

/// `MEDIA_PROXY_DOWNSCALE_TOLERANCE`: at a density of 2 or more, a size at most 10 % above a
/// rung takes that rung.
const MEDIA_PROXY_DOWNSCALE_TOLERANCE: f64 = 1.1;
/// `MEDIA_PROXY_DOWNSCALE_MIN_DPR`.
const MEDIA_PROXY_DOWNSCALE_MIN_DPR: f64 = 2.0;

/// `snapMediaProxyImageSize(cssPixels, allowDownscale)`: `logical` pixels at `scale` physical
/// pixels per logical one, snapped up the ladder; with `allow_downscale` at a scale of 2 or
/// more, the rung below when the size is at most 10 % above it.
#[must_use]
pub fn snap_media_size_at(logical: f64, scale: f64, allow_downscale: bool) -> u32 {
    let scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    let target = logical * scale;
    if allow_downscale && scale >= MEDIA_PROXY_DOWNSCALE_MIN_DPR {
        let below = MEDIA_PROXY_IMAGE_SIZE_LADDER
            .into_iter()
            .take_while(|&rung| f64::from(rung) <= target)
            .last();
        if let Some(below) = below
            && target / f64::from(below) <= MEDIA_PROXY_DOWNSCALE_TOLERANCE
        {
            return u32::from(below);
        }
    }
    u32::from(
        MEDIA_PROXY_IMAGE_SIZE_LADDER
            .into_iter()
            .find(|&rung| target <= f64::from(rung))
            .unwrap_or(LARGEST_MEDIA_PROXY_IMAGE_SIZE),
    )
}

/// A positive finite `f64` of at most `u32::MAX`, rounded, as a `u32` of at least 1.
fn round_pixels(value: f64) -> u32 {
    if !(value.is_finite() && value >= 1.0) {
        return 1;
    }
    // Clamped to the range of u32 first.
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "clamped to u32's range"
    )]
    let pixels = value.round().min(f64::from(u32::MAX)) as u32;
    pixels
}

/// `resolveProxyRequestSize` (`MediaProxyRequestSize.ts`): the size to ask the media proxy
/// for a picture laid out at `layout_width` × `layout_height` logical pixels on a screen of
/// `scale` physical pixels per logical one. The longest edge is snapped up the ladder and the
/// other scaled by the same factor, so the request keeps the layout's aspect ratio (the
/// proxy crops to the box when it is given both edges). Never above the source's size;
/// `None` (ask for the picture as it is) when the snapped edge already covers the source.
///
/// `source` is the picture's own size when known; without it the request is not capped.
#[must_use]
pub fn proxy_request_size(
    layout_width: f64,
    layout_height: f64,
    scale: f64,
    source: Option<(u32, u32)>,
) -> Option<(u32, u32)> {
    let source = source.filter(|&(width, height)| width > 0 && height > 0);
    if !(layout_width.is_finite() && layout_width > 0.0)
        || !(layout_height.is_finite() && layout_height > 0.0)
    {
        return None;
    }
    let longest = layout_width.max(layout_height);
    let snapped = f64::from(snap_media_size_at(longest, scale, true));
    if let Some((width, height)) = source
        && snapped >= f64::from(width.max(height))
    {
        return None;
    }
    let request_scale = snapped / longest;
    let (cap_width, cap_height) = source.unwrap_or((u32::MAX, u32::MAX));
    let width = round_pixels(layout_width * request_scale).min(cap_width);
    let height = round_pixels(layout_height * request_scale).min(cap_height);
    if source == Some((width, height)) {
        return None;
    }
    Some((width, height))
}

/// Message media from the proxy as WebP, at `size` physical pixels when given (the proxy
/// crops to that box), else as it is; `animated=true` only when it should move.
fn message_media_url(proxy_url: &str, size: Option<(u32, u32)>, animated: bool) -> Option<Url> {
    build_media_proxy_url(
        proxy_url,
        &MediaProxyOptions {
            width: size.map(|(width, _)| f64::from(width)),
            height: size.map(|(_, height)| f64::from(height)),
            format: Some("webp".to_owned()),
            quality: None,
            animated: Some(animated),
        },
    )
}

/// The URL the proxy serves `attachment` from: its `proxy_url`, else its `url`.
fn attachment_source(attachment: &Attachment) -> &str {
    if attachment.proxy_url.is_empty() {
        &attachment.url
    } else {
        &attachment.proxy_url
    }
}

/// An attachment's image cropped to `width` × `height` physical pixels, each snapped up the
/// ladder, through its `proxy_url` (its `url` when the proxy URL is empty): for square
/// thumbnails, which the proxy crops to the square. A picture drawn whole is asked for with
/// [`attachment_picture`]. `None` when neither is an absolute URL.
#[must_use]
pub fn attachment_proxy(
    attachment: &Attachment,
    width: u32,
    height: u32,
    animated: bool,
) -> Option<Url> {
    message_media_url(
        attachment_source(attachment),
        Some((snap_media_size(width), snap_media_size(height))),
        animated,
    )
}

/// An attachment's picture laid out at `layout_width` × `layout_height` logical pixels at
/// `scale`, as `AttachmentSingleMedia` / `AttachmentGridItem` ask for it: the size of
/// [`proxy_request_size`] (the layout's aspect ratio kept, capped at the attachment's own
/// size), or the picture as it is when that covers it. `None` when the attachment has no
/// absolute URL.
#[must_use]
pub fn attachment_picture(
    attachment: &Attachment,
    layout_width: f64,
    layout_height: f64,
    scale: f64,
    animated: bool,
) -> Option<Url> {
    let source = attachment.width.zip(attachment.height);
    message_media_url(
        attachment_source(attachment),
        proxy_request_size(layout_width, layout_height, scale, source),
        animated,
    )
}

/// An embed's image, thumbnail or video poster at `width` × `height` physical pixels,
/// through its `proxy_url`: the layout size times the density, not snapped
/// (`toEmbedMediaPixels`), so the proxy keeps the layout's aspect ratio. `None` without a
/// proxy URL: embed media is never fetched from its origin directly.
#[must_use]
pub fn embed_proxy(media: &EmbedMedia, width: u32, height: u32, animated: bool) -> Option<Url> {
    message_media_url(
        media.proxy_url.as_deref()?,
        Some((width.max(1), height.max(1))),
        animated,
    )
}

/// `CUSTOM_EMOJI_IMAGE_RUNG` (`feat/expressions/utils/CustomEmojiImageUrl.ts`): the size custom
/// emoji are asked for in messages.
pub const CUSTOM_EMOJI_IMAGE_RUNG: u16 = 128;
/// `CUSTOM_EMOJI_ENLARGED_IMAGE_RUNG`: the size of jumbo custom emoji.
pub const CUSTOM_EMOJI_ENLARGED_IMAGE_RUNG: u16 = 240;

/// `buildCustomEmojiURL({id, animated, size})`: `getEmojiURL` (`AvatarUtils.ts:567-577`,
/// `mediaUrl('emojis/{id}.webp', {animated})`) with `size` set after the proxy parameters:
/// `{media}/emojis/{id}.webp?animated=true&size=128`. `None` when the instance's media
/// endpoint is unusable.
#[must_use]
pub fn custom_emoji(
    endpoints: &Endpoints,
    id: Snowflake,
    animated: bool,
    size: u16,
) -> Option<Url> {
    let mut url = emoji_link(endpoints, id, animated)?;
    let mut pairs: Vec<(String, String)> = url
        .query_pairs()
        .map(|(key, value)| (key.into_owned(), value.into_owned()))
        .collect();
    set_param(&mut pairs, "size", size.to_string());
    url.query_pairs_mut().clear().extend_pairs(pairs);
    Some(url)
}

/// Original expression URL without the thumbnail size.
#[must_use]
pub fn emoji_link(endpoints: &Endpoints, id: Snowflake, animated: bool) -> Option<Url> {
    let media = media_base(endpoints)?;
    let options = MediaProxyOptions {
        animated: Some(animated),
        ..MediaProxyOptions::default()
    };
    let url = build_media_proxy_url(&format!("{media}/emojis/{}.webp", id.0), &options)?;
    matches!(url.scheme(), "http" | "https").then_some(url)
}

/// `getStickerURL({id, animated, size})` (`AvatarUtils.ts:583-603`): the size is 320 or 160
/// (anything but 320 is 160), set before the proxy's `animated`:
/// `{media}/stickers/{id}.webp?size=320&animated=true`.
#[must_use]
pub fn sticker(endpoints: &Endpoints, id: Snowflake, animated: bool, size: u16) -> Option<Url> {
    let media = media_base(endpoints)?;
    let size = if size == 320 { 320 } else { 160 };
    let options = MediaProxyOptions {
        animated: Some(animated),
        ..MediaProxyOptions::default()
    };
    let url = build_media_proxy_url(
        &format!("{media}/stickers/{}.webp?size={size}", id.0),
        &options,
    )?;
    matches!(url.scheme(), "http" | "https").then_some(url)
}

/// `getEmojiURL(unicode)` (`feat/expressions/utils/EmojiUtils.ts:27-53`): the Twemoji SVG on
/// the static CDN, `{static_cdn}/emoji/{codepoints}.svg?v=2`. `None` for empty text or an
/// unusable static endpoint.
#[must_use]
pub fn twemoji(endpoints: &Endpoints, surrogates: &str) -> Option<Url> {
    if surrogates.is_empty() {
        return None;
    }
    let origin = endpoints.static_cdn.trim_end_matches('/');
    if origin.is_empty() {
        return None;
    }
    let url = Url::parse(&flaxative_emoji::twemoji_url(origin, surrogates)).ok()?;
    matches!(url.scheme(), "http" | "https").then_some(url)
}

/// The width banners are stored at (spec §5.2: every banner is normalised to 640×128); a
/// larger size is never asked for.
pub const NAMEPLATE_STORED_WIDTH: u16 = 640;

/// The least size the media proxy serves a banner at: it clamps a smaller one up (the fork's
/// `fluxer_media_proxy/src/constants.rs`, `dims_for(AssetKind::Nameplate)`, 320 to 640), so
/// asking for it keeps one cache entry per size actually served.
const NAMEPLATE_MIN_SIZE: u16 = 320;

/// A member's banner on the media proxy (Member cosmetics plan, Task 20; spec §5.2): the
/// path has no community id, `{media}/nameplates/{id}/{hash}.webp?size=..`. `size` is in
/// physical pixels and snaps to the proxy's ladder, from 320 to [`NAMEPLATE_STORED_WIDTH`].
fn nameplate_image(endpoints: &Endpoints, plate: &NameplateRef, size: u32) -> Option<MediaImage> {
    let size = snap_within_server_range(size, NAMEPLATE_MIN_SIZE, NAMEPLATE_STORED_WIDTH);
    webp_image(
        endpoints,
        &format!("nameplates/{}", plate.id.0),
        plate.asset.as_str(),
        size,
    )
}

/// The still frame of a member's banner, `{media}/nameplates/{id}/{hash without a_}.webp?size=..`,
/// built from the account's media endpoint only. `None` when the media endpoint is missing
/// or unusable.
#[must_use]
pub fn nameplate_still(endpoints: &Endpoints, plate: &NameplateRef, size: u32) -> Option<Url> {
    nameplate_image(endpoints, plate, size).map(|image| image.still)
}

/// The animation of a member's banner, `{media}/nameplates/{id}/{a_hash}.webp?size=..&animated=true`,
/// built from the account's media endpoint only. `None` for a still banner (a hash without
/// `a_`) or when the media endpoint is missing or unusable.
#[must_use]
pub fn nameplate_animated(endpoints: &Endpoints, plate: &NameplateRef, size: u32) -> Option<Url> {
    nameplate_image(endpoints, plate, size).and_then(|image| image.animated)
}

/// A member's name font on the media host, `{media}/cosmetic-fonts/{id}/{hash}.{ttf|otf}`
/// (spec §5.3, §5.10), served verbatim: no proxy parameters. `None` for an `a_` hash (a
/// font has no animation, and the media host's raw route takes plain hashes only) or when
/// the media endpoint is missing or unusable.
#[must_use]
pub fn cosmetic_font(endpoints: &Endpoints, font: &NameFontRef) -> Option<Url> {
    let hash = font.asset.as_str();
    if font.asset.is_animated() || !valid_hash(hash) {
        return None;
    }
    let media = media_base(endpoints)?;
    let url = Url::parse(&format!(
        "{media}/cosmetic-fonts/{}/{hash}.{}",
        font.id.0,
        font.format.extension()
    ))
    .ok()?;
    matches!(url.scheme(), "http" | "https").then_some(url)
}

/// The least `size` the media host serves a game icon at (game icons spec §7.1).
pub const GAME_ICON_MIN_SIZE: u32 = 16;
/// The largest `size` the media host serves a game icon at: stored icons are at most 64 px.
pub const GAME_ICON_MAX_SIZE: u32 = 64;

/// A game's stored icon on the media host (game icons spec §7.1),
/// `{media}/game-icons/{source}/{hash}.webp?size={size}`, built from the account's media
/// endpoint only: the path holds the source's fixed segment and the 16 hex digits of the
/// checked hash, nothing the server wrote verbatim. `size` is in physical pixels, clamped to
/// [`GAME_ICON_MIN_SIZE`]..=[`GAME_ICON_MAX_SIZE`]. `None` when the media endpoint is missing
/// or unusable.
#[must_use]
pub fn game_icon(endpoints: &Endpoints, icon: &GameIcon, size: u32) -> Option<Url> {
    let media = media_base(endpoints)?;
    let size = size.clamp(GAME_ICON_MIN_SIZE, GAME_ICON_MAX_SIZE);
    let url = Url::parse(&format!(
        "{media}/game-icons/{}/{}.webp?size={size}",
        icon.source.wire(),
        icon.hash
    ))
    .ok()?;
    matches!(url.scheme(), "http" | "https").then_some(url)
}

/// The least `size` the media host serves a game's cover picture at (#1523).
pub const GAME_COVER_MIN_SIZE: u32 = 16;
/// The largest `size` the media host serves a game's cover picture at: the stored pictures
/// are 128×128.
pub const GAME_COVER_MAX_SIZE: u32 = 128;

/// The larger picture the server cut from a game's Steam cover (#1523),
/// `{media}/game-icons/{source}/{cover}.webp?size={size}`, built as [`game_icon`] builds the
/// icon's (the account's media endpoint, the source's fixed segment, the 16 hex digits of the
/// checked hash). `size` is in physical pixels, clamped to
/// [`GAME_COVER_MIN_SIZE`]..=[`GAME_COVER_MAX_SIZE`]. `None` when the icon has no cover, or
/// the media endpoint is missing or unusable.
#[must_use]
pub fn game_cover(endpoints: &Endpoints, icon: &GameIcon, size: u32) -> Option<Url> {
    let cover = icon.cover?;
    let media = media_base(endpoints)?;
    let size = size.clamp(GAME_COVER_MIN_SIZE, GAME_COVER_MAX_SIZE);
    let url = Url::parse(&format!(
        "{media}/game-icons/{}/{cover}.webp?size={size}",
        icon.source.wire(),
    ))
    .ok()?;
    matches!(url.scheme(), "http" | "https").then_some(url)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn aspect((width, height): (u32, u32)) -> f64 {
        f64::from(width) / f64::from(height)
    }

    /// The aspect ratio of a request is the layout's, within a pixel of rounding.
    fn assert_keeps_aspect(request: (u32, u32), layout: (f64, f64)) {
        let wanted = layout.0 / layout.1;
        let slack = 1.0 / f64::from(request.0.min(request.1));
        assert!(
            (aspect(request) - wanted).abs() <= wanted * slack + 1e-9,
            "{request:?} is not {layout:?}'s aspect"
        );
    }

    #[test]
    fn snapping_follows_the_ladder_and_the_density() {
        assert_eq!(snap_media_size_at(350.0, 1.0, true), 480);
        assert_eq!(snap_media_size_at(350.0, 1.25, true), 480);
        assert_eq!(snap_media_size_at(350.0, 2.0, false), 1024);
        assert_eq!(snap_media_size_at(350.0, 2.0, true), 640);
        // At 2 and above, at most 10 % over a rung takes that rung.
        assert_eq!(snap_media_size_at(270.0, 2.0, true), 512);
        assert_eq!(snap_media_size_at(270.0, 2.0, false), 600);
        assert_eq!(snap_media_size_at(270.0, 1.25, true), 480);
        // A nonsense scale counts as 1.
        assert_eq!(snap_media_size_at(350.0, 0.0, true), 480);
        assert_eq!(snap_media_size_at(350.0, f64::NAN, true), 480);
    }

    #[test]
    fn a_tall_picture_is_asked_for_at_its_own_aspect() {
        // #1563: 700 × 1001 in 245 × 350; the old request was 512 × 1024 (0.5, not 0.7),
        // which the proxy cropped at the sides before the box cropped the top and bottom.
        let source = Some((700, 1001));
        for scale in [1.0, 1.25] {
            let request = proxy_request_size(245.0, 350.0, scale, source).expect("smaller");
            assert_eq!(request.1, 480, "at {scale}");
            assert_keeps_aspect(request, (245.0, 350.0));
        }
        // At 2, 700 px is within 10 % of the 640 rung.
        assert_eq!(
            proxy_request_size(245.0, 350.0, 2.0, source),
            Some((448, 640))
        );
        // A rung that covers the source: the picture as it is.
        assert_eq!(proxy_request_size(490.0, 700.0, 2.0, source), None);
    }

    #[test]
    fn a_wide_and_a_square_picture_keep_their_aspect() {
        for scale in [1.0, 1.25, 2.0] {
            let wide = proxy_request_size(550.0, 183.0, scale, Some((3000, 1000)))
                .expect("smaller than 3000 px");
            assert_keeps_aspect(wide, (550.0, 183.0));
            let square =
                proxy_request_size(350.0, 350.0, scale, Some((4000, 4000))).expect("smaller");
            assert_eq!(square.0, square.1, "at {scale}");
        }
        assert_eq!(
            proxy_request_size(550.0, 183.0, 1.0, Some((3000, 1000))),
            Some((600, 200))
        );
    }

    #[test]
    fn a_request_never_exceeds_the_source() {
        // A picture smaller than the snapped box is asked for as it is.
        assert_eq!(
            proxy_request_size(300.0, 200.0, 2.0, Some((300, 200))),
            None
        );
        // Each edge is capped at the source's.
        let request = proxy_request_size(500.0, 100.0, 1.0, Some((700, 110))).expect("smaller");
        assert!(request.0 <= 700 && request.1 <= 110, "{request:?}");
    }

    #[test]
    fn missing_dimensions_still_keep_the_layout_aspect() {
        for source in [None, Some((0, 0)), Some((700, 0))] {
            let request = proxy_request_size(245.0, 350.0, 1.0, source).expect("uncapped");
            assert_eq!(request.1, 480);
            assert_keeps_aspect(request, (245.0, 350.0));
        }
        assert_eq!(proxy_request_size(0.0, 350.0, 1.0, None), None);
        assert_eq!(proxy_request_size(f64::NAN, 350.0, 1.0, None), None);
    }

    #[test]
    fn the_picture_url_carries_the_request() {
        let attachment: Attachment = serde_json::from_value(serde_json::json!({
            "id": "2",
            "filename": "tall.png",
            "proxy_url": "https://media.example/attachments/1/2/tall.png",
            "width": 700,
            "height": 1001,
        }))
        .expect("attachment");
        let query = |url: Url| -> Vec<(String, String)> {
            url.query_pairs()
                .map(|(key, value)| (key.into_owned(), value.into_owned()))
                .collect()
        };
        let sized = query(attachment_picture(&attachment, 245.0, 350.0, 1.25, false).expect("url"));
        assert!(
            sized.contains(&("width".to_owned(), "336".to_owned())),
            "{sized:?}"
        );
        assert!(
            sized.contains(&("height".to_owned(), "480".to_owned())),
            "{sized:?}"
        );
        // Covered by the rung: no size, so nothing for the proxy to crop.
        let whole = query(attachment_picture(&attachment, 700.0, 1001.0, 1.0, false).expect("url"));
        assert!(
            !whole
                .iter()
                .any(|(key, _)| key == "width" || key == "height"),
            "{whole:?}"
        );
        assert!(
            whole.contains(&("format".to_owned(), "webp".to_owned())),
            "{whole:?}"
        );
    }

    #[test]
    fn embed_media_is_asked_for_at_its_layout_size() {
        let media = EmbedMedia {
            url: "https://example.com/tall.png".to_owned(),
            proxy_url: Some("https://media.example/external/tall.png".to_owned()),
            width: Some(700),
            height: Some(1001),
            ..EmbedMedia::default()
        };
        let url = embed_proxy(&media, 420, 600, false).expect("url");
        let query: Vec<(String, String)> = url
            .query_pairs()
            .map(|(key, value)| (key.into_owned(), value.into_owned()))
            .collect();
        assert!(
            query.contains(&("width".to_owned(), "420".to_owned())),
            "{url}"
        );
        assert!(
            query.contains(&("height".to_owned(), "600".to_owned())),
            "{url}"
        );
    }
}
